//! Docker: a tool that lists the containers of a Docker daemon with their
//! live state, grouped by Compose project.
//!
//! While the tool is in sight the plugin checks the daemon with `docker
//! version`, lists containers with `docker ps`, and follows `docker events`,
//! re-listing 250 ms after an event and every 30 s, and streams `docker
//! stats` for the CPU and Memory columns. Compose editors share the list and events
//! while the tool is hidden. Only the visible tool runs stats.
//!
//! Rows offer Start, Stop, Restart, Show Logs and Open Shell as inline
//! buttons, Inspect as JSON in their menu, and Remove… and Down… as
//! `view_item` commands that ask first (`flows.rs`). Show Logs opens a log
//! tab per container and Open Shell a terminal (`logs.rs`); an open log
//! tab keeps the event stream running with the tool out of sight.

mod actions;
mod compose;
mod create;
mod details;
mod docker;
mod files;
mod flows;
mod images;
mod list;
mod logs;
mod runs;
mod stats;

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use serde::Deserialize;
use wisp_sdk::{
    Activation, ErrorKind, Plugin, Result,
    commands::Invocation,
    process::{Captured, Command, Process},
    runtime::{self, TimerId},
    settings::{self, Scope},
    ui::{self, PickItem, PickOptions},
    view::{self, Cell, Column, Element, Page, Row, RowsRequest, Tone, View, ViewEvent},
};

use crate::{
    docker::{Container, Failure},
    list::{Arranged, Group},
};

/// The tool's view id, and its tree's id and source.
const CONTAINERS: &str = "containers";
/// How long after an event the list is read again, so a burst (a Compose
/// project stopping) costs one `ps`.
const RELIST_AFTER_EVENT: Duration = Duration::from_millis(250);
/// The slow re-list that keeps `Status` fresh and repairs a missed event.
const RELIST_EVERY: Duration = Duration::from_secs(30);
/// Seconds between the daemon checks while Docker is down: 2, 5, 10, then
/// every 30.
const RETRY_AFTER: [u64; 4] = [2, 5, 10, 30];
/// The event stream reopens at most once in this long.
const REOPEN_GAP: Duration = Duration::from_secs(5);

/// The plugin's settings, as `wisp-plugin.toml` declares them.
#[derive(Clone, Debug, Deserialize)]
#[allow(dead_code)]
struct Settings {
    context: String,
    show_stopped: bool,
    stats: bool,
    log_tail: i64,
    log_timestamps: bool,
}

/// What the tool knows about the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Daemon {
    /// `docker version` hasn't answered yet.
    Checking,
    Up,
    /// `docker` isn't on the login shell's PATH.
    NotInstalled,
    /// The daemon can't be reached; the CLI's message.
    Down(String),
    /// The context doesn't exist; the CLI's message.
    UnknownContext(String),
    /// The CLI can't print JSON; its version.
    TooOld(String),
    /// Something else failed; what.
    Failed(String),
}

/// A row whose action is running: its badge, and once the CLI exited,
/// the count of lists started by then, so the list after it clears the
/// badge.
struct PendingEntry {
    pending: actions::Pending,
    done_at: Option<u64>,
}

/// How a `docker` run ended.
enum Ran {
    Ended(Captured),
    NotStarted(wisp_sdk::Error),
}

struct Docker {
    marks: BTreeMap<u64, (u64, Vec<wisp_sdk::workspace::Decoration>)>,
    documents: BTreeMap<u64, String>,
    watch_later: Option<TimerId>,
    runs: runs::Runs,
    images: images::Inventory,
    settings: Settings,
    project_root: Option<PathBuf>,
    daemon: Daemon,
    version: docker::Version,
    /// The endpoint of the context in use, from `docker context ls`.
    endpoint: String,
    containers: Vec<Container>,
    /// A list has arrived since the tool came into sight or the context
    /// changed.
    listed: bool,
    filter: String,
    /// The tool is open, and in sight.
    open: bool,
    visible: bool,
    /// Bumped whenever the tool stops watching or the context changes, so
    /// what a run started before reads is dropped.
    generation: u64,
    checking: bool,
    listing: bool,
    list_again: bool,
    /// The next daemon check also reads `docker context ls` for the header.
    need_contexts: bool,
    events: Option<Process>,
    /// Counts event streams, so the end of one the plugin ended on purpose
    /// is told from one that ended by itself.
    events_serial: u64,
    relist_soon: Option<TimerId>,
    relist_slow: Option<TimerId>,
    retry: Option<TimerId>,
    retries: usize,
    reopen_gap: Option<TimerId>,
    reopen_waiting: bool,
    /// Lists started so far, and the one in flight.
    lists_started: u64,
    listing_serial: u64,
    /// Containers whose action runs, by full id.
    pending: BTreeMap<String, PendingEntry>,
    stats: Option<Process>,
    stats_serial: u64,
    stats_gap: Option<TimerId>,
    stats_frames: stats::Frames,
    history: stats::History,
    /// The selected row's id, and the selected container's inspect.
    selected: Option<String>,
    details: Option<details::Inspected>,
    /// Open log tabs by the container's full id, and the follows started
    /// so far.
    tabs: BTreeMap<String, logs::LogTab>,
    follow_serial: u64,
    /// The shells opened so far, by the container's full id, so a second
    /// one's title tells it from the first.
    shells: BTreeMap<String, u32>,
}

impl Plugin for Docker {
    fn activate(activation: Activation) -> Result<Self> {
        wisp_sdk::virtual_fs::register("docker")?;
        wisp_sdk::info!("docker activated by {}", activation.reason);
        Ok(Docker {
            marks: BTreeMap::new(),
            documents: BTreeMap::new(),
            watch_later: None,
            runs: Default::default(),
            images: Default::default(),
            settings: settings::get()?,
            project_root: runtime::project_root(),
            daemon: Daemon::Checking,
            version: docker::Version::default(),
            endpoint: String::new(),
            containers: Vec::new(),
            listed: false,
            filter: String::new(),
            open: false,
            visible: false,
            generation: 0,
            checking: false,
            listing: false,
            list_again: false,
            need_contexts: true,
            events: None,
            events_serial: 0,
            relist_soon: None,
            relist_slow: None,
            retry: None,
            retries: 0,
            reopen_gap: None,
            reopen_waiting: false,
            lists_started: 0,
            listing_serial: 0,
            pending: BTreeMap::new(),
            stats: None,
            stats_serial: 0,
            stats_gap: None,
            stats_frames: stats::Frames::default(),
            history: stats::History::default(),
            selected: None,
            details: None,
            tabs: BTreeMap::new(),
            follow_serial: 0,
            shells: BTreeMap::new(),
        })
    }

    fn inlay_hints(
        &mut self,
        doc: &wisp_sdk::workspace::Snapshot,
    ) -> Result<Vec<wisp_sdk::workspace::Hint>> {
        self.marks.remove(&doc.id);
        if !self.watches_list() {
            self.listed = false;
            self.watch_later = Some(runtime::set_timer(Duration::from_millis(1), false));
        }
        self.documents.insert(doc.id, doc.path.clone());
        let (hints, mut marks) = if self.listed && self.daemon == Daemon::Up {
            compose::annotations(doc, &self.containers)
        } else {
            Default::default()
        };
        if self
            .project_root
            .as_ref()
            .is_some_and(|root| root.join("compose.yaml") == std::path::Path::new(&doc.path))
            && let Some(line) = doc
                .text
                .lines()
                .position(|line| line.starts_with("services:"))
        {
            marks.truncate(127);
            marks.push(runs::gutter(line as u32));
        }
        self.marks.insert(doc.id, (doc.revision, marks));
        Ok(hints)
    }

    fn decorations(
        &mut self,
        doc: &wisp_sdk::workspace::Snapshot,
    ) -> Result<Vec<wisp_sdk::workspace::Decoration>> {
        Ok(self
            .marks
            .get(&doc.id)
            .filter(|(revision, _)| *revision == doc.revision)
            .map(|(_, marks)| marks.clone())
            .unwrap_or_default())
    }

    fn editor_action(&mut self, action: wisp_sdk::workspace::EditorAction) -> Result<()> {
        let Some(path) = self.documents.get(&action.document) else {
            return Ok(());
        };
        if !self
            .marks
            .get(&action.document)
            .is_some_and(|(revision, marks)| {
                *revision == action.revision
                    && marks
                        .iter()
                        .flat_map(|d| d.lens.iter().chain(&d.gutter))
                        .any(|b| b.item == action.item && b.command == action.command)
            })
        {
            return Ok(());
        }
        if action.command == "run" {
            return self.runs.pick(true);
        }
        if !self.listed
            || self.daemon != Daemon::Up
            || !matches!(action.command.as_str(), "stop" | "logs")
        {
            return Ok(());
        }
        let ids = compose::targets(path, &action.item, &self.containers);
        if ids.is_empty() {
            return Ok(());
        }
        self.on_rows(&action.command, ids)
    }

    fn hints_closed(&mut self, id: u64) -> Result<()> {
        self.marks.remove(&id);
        if self.documents.remove(&id).is_some() && !self.watches_list() {
            self.stop_watching("the last Compose editor closed");
        }
        Ok(())
    }

    fn trust_changed(&mut self, trust: wisp_sdk::workspace::Trust) -> Result<()> {
        self.runs.reset(false);
        self.images.trust_changed(trust);
        Ok(())
    }

    fn deactivate(&mut self) {
        self.end_events("the plugin is stopping");
        self.stop_watching("the plugin is stopping");
        self.runs.reset(true);
        self.images.reset(false);
        self.end_all_follows("the plugin is stopping");
    }

    fn virtual_save(&mut self, request: wisp_sdk::virtual_fs::SaveRequest) -> Result<()> {
        files::save(request);
        Ok(())
    }

    fn command(&mut self, command: &str, invocation: Invocation) -> Result<()> {
        match command {
            "files" => files::browse(),
            "run" => return self.runs.pick(false),
            "cancel-pull" => self.images.cancel_pull(),
            "images" => {
                view::open(images::VIEW, None, None)?;
            }
            "refresh" => self.refresh(),
            "switch-context" => self.switch_context(),
            "toggle-stopped" => {
                settings::set("show_stopped", !self.settings.show_stopped, Scope::User)?
            }
            "start" | "stop" | "restart" | "remove" | "inspect-json" | "down" | "logs"
            | "shell" => {
                // A row's menu names its row, and a key or the palette
                // opened from the tree names the selected one. From
                // anywhere else no row comes, and a quick pick asks which.
                match invocation.view_row {
                    Some(row) if row.view.id == CONTAINERS && !row.rows.is_empty() => {
                        return self.on_rows(command, row.rows);
                    }
                    _ => self.pick(command),
                }
            }
            _ => return Err(format!("unknown command `{command}`").into()),
        }
        Ok(())
    }

    fn settings_changed(&mut self, keys: Vec<String>) -> Result<()> {
        let showed_stopped = self.settings.show_stopped;
        self.settings = settings::get()?;
        if keys.iter().any(|key| key == "context") {
            self.runs.reset(false);
            wisp_sdk::info!("context is now `{}`", self.settings.context);
            if self.images.open {
                self.open_images();
            }
            self.end_events("the context changed");
            self.stop_watching("the context changed");
            self.daemon = Daemon::Checking;
            self.version = docker::Version::default();
            self.endpoint.clear();
            self.containers.clear();
            self.refresh_documents();
            self.listed = false;
            self.details = None;
            if self.watches_list() {
                self.start_watching();
            }
        } else if keys.iter().any(|key| key == "stats") {
            match self.settings.stats {
                false => self.end_stats("the stats setting is off"),
                true if self.listed && self.daemon == Daemon::Up => self.open_stats_if_wanted(),
                true => {}
            }
        }
        if keys.iter().any(|key| key == "log_timestamps") {
            self.follow_all_again();
        }
        // Stopped rows shown again would keep the status text of the last
        // list until the next one, so turning them on lists at once.
        let shows_stopped = self.settings.show_stopped && !showed_stopped;
        if shows_stopped && self.visible && self.listed && self.daemon == Daemon::Up {
            self.relist();
        }
        self.redraw();
        Ok(())
    }

    fn timer_fired(&mut self, timer: TimerId) -> Result<()> {
        let timer = Some(timer);
        if timer == self.watch_later {
            self.watch_later = None;
            self.start_watching();
        } else if timer == self.relist_soon {
            self.relist_soon = None;
            self.relist();
        } else if timer == self.relist_slow {
            self.relist();
        } else if timer == self.retry {
            self.retry = None;
            self.check_daemon();
        } else if timer == self.stats_gap {
            self.stats_gap = None;
        } else if timer == self.reopen_gap {
            self.reopen_gap = None;
            if self.reopen_waiting {
                self.reopen_waiting = false;
                self.relist();
            }
        }
        Ok(())
    }

    fn view_opened(&mut self, view: View) -> Result<()> {
        match view.id.as_str() {
            runs::VIEW => self.runs.open = true,
            images::VIEW => self.open_images(),
            CONTAINERS => self.open = true,
            logs::LOGS => self.log_tab_opened(&view),
            _ => {}
        }
        Ok(())
    }

    fn view_closed(&mut self, view: View) -> Result<()> {
        match view.id.as_str() {
            CONTAINERS => {
                self.open = false;
                self.view_visibility(view, false)?;
            }
            runs::VIEW => self.runs.reset(true),
            images::VIEW => self.images.reset(false),
            logs::LOGS => self.log_tab_closed(&view),
            _ => {}
        }
        Ok(())
    }

    fn view_visibility(&mut self, view: View, visible: bool) -> Result<()> {
        if view.id != CONTAINERS || visible == self.visible {
            return Ok(());
        }
        self.visible = visible;
        if self.documents.is_empty() {
            if visible {
                self.start_watching();
            } else {
                self.stop_watching("the tool is out of sight");
            }
        } else if visible && self.listed && self.daemon == Daemon::Up {
            self.open_stats_if_wanted();
        } else if !visible {
            self.end_stats("the tool is out of sight");
        }
        Ok(())
    }

    fn render(&mut self, view: &View) -> Result<Element> {
        match view.id.as_str() {
            CONTAINERS => {}
            runs::VIEW => return Ok(self.runs.render()),
            images::VIEW => return Ok(self.images.render(self.project_root.is_some())),
            logs::LOGS => return Ok(self.log_render(view)),
            _ => return Ok(view::nothing()),
        }
        let toolbar = view::toolbar([
            view::button("refresh", "Refresh")
                .icon("refresh-cw")
                .tooltip("List the containers again"),
            view::toggle("show-stopped", "Show Stopped", self.settings.show_stopped).icon("eye"),
            view::button("switch-context", "Switch Context…")
                .icon("network")
                .tooltip("Choose the Docker context to use"),
            view::separator(),
            view::text_field("filter", "Filter containers").value(self.filter.as_str()),
        ]);
        Ok(view::stack([
            view::text(self.header()).tone(Tone::Muted),
            toolbar,
            self.body(),
        ]))
    }

    fn rows(&mut self, request: RowsRequest) -> Result<Page> {
        if request.view.id == images::VIEW && request.source == images::VIEW {
            return Ok(self.images.page(&request));
        }
        if request.view.id != CONTAINERS || request.source != CONTAINERS {
            return Ok(Page::empty());
        }
        let arranged = self.arrange();
        let rows: Vec<Row> = match request.parent.as_deref() {
            None => arranged
                .groups
                .iter()
                .map(|group| self.group_row(group))
                .chain(arranged.singles.iter().map(|&i| self.container_row(i)))
                .collect(),
            Some(parent) => arranged
                .groups
                .iter()
                .find(|group| group.row_id() == parent)
                .map(|group| group.shown.iter().map(|&i| self.container_row(i)).collect())
                .unwrap_or_default(),
        };
        Ok(Page::from_slice(&rows, &request))
    }

    fn view_event(&mut self, view: View, event: ViewEvent) -> Result<()> {
        if view.id == runs::VIEW {
            return self.runs.event(event);
        }
        if view.id == images::VIEW {
            return self.image_event(event);
        }
        if view.id == logs::LOGS {
            if let ViewEvent::Toggled(toggled) = event
                && toggled.id == "timestamps"
            {
                settings::set("log_timestamps", toggled.on, Scope::User)?;
            }
            return Ok(());
        }
        if view.id != CONTAINERS {
            return Ok(());
        }
        match event {
            ViewEvent::Clicked(id) => match id.as_str() {
                id if id.starts_with("copy-id-") => {
                    if let Some(container) = self.selected.as_deref().and_then(|s| self.find(s))
                        && id.strip_prefix("copy-id-") == Some(container.id.as_str())
                    {
                        ui::write_clipboard(&container.id)?;
                    }
                }
                id if id.starts_with("browse-") => self.open_published(id)?,
                "inspect-json-details" => {
                    if let Some(selected) = self.selected.clone() {
                        self.inspect_json(&selected);
                    }
                }
                "refresh" | "refresh-empty" => self.refresh(),
                "retry" => self.retry_now(),
                "switch-context" | "switch-context-empty" => self.switch_context(),
                "show-stopped-empty" => settings::set("show_stopped", true, Scope::User)?,
                _ => {}
            },
            ViewEvent::Toggled(toggled) if toggled.id == "show-stopped" => {
                settings::set("show_stopped", toggled.on, Scope::User)?
            }
            ViewEvent::Changed(field) if field.id == "filter" => {
                self.filter = field.text;
                self.redraw();
            }
            ViewEvent::RowAction(action) if action.source == CONTAINERS => {
                return self.on_rows(&action.action, action.rows);
            }
            // Enter or a double click shows the row's logs.
            ViewEvent::Activated(row) if row.source == CONTAINERS => {
                return self.on_rows(actions::LOGS, vec![row.row]);
            }
            ViewEvent::Selection(rows) if rows.source == CONTAINERS => {
                self.selected = rows.rows.into_iter().next();
                self.details = None;
                self.inspect_selected();
                view::invalidate(&view);
            }
            _ => {}
        }
        Ok(())
    }
}

impl Docker {
    fn arrange(&self) -> Arranged {
        list::arrange(
            &self.containers,
            self.project_root.as_deref(),
            self.settings.show_stopped,
            &self.filter,
        )
    }

    /// A Compose project's row: its name, a badge when it is this
    /// project's, how many of its containers run, and the group actions
    /// that apply to them. Busy while an action runs on one of them.
    fn group_row(&self, group: &Group) -> Row {
        let badge = match group.this_project {
            true => Cell::badge("this project").tone(Tone::Info),
            false => Cell::text(""),
        };
        let running = format!("{} of {} running", group.running, group.total);
        let row = Row::new(
            group.row_id(),
            [
                Cell::text(group.project.as_str()).icon("boxes"),
                badge,
                Cell::text(""),
                Cell::text(""),
                Cell::text(running),
            ],
        )
        .item_kind("group")
        .expanded();
        let members: Vec<&docker::Container> = self
            .containers
            .iter()
            .filter(|container| container.project == group.project)
            .collect();
        match members.iter().any(|c| self.pending.contains_key(&c.id)) {
            true => row.busy(true),
            false => row.actions(actions::group_actions(
                members.iter().map(|container| container.state.as_str()),
            )),
        }
    }

    /// A container's row: Name, State, Image, Ports, Status, CPU and
    /// Memory, with the actions its state allows. While an action runs on
    /// it the State badge reads `stopping…` and the like, and the row is
    /// busy with no buttons.
    fn container_row(&self, index: usize) -> Row {
        let container = &self.containers[index];
        let pending = self.pending.get(&container.id).map(|entry| entry.pending);
        let (state, tone) = match pending {
            Some(pending) => (pending.badge().to_owned(), Tone::Default),
            None => list::badge(container),
        };
        let (cpu, memory) = self.stats_cells(container);
        // The Name is the service for a Compose container, so the full
        // name goes in the tooltip.
        let name = Cell::text(list::display_name(container, &self.containers))
            .icon("container")
            .tooltip(container.name.as_str());
        let row = Row::new(
            container.id.as_str(),
            [
                name,
                Cell::badge(state).tone(tone),
                Cell::text(container.image.as_str()),
                Cell::text(list::ports(&container.ports)),
                Cell::text(container.status.as_str()),
                cpu,
                memory,
            ],
        )
        .item_kind("container");
        match pending {
            Some(_) => row.busy(true),
            None => row.actions(actions::container_actions(&container.state)),
        }
    }

    /// The dimmed line over the toolbar: the context in use and its
    /// endpoint.
    fn header(&self) -> String {
        let name = match (&self.version.context, &self.settings.context) {
            (context, _) if !context.is_empty() => context.clone(),
            (_, setting) if !setting.is_empty() => setting.clone(),
            _ => String::new(),
        };
        match (name.is_empty(), self.endpoint.is_empty()) {
            (false, false) => format!("{name} \u{b7} {}", self.endpoint),
            (false, true) => name,
            _ => "Docker".to_owned(),
        }
    }

    /// What sits under the toolbar: the tree, or an empty state.
    fn body(&self) -> Element {
        let retry = || view::button("retry", "Retry").icon("refresh-cw");
        match &self.daemon {
            Daemon::NotInstalled => view::callout(
                "Docker isn't installed, or the docker command isn't on your login shell's PATH.",
                "",
            )
            .tone(Tone::Warning)
            .children([retry()]),
            Daemon::Down(line) => view::callout("Docker isn't running.", line.as_str())
                .tone(Tone::Warning)
                .children([retry()]),
            Daemon::UnknownContext(line) => view::callout(line.as_str(), "")
                .tone(Tone::Danger)
                .children([
                    view::button("switch-context-empty", "Switch Context…").icon("network"),
                    retry(),
                ]),
            Daemon::TooOld(version) => view::callout(
                format!("This Docker CLI (version {version}) can't list containers as JSON. Update Docker."),
                "",
            )
            .tone(Tone::Warning)
            .children([retry()]),
            Daemon::Failed(line) => view::callout("Couldn't list containers.", line.as_str())
                .tone(Tone::Danger)
                .children([retry()]),
            Daemon::Checking | Daemon::Up if !self.listed => {
                view::text("Connecting to Docker…").tone(Tone::Muted)
            }
            Daemon::Checking | Daemon::Up => self.list_body(),
        }
    }

    fn list_body(&self) -> Element {
        if self.containers.is_empty() {
            return view::callout(
                "No containers.",
                "Containers you run with docker run or docker compose up show here.",
            )
            .children([view::button("refresh-empty", "Refresh").icon("refresh-cw")]);
        }
        if !self.settings.show_stopped && !self.containers.iter().any(list::is_live) {
            return view::callout("No running containers.", "").children([view::button(
                "show-stopped-empty",
                "Show Stopped",
            )
            .icon("eye")]);
        }
        let tree = view::tree(CONTAINERS, CONTAINERS)
            .columns([
                Column::new("Name"),
                Column::new("State").width(140),
                Column::new("Image").width(170),
                Column::new("Ports").width(150),
                Column::new("Status").width(200),
                Column::new("CPU").width(120).end(),
                Column::new("Memory").width(90).end(),
            ])
            .actions(Docker::tree_actions())
            .empty("No containers match the filter.");
        view::split("main", tree, self.details_pane())
    }

    /// Asks for a render and the rows again, while the tool is open.
    fn redraw(&self) {
        if self.open {
            let view = View::single(CONTAINERS);
            view::invalidate(&view);
            view::source_changed(&view, CONTAINERS, None);
        }
    }

    /// Whether the event stream should run: while the tool is in sight,
    /// or a log tab follows a container.
    fn watches_list(&self) -> bool {
        self.visible || !self.documents.is_empty()
    }

    fn refresh_documents(&mut self) {
        self.marks.clear();
        if !self.documents.is_empty() {
            wisp_sdk::workspace::invalidate_hints(None);
        }
    }

    fn wants_events(&self) -> bool {
        self.watches_list() || self.follows_logs()
    }

    /// Opens the event stream for a log tab when it isn't running and
    /// isn't waiting out the gap between reopenings.
    fn ensure_events(&mut self) {
        if self.events.is_none() && self.reopen_gap.is_none() {
            self.open_events();
        }
    }

    /// Ends the event stream once neither the tool nor a log tab needs it.
    fn drop_events_unless_wanted(&mut self, why: &str) {
        if !self.wants_events() {
            self.end_events(why);
        }
    }

    fn start_watching(&mut self) {
        wisp_sdk::info!("watching containers");
        self.need_contexts = true;
        self.check_daemon();
    }

    /// Ends the event stream unless a log tab needs it, ends stats,
    /// cancels every timer and drops what runs still read.
    fn stop_watching(&mut self, why: &str) {
        self.listed = false;
        self.generation += 1;
        self.checking = false;
        self.listing = false;
        self.list_again = false;
        self.reopen_waiting = false;
        self.retries = 0;
        self.drop_events_unless_wanted(why);
        self.end_stats(why);
        for timer in [
            self.watch_later.take(),
            self.relist_soon.take(),
            self.relist_slow.take(),
            self.retry.take(),
            self.reopen_gap.take(),
        ]
        .into_iter()
        .flatten()
        {
            runtime::cancel_timer(timer);
        }
    }

    fn end_events(&mut self, why: &str) {
        if let Some(events) = self.events.take() {
            wisp_sdk::info!("ending docker events: {why}");
            if let Err(error) = events.terminate() {
                wisp_sdk::debug!("{error}");
            }
        }
    }

    fn command_line(&self, rest: &[&str]) -> Command {
        let (key, value) = docker::ENV;
        Command::new("docker")
            .args(docker::args(&self.settings.context, rest))
            .env(key, value)
    }

    /// Runs `docker` with `rest` and hands how it ended to `done`, unless
    /// the tool stopped watching meanwhile. A spawn that fails reaches
    /// `done` at once.
    fn run(&mut self, rest: &[&str], done: fn(&mut Docker, Ran)) {
        let generation = self.generation;
        match Process::spawn(self.command_line(rest)) {
            Ok(process) => wisp_sdk::spawn(async move {
                let captured = process.wait_with_output().await;
                wisp_sdk::with_plugin(|docker: &mut Docker| {
                    if docker.generation == generation {
                        done(docker, Ran::Ended(captured));
                    }
                });
                Ok(())
            }),
            Err(error) => done(self, Ran::NotStarted(error)),
        }
    }

    /// Runs `docker` with `rest` for something the user asked for, and
    /// hands how it ended to `done` whatever the tool did meanwhile.
    fn run_then(&mut self, rest: &[&str], done: impl FnOnce(&mut Docker, Ran) + 'static) {
        match Process::spawn(self.command_line(rest)) {
            Ok(process) => wisp_sdk::spawn(async move {
                let captured = process.wait_with_output().await;
                wisp_sdk::with_plugin(|docker: &mut Docker| done(docker, Ran::Ended(captured)));
                Ok(())
            }),
            Err(error) => done(self, Ran::NotStarted(error)),
        }
    }

    fn refresh(&mut self) {
        match self.daemon {
            Daemon::Up => self.relist(),
            _ => self.retry_now(),
        }
    }

    fn retry_now(&mut self) {
        if let Some(timer) = self.retry.take() {
            runtime::cancel_timer(timer);
        }
        self.retries = 0;
        self.need_contexts = true;
        self.check_daemon();
    }

    fn check_daemon(&mut self) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.run(&["version", "--format", "json"], Docker::daemon_checked);
    }

    fn daemon_checked(&mut self, ran: Ran) {
        self.checking = false;
        let captured = match ran {
            Ran::Ended(captured) => captured,
            Ran::NotStarted(error) => return self.not_started(error),
        };
        let stdout = String::from_utf8_lossy(&captured.stdout);
        let version = docker::parse_version(&stdout);
        if let Some(version) = &version {
            self.version.context = version.context.clone();
        }
        if !captured.status.success() {
            let stderr = String::from_utf8_lossy(&captured.stderr);
            return self.failed(docker::classify(&stderr));
        }
        match version {
            Some(version) => {
                self.version = version;
                self.retries = 0;
                if let Some(timer) = self.retry.take() {
                    runtime::cancel_timer(timer);
                }
                self.daemon_up();
            }
            None => self.run(&["--version"], Docker::version_text_read),
        }
    }

    /// A CLI whose `version --format json` isn't JSON is too old: its
    /// version from `docker --version` goes in the message.
    fn version_text_read(&mut self, ran: Ran) {
        let version = match ran {
            Ran::Ended(captured) => {
                docker::parse_version_text(&String::from_utf8_lossy(&captured.stdout))
            }
            Ran::NotStarted(error) => return self.not_started(error),
        };
        self.set_daemon(Daemon::TooOld(version));
    }

    fn not_started(&mut self, error: wisp_sdk::Error) {
        if error.kind() == ErrorKind::NotFound {
            wisp_sdk::info!("`docker` isn't on the login shell's PATH");
            self.set_daemon(Daemon::NotInstalled);
        } else {
            wisp_sdk::warn!("{error}");
            self.set_daemon(Daemon::Failed(error.to_string()));
        }
    }

    fn failed(&mut self, failure: Failure) {
        match failure {
            Failure::UnknownContext(line) => {
                wisp_sdk::info!("unknown context: {line}");
                self.set_daemon(Daemon::UnknownContext(line));
            }
            Failure::Down(line) => {
                wisp_sdk::info!("docker isn't running: {line}");
                self.set_daemon(Daemon::Down(line));
                self.schedule_retry();
            }
        }
    }

    /// Leaves the list for a state with no daemon: the event stream and
    /// the re-lists stop until a check finds it again.
    fn set_daemon(&mut self, daemon: Daemon) {
        if daemon != Daemon::Up {
            self.refresh_documents();
            self.end_events("the daemon can't be reached");
            self.end_stats("the daemon can't be reached");
            for timer in [self.relist_soon.take(), self.relist_slow.take()]
                .into_iter()
                .flatten()
            {
                runtime::cancel_timer(timer);
            }
        }
        self.daemon = daemon;
        self.redraw();
    }

    /// While the tool is in sight, checks again after 2, 5 and 10 s, then
    /// every 30 s.
    fn schedule_retry(&mut self) {
        if !self.watches_list() || self.retry.is_some() {
            return;
        }
        let seconds = RETRY_AFTER[self.retries.min(RETRY_AFTER.len() - 1)];
        self.retries += 1;
        self.retry = Some(runtime::set_timer(Duration::from_secs(seconds), false));
    }

    fn daemon_up(&mut self) {
        if self.need_contexts {
            self.need_contexts = false;
            self.run(
                &["context", "ls", "--format", "json"],
                Docker::contexts_listed,
            );
        } else if self.reopen_gap.is_some() && self.events.is_none() {
            self.reopen_waiting = true;
        } else {
            self.relist();
        }
    }

    fn contexts_listed(&mut self, ran: Ran) {
        if let Ran::Ended(captured) = ran {
            let stdout = String::from_utf8_lossy(&captured.stdout);
            match docker::parse_contexts(&stdout) {
                Some(contexts) => {
                    self.endpoint = contexts
                        .iter()
                        .find(|context| context.current)
                        .map(|context| context.endpoint.clone())
                        .unwrap_or_default();
                }
                None => wisp_sdk::warn!("docker context ls printed what isn't JSON"),
            }
        }
        self.relist();
    }

    fn relist(&mut self) {
        if self.listing {
            self.list_again = true;
            return;
        }
        self.listing = true;
        self.lists_started += 1;
        self.listing_serial = self.lists_started;
        self.run(&docker::ps_args(), Docker::listed);
    }

    fn listed(&mut self, ran: Ran) {
        self.listing = false;
        let captured = match ran {
            Ran::Ended(captured) => captured,
            Ran::NotStarted(error) => return self.not_started(error),
        };
        if !captured.status.success() {
            let stderr = String::from_utf8_lossy(&captured.stderr);
            return self.failed(docker::classify(&stderr));
        }
        match docker::parse_ps(&String::from_utf8_lossy(&captured.stdout)) {
            Ok(containers) => {
                for (&id, path) in &self.documents {
                    if !self.listed
                        || self.daemon != Daemon::Up
                        || compose::statuses(path, &containers)
                            != compose::statuses(path, &self.containers)
                    {
                        self.marks.remove(&id);
                        wisp_sdk::workspace::invalidate_hints(Some(id));
                    }
                }
                self.containers = containers;
                self.listed = true;
                self.daemon = Daemon::Up;
                self.listed_pending(self.listing_serial);
                if let Some(selected) = &self.selected
                    && !selected.starts_with(list::GROUP_PREFIX)
                    && self.find(selected).is_none()
                {
                    self.details = None;
                }
                self.redraw();
            }
            Err(line) => {
                wisp_sdk::warn!("docker ps printed `{line}`, which isn't JSON");
                return self.set_daemon(Daemon::TooOld(self.version.client.clone()));
            }
        }
        if self.wants_events() {
            if self.events.is_none() {
                match self.reopen_gap {
                    Some(_) => self.reopen_waiting = true,
                    None => self.open_events(),
                }
            }
            if self.watches_list() && self.relist_slow.is_none() {
                self.relist_slow = Some(runtime::set_timer(RELIST_EVERY, true));
            }
        }
        self.open_stats_if_wanted();
        if self.list_again {
            self.list_again = false;
            self.relist();
        }
    }

    /// Starts `docker events` and reads it line by line in a task.
    fn open_events(&mut self) {
        let args = docker::events_args();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let process = match Process::spawn(self.command_line(&args)) {
            Ok(process) => process,
            Err(error) => return self.not_started(error),
        };
        wisp_sdk::info!("following docker events");
        self.events_serial += 1;
        let serial = self.events_serial;
        let mut output = process.output();
        self.events = Some(process);
        self.reopen_gap = Some(runtime::set_timer(REOPEN_GAP, false));
        wisp_sdk::spawn(async move {
            while let Some(line) = output.next_line().await {
                wisp_sdk::with_plugin(|docker: &mut Docker| {
                    if docker.events_serial == serial && docker.events.is_some() {
                        docker.event_line(&line.text);
                    }
                });
            }
            wisp_sdk::with_plugin(|docker: &mut Docker| {
                if docker.events_serial == serial && docker.events.is_some() {
                    docker.events_ended();
                }
            });
            Ok(())
        });
    }

    fn event_line(&mut self, text: &str) {
        match docker::parse_event(text) {
            Some(event) => self.on_event(event),
            None if text.trim().is_empty() => {}
            None => wisp_sdk::debug!("docker events printed `{text}`"),
        }
    }

    /// An event marks the container's log tab, and while the tool is in
    /// sight schedules a re-list 250 ms later; events within that time
    /// join it.
    fn on_event(&mut self, event: docker::Event) {
        wisp_sdk::debug!("event {} on {}", event.action, event.name);
        self.log_event(&event);
        if !self.watches_list() {
            return;
        }
        if self.selected.as_deref() == Some(event.id.as_str()) && event.action != "destroy" {
            self.inspect_selected();
        }
        if self.relist_soon.is_none() {
            self.relist_soon = Some(runtime::set_timer(RELIST_AFTER_EVENT, false));
        }
    }

    /// The stream ended by itself, as when the daemon stops or restarts:
    /// the daemon check decides between the down state and a re-list that
    /// reopens it.
    fn events_ended(&mut self) {
        self.events = None;
        wisp_sdk::info!("docker events ended by itself; checking the daemon");
        self.check_daemon();
    }

    /// Switch Context…: a quick pick of `docker context ls`, the context in
    /// use picked, that writes `context` for all projects.
    fn switch_context(&mut self) {
        let command = self.command_line(&["context", "ls", "--format", "json"]);
        let process = match Process::spawn(command) {
            Ok(process) => process,
            Err(error) => {
                ui::error(format!("Couldn't list the Docker contexts: {error}"));
                return;
            }
        };
        wisp_sdk::spawn(async move {
            let captured = process.wait_with_output().await;
            let stdout = String::from_utf8_lossy(&captured.stdout);
            let contexts = match docker::parse_contexts(&stdout) {
                Some(contexts) if captured.status.success() => contexts,
                _ => {
                    let line = docker::first_line(&String::from_utf8_lossy(&captured.stderr));
                    ui::error(format!("Couldn't list the Docker contexts: {line}"));
                    return Ok(());
                }
            };
            let contexts: Vec<_> = contexts
                .into_iter()
                .filter(|context| context.error.is_empty())
                .collect();
            let items: Vec<PickItem> = contexts
                .iter()
                .map(|context| {
                    PickItem::new(context.name.as_str())
                        .description(context.pick_description())
                        .picked(context.current)
                })
                .collect();
            let options = PickOptions::new()
                .title("Switch Context")
                .placeholder("Docker context");
            let Some(chosen) = ui::quick_pick(&items, &options).await else {
                return Ok(());
            };
            if let Some(&index) = chosen.first() {
                settings::set("context", contexts[index].name.as_str(), Scope::User)?;
            }
            Ok(())
        });
    }
}

wisp_sdk::export!(Docker);
