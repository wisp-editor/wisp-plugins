//! User-owned configurations. Only fixed, validated arguments reach the
//! revision-bound project launcher. Detached daemon resources are never stopped.
use super::{Docker, docker::ContextEntry, images};
use serde::{Deserialize, Serialize};
use std::rc::Rc;
use wisp_sdk::{
    Result,
    process::{Pipe, Process, Signal},
    run::{self, Configuration, Session},
    ui::{self, ConfirmOptions, PickItem, PickOptions},
    view::{self, Choice, Element, Log, View, ViewEvent},
    workspace::{self, Button, Decoration, Trust},
};

pub(super) const VIEW: &str = "runs";

pub(super) fn gutter(line: u32) -> Decoration {
    Decoration {
        line,
        start: 0,
        end: 8,
        color: None,
        lens: None,
        gutter: Some(Button {
            title: "Run Compose configuration…".into(),
            command: "run".into(),
            item: "compose.yaml".into(),
        }),
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(deny_unknown_fields)]
enum Recipe {
    Dockerfile { tag: String },
    Image { image: String },
    Compose { service: String, scale: String },
}

impl Default for Recipe {
    fn default() -> Self {
        Self::Dockerfile {
            tag: "local/app:dev".into(),
        }
    }
}

// Common local names and registries, with optional tag or full SHA256.
// In particular, reject userinfo and URL syntax before storing a value.
fn reference(value: &str, digest_allowed: bool) -> bool {
    if value.len() > 255 {
        return false;
    }
    let digest = |s: &str| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    };
    let name = match value.split_once('@') {
        Some((name, hash))
            if digest_allowed && hash.strip_prefix("sha256:").is_some_and(digest) =>
        {
            name
        }
        Some(_) => return false,
        None => value,
    };
    let repo = match name.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => {
            if tag.is_empty()
                || tag.len() > 128
                || tag.starts_with(['.', '-'])
                || !tag
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
            {
                return false;
            }
            repo
        }
        _ => name,
    };
    let part = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
    };
    let path = match repo.split_once('/') {
        Some((host, rest)) if host.contains(['.', ':']) || host == "localhost" => {
            let host = match host.split_once(':') {
                Some((host, port))
                    if !port.is_empty()
                        && port.bytes().all(|b| b.is_ascii_digit())
                        && port.parse::<u16>().is_ok_and(|n| n != 0) =>
                {
                    host
                }
                Some(_) => return false,
                None => host,
            };
            if !host.split('.').all(|label| label.split('-').all(part)) {
                return false;
            }
            rest
        }
        _ => repo,
    };
    path.split('/')
        .all(|segment| segment.split(['.', '-', '_']).all(part))
}

impl Configuration for Recipe {
    const KEY: &'static str = "docker.runs.v1";

    fn validate(&self) -> Result<()> {
        let safe = |s: &str| {
            s.len() <= 255
                && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        };
        match self {
            Self::Dockerfile { tag } if !reference(tag, false) => {
                Err("Enter an image tag, such as local/app:dev.".into())
            }
            Self::Image { image } if !reference(image, true) => {
                Err("Enter a local image name or ID.".into())
            }
            Self::Compose { service, scale } => {
                if !safe(service) {
                    return Err("Enter one Compose service name.".into());
                }
                if !matches!(scale.parse::<u8>(), Ok(1..=32)) || scale.starts_with(['+', '0']) {
                    return Err("Choose 1 to 32 replicas.".into());
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

impl Recipe {
    fn kind(&self) -> &'static str {
        match self {
            Self::Dockerfile { .. } => "Dockerfile",
            Self::Image { .. } => "Image",
            Self::Compose { .. } => "Compose",
        }
    }

    fn compose() -> Self {
        Self::Compose {
            service: "web".into(),
            scale: "1".into(),
        }
    }

    fn args(&self) -> Result<Vec<String>> {
        self.validate()?;
        let scale;
        let args: Vec<&str> = match self {
            Self::Dockerfile { tag } => vec!["build", "--file", "./Dockerfile", "--tag", tag, "."],
            Self::Image { image } => vec!["run", "--detach", "--pull=never", image],
            Self::Compose {
                service,
                scale: count,
            } => {
                scale = format!("{service}={count}");
                vec![
                    "compose",
                    "--project-directory",
                    ".",
                    "--file",
                    "./compose.yaml",
                    "up",
                    "--detach",
                    "--no-deps",
                    "--scale",
                    &scale,
                    service,
                ]
            }
        };
        Ok(args.into_iter().map(String::from).collect())
    }

    fn warning(&self) -> &'static str {
        match self {
            Self::Dockerfile { .. } => {
                "Sends this folder to Docker and builds the on-disk Dockerfile. An existing tag can be replaced."
            }
            Self::Image { .. } => {
                "Starts a new detached container each time. It keeps running after this client exits."
            }
            Self::Compose { .. } => {
                "Uses compose.yaml on disk. May build, mount host files, recreate or scale this service. Detached containers outlive this client."
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Runs {
    pub open: bool,
    serial: u64,
    name: String,
    draft: Recipe,
    message: String,
    stopping: bool,
    busy: bool,
    probe: Option<Rc<Process>>,
    session: Option<Rc<Session>>,
    log: Option<Log>,
    last: Option<(String, Recipe)>,
}

fn redraw() {
    view::invalidate(&View::single(VIEW));
}

impl Runs {
    pub fn reset(&mut self, closing: bool) {
        self.stop();
        self.open &= !closing;
        self.last = None;
        self.name.clear();
        self.draft = Recipe::default();
        self.log = None;
        if !self.busy {
            self.message.clear();
            self.session = None;
        }
        if self.open {
            redraw();
        }
    }

    fn stop(&mut self) {
        if !self.busy {
            return;
        }
        let result = if let Some(probe) = &self.probe {
            probe.kill(Signal::Kill)
        } else if let Some(session) = &self.session {
            session.stop()
        } else {
            // Only a prompt or a queued task remains. Expire its serial.
            self.serial += 1;
            self.busy = false;
            self.message = "Cancelled.".into();
            return;
        };
        // Even if signalling fails, never advance from a probe to launch.
        // Keep Stop available and wait for this exact client to exit.
        self.stopping = true;
        self.message = match result {
            Ok(()) => "Stopping…".into(),
            Err(_) => {
                ui::error(
                    "Could not stop the Docker client. Retry Stop in Docker Run Configurations.",
                );
                "Stop failed. Retry Stop or wait for the client to exit.".into()
            }
        };
    }

    pub fn pick(&mut self, compose: bool) -> Result<()> {
        let trust = workspace::trust();
        if !trust.is_trusted() {
            ui::info("Trust the folder to use run configurations.");
            return Ok(());
        }
        view::open(VIEW, None, None)?;
        if self.busy {
            return Ok(());
        }
        let saved: Vec<_> = run::saved::<Recipe>()?
            .into_iter()
            .filter(|(_, recipe)| !compose || matches!(recipe, Recipe::Compose { .. }))
            .collect();
        if saved.is_empty() {
            if compose {
                self.name.clear();
                self.draft = Recipe::compose();
            }
            redraw();
            return Ok(());
        }
        let mut items: Vec<_> = saved
            .iter()
            .map(|(name, recipe)| PickItem::new(name).description(recipe.kind()))
            .collect();
        items.push(PickItem::new("New configuration…"));
        let picker = ui::quick_pick(
            &items,
            &PickOptions::new().title("Run Docker configuration"),
        );
        self.session = None;
        self.log = None;
        let serial = self.begin("Choosing a configuration…");
        wisp_sdk::spawn(async move {
            let choice = picker.await;
            update(serial, |runs| {
                runs.busy = false;
                runs.message.clear();
                if let Some(index) = choice.and_then(|items| items.first().copied()) {
                    if let Some((name, recipe)) = saved.get(index) {
                        runs.name = name.clone();
                        runs.draft = recipe.clone();
                        runs.launch();
                    } else {
                        runs.name.clear();
                        runs.draft = if compose {
                            Recipe::compose()
                        } else {
                            Recipe::default()
                        };
                    }
                }
            });
            Ok(())
        });
        Ok(())
    }

    pub fn render(&self) -> Element {
        if !workspace::trust().is_trusted() {
            return view::text("Trust this folder to manage Docker run configurations.");
        }
        let mut fields = vec![
            view::input("name", "Configuration name", &self.name),
            view::dropdown(
                "recipe",
                "Type",
                ["Dockerfile", "Image", "Compose"].map(|v| Choice::new(v, v)),
                Some(self.draft.kind()),
            ),
        ];
        match &self.draft {
            Recipe::Dockerfile { tag } => fields.push(view::input("tag", "Build tag", tag)),
            Recipe::Image { image } => fields.push(view::input("image", "Local image", image)),
            Recipe::Compose { service, scale } => {
                fields.push(view::input("service", "Service", service));
                fields.push(view::input("scale", "Replicas", scale));
            }
        }
        let mut body = vec![
            view::toolbar([
                view::button("choose", "Saved…").enabled(!self.busy),
                view::button("run", "Run…").enabled(!self.busy),
                view::button("rerun", "Rerun…").enabled(!self.busy && self.last.is_some()),
                view::button("stop", "Stop").enabled(self.busy),
            ]),
            view::text(&self.message),
            view::text(self.draft.warning()),
            view::form("configuration", "Save by name", "Reset", fields).busy(self.busy),
        ];
        if let Some(log) = self.log {
            body.push(view::log("output", &log));
        }
        view::stack(body)
    }

    pub fn event(&mut self, event: ViewEvent) -> Result<()> {
        if !workspace::trust().is_trusted() {
            return Ok(());
        }
        match event {
            ViewEvent::Clicked(id) if id == "stop" && self.busy => self.stop(),
            _ if self.busy => return Ok(()),
            ViewEvent::Clicked(id) if id == "choose" => return self.pick(false),
            ViewEvent::Clicked(id) if id == "run" => self.launch(),
            ViewEvent::Clicked(id) if id == "rerun" => {
                if let Some((name, recipe)) = self.last.clone() {
                    self.name = name;
                    self.draft = recipe;
                    self.launch();
                }
            }
            ViewEvent::CancelForm(_) => {
                self.name.clear();
                self.draft = Recipe::default();
                self.message.clear();
            }
            ViewEvent::SubmitForm(_) => {
                self.message = match run::save(&self.name, self.draft.clone()) {
                    Ok(()) => format!("Saved {} for this project.", self.name),
                    Err(e) => e.to_string(),
                };
            }
            ViewEvent::Changed(edit) => {
                self.message.clear();
                match (edit.id.as_str(), &mut self.draft) {
                    ("name", _) => self.name = edit.text,
                    ("recipe", _) => {
                        self.draft = match edit.text.as_str() {
                            "Image" => Recipe::Image {
                                image: String::new(),
                            },
                            "Compose" => Recipe::compose(),
                            _ => Recipe::default(),
                        }
                    }
                    ("image", Recipe::Image { image }) => *image = edit.text,
                    ("tag", Recipe::Dockerfile { tag }) => *tag = edit.text,
                    ("service", Recipe::Compose { service, .. }) => *service = edit.text,
                    ("scale", Recipe::Compose { scale, .. }) => *scale = edit.text,
                    _ => {}
                }
            }
            _ => {}
        }
        redraw();
        Ok(())
    }

    fn begin(&mut self, message: &str) -> u64 {
        self.serial += 1;
        self.busy = true;
        self.message = message.into();
        redraw();
        self.serial
    }

    fn launch(&mut self) {
        if let Err(error) = self.draft.validate() {
            self.message = error.to_string();
            return;
        }
        let serial = self.begin("Checking Docker context…");
        let trust = workspace::trust();
        let recipe = self.draft.clone();
        self.last = Some((self.name.clone(), recipe.clone()));
        self.session = None;
        self.log = None;
        wisp_sdk::spawn(async move {
            let result = execute(serial, trust, recipe).await;
            update(serial, |runs| {
                runs.busy = false;
                runs.probe = None;
                if runs.stopping {
                    runs.stopping = false;
                    runs.message =
                        "Client exited after Stop. Check Docker for resources already created."
                            .into();
                    if runs.log.is_none() {
                        runs.session = None;
                    }
                } else {
                    runs.message = result.unwrap_or_else(|e| e.to_string());
                }
            });
            Ok(())
        });
    }
}

fn update(serial: u64, f: impl FnOnce(&mut Runs)) -> bool {
    wisp_sdk::with_plugin(|d: &mut Docker| {
        if d.runs.serial != serial {
            return false;
        }
        f(&mut d.runs);
        if d.runs.open {
            redraw();
        }
        true
    })
    .unwrap_or(false)
}

fn current(serial: u64, trust: Trust) -> Result<()> {
    if trust.is_current()
        && wisp_sdk::with_plugin(|d: &mut Docker| d.runs.serial == serial && !d.runs.stopping)
            .unwrap_or(false)
    {
        Ok(())
    } else {
        Err("Cancelled.".into())
    }
}

async fn resolve(serial: u64, trust: Trust, name: &str) -> Result<ContextEntry> {
    current(serial, trust)?;
    let process = Rc::new(trust.spawn(images::command(
        name,
        &["context", "ls", "--format", "json"],
    ))?);
    update(serial, |runs| runs.probe = Some(process.clone()));
    let mut output = process.output();
    let mut bytes = Vec::new();
    while let Some(chunk) = output.next().await {
        if chunk.pipe == Pipe::Stdout {
            if bytes.len() + chunk.bytes.len() > 1024 * 1024 {
                if process.kill(Signal::Kill).is_err() {
                    ui::error("Context probe exceeded its limit. Retry Stop.");
                }
                while output.next().await.is_some() {}
                return Err("Docker context list is too large.".into());
            }
            bytes.extend(chunk.bytes);
        }
    }
    current(serial, trust)?;
    update(serial, |runs| runs.probe = None);
    if process.wait().await.success()
        && let Some(destination) = images::destination(name, &String::from_utf8_lossy(&bytes))
    {
        return Ok(destination);
    }
    Err("Cannot resolve the Docker context.".into())
}

async fn execute(serial: u64, trust: Trust, recipe: Recipe) -> Result<String> {
    let (context, root) = wisp_sdk::with_plugin(|d: &mut Docker| {
        (d.settings.context.clone(), d.project_root.clone())
    })
    .unwrap();
    let root = root.ok_or("Open a project folder first.")?;
    let args = recipe.args()?;
    let target = resolve(serial, trust, &context).await?;
    update(serial, |runs| {
        runs.message = "Waiting for confirmation…".into()
    });
    let text = format!(
        "{}\n{} · {}\ndocker {}\n{}",
        root.display(),
        target.name,
        target.endpoint,
        args.join(" "),
        recipe.warning()
    );
    if !ui::confirm(&ConfirmOptions::new(
        "Run Docker configuration?",
        text,
        "Run",
    ))?
    .await
    {
        return Ok("Cancelled.".into());
    }
    let checked = resolve(serial, trust, &target.name).await?;
    if checked.endpoint != target.endpoint {
        return Err("Docker endpoint changed. Run again.".into());
    }
    current(serial, trust)?;
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let session = Rc::new(Session::start(trust, images::command(&target.name, &args))?);
    update(serial, |runs| {
        runs.message = "Running…".into();
        runs.session = Some(session.clone());
        runs.log = Some(session.log());
    });
    let status = session.finish().await;
    Ok(if status.success() {
        format!("Completed with {status}.")
    } else {
        format!("Failed with {status}.")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_before_persistence_and_consent() {
        for bad in [
            "repo//",
            "image@@",
            "tag:",
            "user:password@host",
            "host:no/app",
            "registry:0/image",
            "a@sha256:abcd",
            "bad..path",
            "a/.b",
        ] {
            assert!(!reference(bad, true), "{bad}");
            assert!(!reference(bad, false), "{bad}");
        }
        for good in [
            "alpine",
            "local/app:dev",
            "registry.example:5000/foo-bar/test_image:V1",
        ] {
            assert!(reference(good, true), "{good}");
        }
        let pinned = format!("local/app@sha256:{}", "a".repeat(64));
        assert!(reference(&pinned, true));
        assert!(!reference(&pinned, false));
    }

    #[test]
    fn configuration_arguments_are_bounded_and_cannot_add_flags() {
        for bad in ["", "--privileged", "web api", "../file", "a\nb"] {
            assert!(Recipe::Image { image: bad.into() }.args().is_err());
            assert!(
                Recipe::Compose {
                    service: bad.into(),
                    scale: "1".into()
                }
                .args()
                .is_err()
            );
        }
        for count in ["0", "33", "01", "+1", "-1"] {
            assert!(
                Recipe::Compose {
                    service: "web".into(),
                    scale: count.into()
                }
                .args()
                .is_err()
            );
        }
        for recipe in [
            Recipe::default(),
            Recipe::compose(),
            Recipe::Image {
                image: "example:latest".into(),
            },
        ] {
            let restored: Recipe =
                serde_json::from_str(&serde_json::to_string(&recipe).unwrap()).unwrap();
            assert_eq!(restored.args().unwrap(), recipe.args().unwrap());
        }
    }
}
