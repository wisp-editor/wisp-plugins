//! A user-entered draft. Never read a project file or inherit environment values.
use std::collections::HashSet;
use wisp_sdk::view::{self, Choice, Element, FieldText};

const SECTIONS: [(&str, &str, &str, &str); 3] = [
    ("ports", "Ports", "Host port", "Container port"),
    (
        "mounts",
        "Mounts",
        "Absolute path on daemon",
        "Container path",
    ),
    ("env", "Environment", "Variable", "Value"),
];
const LIMIT: usize = 32;

#[derive(Default)]
pub(crate) struct Draft {
    name: String,
    pub image: Option<String>,
    pub auto_remove: bool,
    section: usize,
    // Keep empty slots so clearing a pair never renumbers another input.
    rows: [Vec<[String; 2]>; 3],
    attempted: bool,
    oversized: std::collections::BTreeSet<String>,
}

struct Problem {
    section: Option<usize>,
    field: String,
    message: &'static str,
}

impl Draft {
    pub fn mount_slot(&self) -> Option<usize> {
        let mounts = &self.rows[1];
        let slot = mounts
            .iter()
            .position(|row| row[0].is_empty())
            .unwrap_or(mounts.len());
        (self.section == 1 && slot < LIMIT).then_some(slot)
    }

    pub fn changed(&mut self, mut edit: FieldText) {
        if edit.text.len() > 4096 {
            self.oversized.insert(edit.id.clone());
            edit.text = String::new();
        } else {
            self.oversized.remove(&edit.id);
        }
        match edit.id.as_str() {
            "name" => self.name = edit.text,
            "image" => self.image = Some(edit.text),
            "section" => {
                if let Some(index) = SECTIONS.iter().position(|s| s.0 == edit.text) {
                    self.section = index;
                }
            }
            _ => {
                let mut parts = edit.id.split('-');
                let Some(section) = parts
                    .next()
                    .and_then(|id| SECTIONS.iter().position(|s| s.0 == id))
                else {
                    return;
                };
                let Some(row) = parts.next().and_then(|n| n.parse::<usize>().ok()) else {
                    return;
                };
                let col = match parts.next() {
                    Some("key") => 0,
                    Some("value") => 1,
                    _ => return,
                };
                let rows = &mut self.rows[section];
                if row >= LIMIT || row > rows.len() {
                    return;
                }
                if row == rows.len() {
                    rows.push(Default::default());
                }
                rows[row][col] = edit.text;
            }
        }
    }

    pub fn render(&self, images: Vec<Choice>, busy: bool) -> Element {
        let problem = self.attempted.then(|| self.args().err()).flatten();
        let validate = |id: &str, input: Element| match &problem {
            _ if self.oversized.contains(id) => {
                input.problem("Value rejected. Use at most 4096 bytes.")
            }
            Some(p) if p.field == id => input.problem(p.message),
            _ => input,
        };
        let mut inputs = vec![
            validate("name", view::input("name", "Container name", &self.name)),
            validate(
                "image",
                view::dropdown("image", "Local image", images, self.image.as_deref()),
            ),
            view::checkbox(
                "auto-remove",
                "Remove automatically on exit",
                self.auto_remove,
            ),
            view::tabs(
                "section",
                SECTIONS.map(|(id, title, _, _)| Choice::new(id, title)),
                SECTIONS[self.section].0,
            ),
        ];
        let (prefix, _, left, right) = SECTIONS[self.section];
        inputs.push(view::text(match prefix {
            "ports" => "TCP ports bind to the daemon host’s loopback address.",
            "mounts" => "Read-only bind mounts use paths on the daemon host.",
            _ => "Use non-secret values only. Docker exposes environment values in inspect.",
        }));
        let rows = &self.rows[self.section];
        let count = (rows.len() + 1).min(LIMIT);
        for index in 0..count {
            let input = |suffix: &str, label: &str, col: usize| {
                let id = format!("{prefix}-{index}-{suffix}");
                let value = rows.get(index).map_or("", |pair| pair[col].as_str());
                validate(
                    &id,
                    view::input(&id, format!("{label} {}", index + 1), value),
                )
            };
            inputs.push(view::row([input("key", left, 0), input("value", right, 1)]));
        }
        if count == LIMIT {
            inputs.push(view::text(
                "32 rows maximum. Clear both fields to reuse a row.",
            ));
        }
        view::form("create", "Run detached", "Cancel", inputs).busy(busy)
    }

    pub fn submit(&mut self) -> Option<Vec<String>> {
        self.attempted = true;
        match self.args() {
            Ok(args) => Some(args),
            Err(problem) => {
                if let Some(section) = problem.section {
                    self.section = section;
                }
                None
            }
        }
    }

    fn args(&self) -> Result<Vec<String>, Problem> {
        if let Some(field) = self.oversized.first() {
            return Err(Problem {
                section: SECTIONS.iter().position(|s| field.starts_with(s.0)),
                field: field.clone(),
                message: "Value rejected. Use at most 4096 bytes.",
            });
        }
        let required = |field: &str, message| Problem {
            section: None,
            field: field.to_owned(),
            message,
        };
        if !self
            .name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
            || !self
                .name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return Err(required(
                "name",
                "Start with a letter or digit. Use letters, digits, dots, underscores or hyphens.",
            ));
        }
        let image = self
            .image
            .as_deref()
            .ok_or_else(|| required("image", "Choose a local image"))?;
        let mut args = vec![
            "run".into(),
            "--detach".into(),
            "--pull=never".into(),
            "--name".into(),
            self.name.clone(),
        ];
        if self.auto_remove {
            args.push("--rm".into());
        }
        let mut ports = HashSet::new();
        let mut targets = HashSet::new();
        let mut variables = HashSet::new();
        for (section, rows) in self.rows.iter().enumerate() {
            let prefix = SECTIONS[section].0;
            for (i, [key, value]) in rows.iter().enumerate() {
                if key.is_empty() && value.is_empty() {
                    continue;
                }
                let problem = |col: &str, message| Problem {
                    section: Some(section),
                    field: format!("{prefix}-{i}-{col}"),
                    message,
                };
                match prefix {
                    "ports" => {
                        let port = |text: &str, col| {
                            text.parse::<u16>()
                                .ok()
                                .filter(|p| *p > 0)
                                .ok_or_else(|| problem(col, "Enter a port from 1 to 65535"))
                        };
                        let host = port(key, "key")?;
                        if !ports.insert(host) {
                            return Err(problem("key", "Duplicate host port"));
                        }
                        let container = port(value, "value")?;
                        args.extend(["--publish".into(), format!("127.0.0.1:{host}:{container}")]);
                    }
                    "mounts" => {
                        for (path, col) in [(key, "key"), (value, "value")] {
                            if !path.starts_with('/')
                                || path.contains([',', '"'])
                                || path.chars().any(char::is_control)
                            {
                                return Err(problem(
                                    col,
                                    "Enter an absolute Unix path without commas or quotes",
                                ));
                            }
                        }
                        if !targets.insert(value) {
                            return Err(problem("value", "Duplicate mount destination"));
                        }
                        args.extend([
                            "--mount".into(),
                            format!("type=bind,src={key},dst={value},readonly"),
                        ]);
                    }
                    _ => {
                        if key.is_empty()
                            || !key.bytes().enumerate().all(|(i, c)| {
                                c == b'_'
                                    || c.is_ascii_alphabetic()
                                    || (i > 0 && c.is_ascii_digit())
                            })
                            || !variables.insert(key)
                        {
                            return Err(problem("key", "Enter a unique variable name"));
                        }
                        if value.contains('\0') {
                            return Err(problem("value", "Remove the NUL character"));
                        }
                        args.extend(["--env".into(), format!("{key}={value}")]);
                    }
                }
            }
        }
        args.push(image.into());
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Draft {
        Draft {
            name: "worker".into(),
            image: Some("sha256:abc".into()),
            ..Default::default()
        }
    }

    #[test]
    fn oversized_paste_blocks_prior_values_until_replaced() {
        let mut draft = draft();
        draft.changed(FieldText {
            id: "name".into(),
            text: "é".repeat(2049),
        });
        assert!(draft.name.is_empty());
        assert!(draft.submit().is_none());
        draft.changed(FieldText {
            id: "name".into(),
            text: "worker".into(),
        });
        assert!(draft.submit().is_some());
    }

    #[test]
    fn clearing_a_pair_keeps_later_fields_and_does_not_import_env() {
        let mut draft = draft();
        for (id, text) in [
            ("env-0-key", "A"),
            ("env-1-key", "B"),
            ("env-0-key", ""),
            ("env-1-value", ""),
        ] {
            draft.changed(FieldText {
                id: id.into(),
                text: text.into(),
            });
        }
        let args = draft.submit().unwrap();
        assert_eq!(&args[5..], ["--env", "B=", "sha256:abc"]);
    }

    #[test]
    fn reject_ambiguous_mounts_and_invalid_or_duplicate_ports() {
        for path in ["", "relative", "/safe,rw", "/bad\npath", "/bad\"path"] {
            let mut draft = draft();
            draft.rows[1].push([path.into(), "/store".into()]);
            assert!(draft.submit().is_none());
            assert_eq!(draft.section, 1);
        }
        for port in ["0", "65536", "-p", "01024"] {
            let mut draft = draft();
            draft.rows[0].push(["1024".into(), "80".into()]);
            draft.rows[0].push([port.into(), "81".into()]);
            assert!(draft.submit().is_none());
        }
    }
}
