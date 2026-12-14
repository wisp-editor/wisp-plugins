//! Images and Create Container. Pin every operation to the displayed context.
mod project;

use std::collections::BTreeMap;

use crate::{Docker, create::Draft, docker};
use serde::Deserialize;
use wisp_sdk::{
    Result,
    process::{Command, Process},
    ui::{self, ConfirmOptions, InputOptions},
    view::{self, Choice, Column, Element, Page, Row, RowsRequest, SelectionMode, View, ViewEvent},
};

pub const VIEW: &str = "images";

fn redraw() {
    view::invalidate(&View::single(VIEW));
}
fn refresh_rows() {
    view::source_changed(&View::single(VIEW), VIEW, None);
}

struct Pull {
    process: Process,
    progress: ui::Progress,
    cancelled: bool,
}

impl Drop for Pull {
    fn drop(&mut self) {
        if self.process.try_status().is_none() {
            let _ = self.process.kill(wisp_sdk::process::Signal::Kill);
        }
        let _ = wisp_sdk::commands::set_context("pulling", false);
    }
}

#[derive(Default)]
pub struct Inventory {
    pub open: bool,
    serial: u64,
    context: String,
    endpoint: String,
    busy: bool,
    message: String,
    items: BTreeMap<String, String>,
    selected: Vec<String>,
    filter: String,
    bad_filter: bool,
    sort: (u32, bool),
    project: Option<project::Launch>,
    running_pull: Option<Pull>,
    draft: Option<Draft>,
    results: Vec<String>,
}

#[derive(Deserialize)]
struct Image {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "Repository")]
    repository: String,
    #[serde(rename = "Tag")]
    tag: String,
}

// A single full ID can have several tags. Never send a display name or
// a short ID back to Docker for execution or removal.
fn parse(text: &str) -> Option<BTreeMap<String, String>> {
    let mut images = BTreeMap::new();
    for line in text.lines().filter(|s| !s.trim().is_empty()) {
        let item: Image = serde_json::from_str(line).ok()?;
        let hash = item.id.strip_prefix("sha256:")?;
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let tag = format!("{}:{}", item.repository, item.tag);
        let name = images.entry(item.id).or_insert_with(String::new);
        if name.ends_with('…') {
            continue;
        }
        if name.len() + tag.len() + 2 > 1020 {
            name.push('…');
            continue;
        }
        if !name.is_empty() {
            name.push_str(", ");
        }
        name.push_str(&tag);
    }
    Some(images)
}

pub(super) fn command(context: &str, args: &[&str]) -> Command {
    let (key, value) = docker::ENV;
    Command::new("docker")
        .args(docker::args(context, args))
        .env(key, value)
}

fn start(context: &str, args: &[&str]) -> Result<Process> {
    Process::spawn(command(context, args))
}

async fn request(context: &str, args: &[&str]) -> Option<String> {
    let process = start(context, args).ok()?;
    let result = process.wait_with_output().await;
    if !result.status.success() {
        return None;
    }
    String::from_utf8(result.stdout).ok()
}

pub(super) async fn resolve(configured: &str) -> Option<docker::ContextEntry> {
    let out = request(configured, &["context", "ls", "--format", "json"]).await?;
    destination(configured, &out)
}

pub(super) fn destination(configured: &str, out: &str) -> Option<docker::ContextEntry> {
    docker::parse_contexts(out)?.into_iter().find(|c| {
        c.current
            && c.error.is_empty()
            && !c.name.is_empty()
            && !c.endpoint.trim().is_empty()
            && c.name.len() + c.endpoint.len() < 4000
            && (configured.is_empty() || c.name == configured)
    })
}

// Docker resolves a named context on every invocation. Reject a changed
// destination even if the user edited it outside Wisp while a prompt was open.
async fn verify(serial: u64, name: &str) -> bool {
    if !current(serial) {
        return false;
    }
    let context = resolve(name).await;
    let matches = wisp_sdk::with_plugin(|d: &mut Docker| {
        let images = &d.images;
        images.open
            && images.serial == serial
            && context.is_some_and(|c| c.endpoint == images.endpoint && c.name == images.context)
    })
    .unwrap_or(false);
    if !matches {
        finish(serial, |images| {
            images.project = None;
            images.message =
                "Docker destination changed or is unavailable. Refresh before retrying.".into()
        });
    }
    matches
}

fn current(serial: u64) -> bool {
    wisp_sdk::with_plugin(|d: &mut Docker| d.images.open && d.images.serial == serial)
        .unwrap_or(false)
}

fn finish(serial: u64, update: impl FnOnce(&mut Inventory)) {
    wisp_sdk::with_plugin(|d: &mut Docker| {
        if d.images.open && d.images.serial == serial {
            d.images.busy = false;
            update(&mut d.images);
            redraw();
        }
    });
}

impl Inventory {
    pub fn reset(&mut self, open: bool) {
        *self = Self {
            serial: self.serial + 1,
            open,
            ..Self::default()
        };
    }

    pub fn page(&self, request: &RowsRequest) -> Page {
        let mut items: Vec<_> = self
            .items
            .iter()
            .filter(|(id, name)| name.contains(&self.filter) || id.contains(&self.filter))
            .collect();
        if self.sort.0 == 0 {
            items.sort_by_key(|(_, name)| *name);
        }
        if self.sort.1 {
            items.reverse();
        }
        let total = items.len() as u32;
        let rows = items
            .into_iter()
            .skip(request.start as usize)
            .take(request.count as usize)
            .map(|(id, name)| Row::new(id, [name.as_str(), id.as_str()]))
            .collect();
        Page::new(total, rows)
    }

    pub fn render(&self, has_project: bool) -> Element {
        let mut nodes = vec![];
        if !self.context.is_empty() {
            nodes.push(view::text(format!(
                "Docker context {} · {}",
                self.context, self.endpoint
            )));
        }
        if !self.message.is_empty() {
            nodes.push(view::text(&self.message));
        }
        if self.bad_filter {
            nodes.push(
                view::text("Filter rejected. Use at most 4096 bytes.").tone(view::Tone::Danger),
            );
        }
        if let Some(draft) = &self.draft {
            let choices = self
                .items
                .iter()
                .filter(|(id, _)| self.selected.is_empty() || self.selected.contains(id))
                .map(|(id, name)| Choice::new(id, format!("{name} · {}", &id[7..19])))
                .collect();
            if self.endpoint.starts_with("unix:///") && draft.mount_slot().is_some() {
                nodes.push(view::toolbar([view::button(
                    "pick-mount",
                    "Choose mount folder…",
                )
                .enabled(!self.busy)]));
            }
            nodes.push(draft.render(choices, self.busy));
        } else {
            let ready = !self.busy && !self.context.is_empty();
            let can_create =
                !self.items.is_empty() && (self.items.len() <= 256 || !self.selected.is_empty());
            nodes.push(view::toolbar([
                view::button("reload", "Refresh").enabled(!self.busy),
                view::button("pull", "Pull…").enabled(ready),
                view::button("new", "Create Container").enabled(ready && can_create),
                view::button(
                    "delete",
                    format!("Remove Selected ({})…", self.selected.len()),
                )
                .enabled(ready && !self.selected.is_empty()),
                view::text_field("filter-images", "Filter images").value(&self.filter),
            ]));
            if has_project {
                nodes.push(project::controls(ready));
            }
            if !self.busy && !self.items.is_empty() && !can_create {
                nodes.push(view::text(
                    "Select images to limit the choices in Create Container.",
                ));
            }
            for result in &self.results {
                nodes.push(view::text(result));
            }
            if !self.context.is_empty() {
                nodes.push(
                    view::table(format!("images-{}", self.serial), VIEW)
                        .columns([
                            Column::new("Tags").sortable(),
                            Column::new("Image ID").sortable(),
                        ])
                        .selection(SelectionMode::Many)
                        .empty("No matching images."),
                );
            }
        }
        view::stack(nodes)
    }

    fn run(&mut self, args: Vec<String>) {
        self.busy = true;
        self.message = "Starting container…".into();
        let (serial, context) = (self.serial, self.context.clone());
        wisp_sdk::spawn(async move {
            if !verify(serial, &context).await {
                return Ok(());
            }
            let args: Vec<_> = args.iter().map(String::as_str).collect();
            let result = request(&context, &args).await;
            finish(serial, |images| {
                if let Some(out) = result {
                    images.message = format!(
                        "Started container {}",
                        out.trim().chars().take(64).collect::<String>()
                    );
                    images.draft = None;
                    images.selected.clear();
                } else {
                    images.message = "Run failed. Check the name, paths, image and daemon.".into();
                }
            });
            Ok(())
        });
    }

    pub fn cancel_pull(&mut self) {
        if let Some(pull) = &mut self.running_pull
            && !pull.cancelled
        {
            if pull.process.kill(wisp_sdk::process::Signal::Kill).is_ok() {
                pull.cancelled = true;
                let _ = pull.progress.update("Cancelling Docker pull…");
            } else {
                self.message = "Could not cancel the pull. Waiting for Docker to exit.".into();
                redraw();
            }
        }
    }

    fn pull(&mut self) {
        let prompt =
            ui::input(&InputOptions::new().title(format!("Pull image into {}", self.context)));
        let (serial, context) = (self.serial, self.context.clone());
        self.busy = true;
        wisp_sdk::spawn(async move {
            let reference = prompt.await;
            if !current(serial) {
                return Ok(());
            }
            let Some(name) = reference else {
                finish(serial, |_| {});
                return Ok(());
            };
            if name.is_empty()
                || name.starts_with('-')
                || name.len() > 512
                || name.chars().any(|c| c.is_whitespace() || c.is_control())
            {
                finish(serial, |images| {
                    images.message = "Enter an image reference.".into()
                });
                return Ok(());
            }
            wisp_sdk::with_plugin(|d: &mut Docker| d.images.message = format!("Pulling {name}…"));
            redraw();
            if !verify(serial, &context).await {
                return Ok(());
            }
            let progress =
                match ui::Progress::start("docker-pull", "Pulling Docker image…", "cancel-pull") {
                    Ok(progress) => progress,
                    Err(e) => {
                        finish(serial, |images| {
                            images.message = "Could not display pull progress.".into()
                        });
                        return Err(e);
                    }
                };
            let process = match start(&context, &["pull", &name]) {
                Ok(process) => process,
                Err(e) => {
                    finish(serial, |images| {
                        images.message = "Could not start Docker.".into()
                    });
                    return Err(e);
                }
            };
            let mut output = process.output();
            let pull = Pull {
                process,
                progress,
                cancelled: false,
            };
            let _ = wisp_sdk::commands::set_context("pulling", true);
            wisp_sdk::with_plugin(|d: &mut Docker| d.images.running_pull = Some(pull));
            // Drain without retaining daemon output. The inventory owns
            // the handle and drops it on close or context change.
            while output.next().await.is_some() {}
            if !current(serial) {
                return Ok(());
            }
            let Some(pull) =
                wisp_sdk::with_plugin(|d: &mut Docker| d.images.running_pull.take()).flatten()
            else {
                return Ok(());
            };
            let success = pull
                .process
                .try_status()
                .is_some_and(|status| status.success());
            let cancelled = pull.cancelled;
            drop(pull);
            if cancelled {
                finish(serial, |images| {
                    images.message = "Pull cancelled. Refresh to check daemon state.".into()
                });
            } else if success {
                reload(serial, vec![format!("Pulled {name}")]);
            } else {
                finish(serial, |images| {
                    images.message = "Pull failed. Check the reference and registry access.".into()
                });
            }
            Ok(())
        });
    }

    fn remove(&mut self) -> Result<()> {
        let (serial, context, ids) = (self.serial, self.context.clone(), self.selected.clone());
        if ids.is_empty() || !ids.iter().all(|id| self.items.contains_key(id)) {
            return Ok(());
        }
        let message = format!(
            "Context {} · {}\n{}",
            context,
            self.endpoint,
            ids.join("\n")
        );
        let asked = ui::confirm(
            &ConfirmOptions::new(format!("Remove {} images?", ids.len()), message, "Remove")
                .destructive(),
        )?;
        self.busy = true;
        wisp_sdk::spawn(async move {
            if !asked.await {
                finish(serial, |_| {});
                return Ok(());
            }
            let mut results = Vec::new();
            for (index, id) in ids.iter().enumerate() {
                if !verify(serial, &context).await {
                    results.extend(ids[index..].iter().map(|id| format!("Skipped {id}")));
                    finish(serial, |images| images.results = results);
                    return Ok(());
                }
                let ok = request(&context, &["image", "rm", id]).await.is_some();
                let status = if ok { "Removed" } else { "Failed to remove" };
                results.push(format!("{status} {id}"));
            }
            reload(serial, results);
            Ok(())
        });
        Ok(())
    }
}

fn reload(serial: u64, results: Vec<String>) {
    wisp_sdk::with_plugin(|d: &mut Docker| {
        if d.images.open && d.images.serial == serial {
            d.open_images();
            d.images.results = results;
        }
    });
}

impl Docker {
    pub fn open_images(&mut self) {
        self.images.reset(true);
        self.images.busy = true;
        self.images.message = "Reading Docker images…".into();
        redraw();
        let serial = self.images.serial;
        let configured = self.settings.context.clone();
        wisp_sdk::spawn(async move {
            let context = resolve(&configured).await;
            let Some(context) = context else {
                finish(serial, |images| {
                    images.message =
                        "Cannot resolve the Docker context. Switch context or refresh.".into()
                });
                return Ok(());
            };
            if !current(serial) {
                return Ok(());
            }
            let items = request(
                &context.name,
                &["image", "ls", "--no-trunc", "--format", "json"],
            )
            .await
            .and_then(|out| parse(&out));
            finish(serial, |images| {
                images.context = context.name;
                images.endpoint = context.endpoint;
                if let Some(items) = items {
                    images.items = items;
                    images.message.clear();
                } else {
                    images.message = "Cannot list images. Check the daemon and refresh.".into();
                }
                refresh_rows();
            });
            Ok(())
        });
    }

    pub fn image_event(&mut self, event: ViewEvent) -> Result<()> {
        let images = &mut self.images;
        if !images.open {
            return Ok(());
        }
        if let Some(draft) = &mut images.draft {
            if images.busy {
                return Ok(());
            }
            match event {
                ViewEvent::Clicked(id)
                    if id == "pick-mount" && images.endpoint.starts_with("unix:///") =>
                {
                    if let Some(slot) = draft.mount_slot() {
                        let picker = ui::pick_folder()?;
                        let serial = images.serial;
                        images.busy = true;
                        wisp_sdk::spawn(async move {
                            let path = picker.await;
                            finish(serial, |images| {
                                if let Some(draft) = &mut images.draft
                                    && let Some(text) = path
                                {
                                    draft.changed(view::FieldText {
                                        id: format!("mounts-{slot}-key"),
                                        text,
                                    });
                                }
                            });
                            Ok(())
                        });
                    }
                }
                ViewEvent::Changed(edit) => draft.changed(edit),
                ViewEvent::Toggled(change) if change.id == "auto-remove" => {
                    draft.auto_remove = change.on
                }
                ViewEvent::CancelForm(_) => {
                    images.draft = None;
                    images.message.clear();
                    images.selected.clear();
                }
                ViewEvent::SubmitForm(_) => {
                    if let Some(args) = draft.submit()
                        && draft
                            .image
                            .as_ref()
                            .is_some_and(|id| images.items.contains_key(id))
                    {
                        images.run(args);
                    }
                }
                _ => {}
            }
        } else {
            match event {
                ViewEvent::Sort(sort) => {
                    images.sort = (sort.column, sort.descending);
                    refresh_rows();
                }
                ViewEvent::Selection(selection) => {
                    images.selected = selection
                        .rows
                        .into_iter()
                        .filter(|id| images.items.contains_key(id))
                        .collect()
                }
                ViewEvent::Changed(edit) if edit.id == "filter-images" => {
                    images.bad_filter = edit.text.len() > 4096;
                    images.filter = if images.bad_filter {
                        String::new()
                    } else {
                        edit.text
                    };
                    refresh_rows();
                }
                ViewEvent::Clicked(id) if !images.busy => match id.as_str() {
                    "reload" => self.open_images(),
                    "new" => {
                        let mut draft = Draft::default();
                        if images.selected.len() == 1 {
                            draft.image = images.selected.first().cloned();
                        }
                        images.sort = (0, false);
                        images.draft = Some(draft);
                    }
                    "pull" => images.pull(),
                    "build-project" | "compose-up" => {
                        if let Some(root) = &self.project_root {
                            images.launch_project(&id, root)?;
                        }
                    }
                    "delete" => images.remove()?,
                    _ => {}
                },
                _ => {}
            }
        }
        redraw();
        Ok(())
    }
}

#[test]
fn never_use_a_tag_or_a_truncated_id_as_identity() {
    for id in ["redis:latest", "--help", "sha256:deadbeef"] {
        let record = serde_json::json!({"ID":id,"Repository":"redis","Tag":"latest"});
        assert!(parse(&record.to_string()).is_none());
    }
}

#[test]
fn long_tag_lists_preserve_other_images_and_full_identity() {
    let first = format!("sha256:{}", "a".repeat(64));
    let other = format!("sha256:{}", "b".repeat(64));
    let lines = (0..301)
        .map(|n| {
            serde_json::json!({
                "ID": if n==300 {&other} else {&first}, "Repository":"redis", "Tag":n.to_string()
            })
            .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    let items = parse(&lines).unwrap();
    assert!(items[&first].ends_with('…') && items[&first].len() <= 1024);
    assert_eq!(items[&other], "redis:300");
}
