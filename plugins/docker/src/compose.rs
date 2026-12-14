//! Status of services in a block-style Compose services mapping.
use super::Container;
use std::collections::BTreeMap;
use wisp_sdk::workspace::{Button, Decoration, Hint, Snapshot, Tone};

pub(super) fn statuses<'a>(
    path: &str,
    containers: &'a [Container],
) -> BTreeMap<&'a str, Vec<(&'a str, &'a str)>> {
    let mut result = BTreeMap::<_, Vec<_>>::new();
    let mut project = None;
    for c in containers {
        // A shared basename, service or project name is not a file identity.
        // No guessing when labels are missing or a comma is ambiguous.
        if !path.contains(',')
            && !c.project.is_empty()
            && !c.service.is_empty()
            && c.config_files.split(',').any(|p| p == path)
            && !c.state.is_empty()
        {
            if project
                .replace(&c.project)
                .is_some_and(|known| known != &c.project)
            {
                // The same file can back independently named deployments.
                return BTreeMap::new();
            }
            result
                .entry(c.service.as_str())
                .or_default()
                .push((c.id.as_str(), c.state.as_str()));
        }
    }
    for states in result.values_mut() {
        states.sort_unstable();
    }
    result
}

#[cfg(test)]
pub(super) fn hints(document: &Snapshot, containers: &[Container]) -> Vec<Hint> {
    annotations(document, containers).0
}

pub(super) fn annotations(
    document: &Snapshot,
    containers: &[Container],
) -> (Vec<Hint>, Vec<Decoration>) {
    let status = statuses(&document.path, containers);
    let mut marks = Vec::new();
    let mut inside = false;
    let mut level = None;
    let mut hints = Vec::new();
    for (line, source) in document.text.lines().enumerate() {
        let content = source.trim_start_matches(' ');
        if content.is_empty() || content.starts_with('#') {
            continue;
        }
        let indent = source.len() - content.len();
        if indent == 0 {
            if inside {
                break;
            }
            if let Some(rest) = content.strip_prefix("services:") {
                inside = rest.trim().is_empty() || rest.trim_start().starts_with('#');
            }
            continue;
        }
        if !inside || indent != *level.get_or_insert(indent) {
            continue;
        }
        let Some((key, rest)) = content.split_once(':') else {
            continue;
        };
        if !rest.is_empty() && !rest.starts_with(' ') {
            continue;
        }
        let key = key.trim_end();
        let name = key
            .strip_prefix('"')
            .and_then(|k| k.strip_suffix('"'))
            .or_else(|| key.strip_prefix('\'').and_then(|k| k.strip_suffix('\'')))
            .unwrap_or(key);
        let Some(states) = status.get(name) else {
            continue;
        };
        let label = match states.as_slice() {
            [(_, single)] => single.to_string(),
            many => format!(
                "{}/{} running",
                many.iter().filter(|(_, s)| *s == "running").count(),
                many.len()
            ),
        };
        if marks.len() < 128
            && !name.is_empty()
            && name.len() <= 100
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
            && actionable(states)
        {
            let button = |command: &str, title: &str| Button {
                title: format!("{title} {name}"),
                command: command.into(),
                item: name.into(),
            };
            let running = states.iter().any(|(_, s)| super::actions::is_stoppable(s));
            marks.push(Decoration {
                line: line as u32,
                start: indent as u32,
                end: (indent + key.chars().count()) as u32,
                color: Some(if running {
                    Tone::Success
                } else {
                    Tone::Warning
                }),
                lens: Some(button("logs", "Logs for")),
                gutter: Some(if running {
                    button("stop", "Stop")
                } else {
                    button("logs", "Logs for")
                }),
            });
        }
        hints.push(Hint {
            line: line as u32,
            character: source.chars().count() as u32,
            label,
        });
        if hints.len() == 4096 {
            break;
        }
    }
    (hints, marks)
}

// Never pass a project label or a truncated identifier as an argument.
fn actionable(states: &[(&str, &str)]) -> bool {
    !states.is_empty()
        && states.len() <= 64
        && states
            .iter()
            .all(|(id, _)| id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(super) fn targets(path: &str, service: &str, containers: &[Container]) -> Vec<String> {
    let status = statuses(path, containers);
    let Some(states) = status.get(service).filter(|states| actionable(states)) else {
        return Vec::new();
    };
    states.iter().map(|(id, _)| id.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_uses_exact_compose_file_and_the_unsaved_mapping() {
        let service = |dir: &str, state: &str| Container {
            config_files: format!("/{dir}/compose.yaml,/{dir}/override.yml"),
            project: "same".into(),
            service: "web".into(),
            state: state.into(),
            ..Default::default()
        };
        let containers = [service("a", "running"), service("b", "exited")];
        let mut other = service("a", "running");
        other.project = "other".into();
        assert!(statuses("/a/compose.yaml", &[containers[0].clone(), other]).is_empty());
        let mut doc = Snapshot {
            id: 1,
            revision: 1,
            language: "yaml".into(),
            path: "/a/compose.yaml".into(),
            text: "services:\n  # comment\n  'web': # 🦀\n    web: {}\nvolumes:\n  web:".into(),
        };
        let rows = hints(&doc, &containers);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].line, rows[0].character, rows[0].label.as_str()),
            (2, 12, "running")
        );
        doc.path = "/b/compose.yaml".into();
        assert_eq!(hints(&doc, &containers)[0].label, "exited");
        doc.text = "services:\n  api: {}\n".into();
        assert!(hints(&doc, &containers).is_empty());
        doc.path = "/c/compose.yaml".into();
        assert!(statuses(&doc.path, &containers).is_empty());
    }
}
