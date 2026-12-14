//! The plugin's live numbers and actions: `docker stats`, the actions on
//! containers and Compose groups with their pending badges and error
//! notices, the confirms for Remove… and Down…, the quick picks the
//! palette opens without a row, Inspect as JSON, and the details beside
//! the tree.

use std::collections::BTreeSet;

use wisp_sdk::{
    Result,
    process::{Captured, Pipe, Process},
    runtime, storage,
    ui::{self, ConfirmOptions, PickItem, PickOptions},
    view::{self, Cell, Element, Sparkline, Tone},
};

use crate::{
    Daemon, Docker, PendingEntry, REOPEN_GAP,
    actions::{self, Action, Pending},
    details,
    docker::{self, Container, Failure},
    list, stats,
};

// Only explicitly published IPv4 TCP ports reachable on loopback.
// Do not turn arbitrary strings from docker ps into URLs.
fn local_ports(text: &str) -> BTreeSet<u16> {
    text.split(',')
        .filter_map(|part| {
            let (binding, target) = part.trim().split_once("->")?;
            let (host, port) = binding.split_once(':')?;
            if !matches!(host, "127.0.0.1" | "0.0.0.0")
                || target.strip_suffix("/tcp")?.parse::<u16>().ok()? == 0
            {
                return None;
            }
            port.parse::<u16>().ok().filter(|p| *p != 0)
        })
        .collect()
}

// One toolbar action even for thousands of port mappings. Keep the
// direct action bound to a specific port when there is only one.
fn port_button(container: &str, ports: &BTreeSet<u16>) -> Option<(String, String)> {
    let first = ports.first()?;
    Some(if ports.len() == 1 {
        (
            format!("browse-{container}-{first}"),
            format!("Open 127.0.0.1:{first}"),
        )
    } else {
        (
            format!("browse-{container}-choose"),
            "Open published port…".into(),
        )
    })
}

async fn choose_port(ports: BTreeSet<u16>) -> Option<u16> {
    let title = "Open published port on 127.0.0.1";
    if ports.len() == 1 {
        return ports.first().copied();
    }
    if ports.len() > 256 {
        let answer = ui::input(&ui::InputOptions::new().title(title)).await?;
        let number = answer.parse().ok().filter(|p| ports.contains(p));
        if number.is_none() {
            ui::warning("Enter a published IPv4 TCP port.");
        }
        return number;
    }
    let items: Vec<_> = ports
        .iter()
        .map(|port| PickItem::new(port.to_string()))
        .collect();
    let chosen = ui::quick_pick(&items, &PickOptions::new().title(title)).await?;
    ports.into_iter().nth(*chosen.first()? as usize)
}

#[test]
fn thousands_of_mappings_get_one_bounded_choice_action() {
    let mappings = (1..=3000)
        .map(|p| format!("0.0.0.0:{p}->80/tcp"))
        .collect::<Vec<_>>()
        .join(",");
    let ports = local_ports(&mappings);
    assert_eq!(ports.len(), 3000);
    assert_eq!(port_button("abc", &ports).unwrap().0, "browse-abc-choose");
    assert!(port_button("abc", &BTreeSet::new()).is_none());
}

#[test]
fn loopback_ports_exclude_udp_remote_and_unpublished() {
    assert_eq!(
        local_ports(
            "80/tcp, 192.0.2.1:81->80/tcp, 0.0.0.0:82->80/udp, 127.0.0.1:83->80/tcp, 0.0.0.0:83->80/tcp"
        ),
        BTreeSet::from([83])
    );
}

/// One run of `docker` that acts on containers.
pub(crate) struct Job {
    /// For the notice: "Couldn't <verb> ...".
    verb: &'static str,
    /// The arguments after `--context <name>`.
    args: Vec<String>,
    /// The ids the CLI echoes when it acts on them; empty for Down….
    given: Vec<String>,
    /// The containers that show the pending badge meanwhile.
    rows: Vec<String>,
    pending: Pending,
    /// The Compose project, for Down…'s notice.
    project: Option<String>,
}

impl Docker {
    pub(crate) fn find(&self, id: &str) -> Option<&Container> {
        self.containers.iter().find(|container| container.id == id)
    }

    pub(crate) fn project_containers(&self, project: &str) -> Vec<&Container> {
        self.containers
            .iter()
            .filter(|container| container.project == project)
            .collect()
    }

    /// A command on rows: from a row's menu (`view_row`), a key with a
    /// row, an inline button or a quick pick. Group rows (`compose:<project>`)
    /// stand for their containers.
    pub(crate) fn on_rows(&mut self, command: &str, rows: Vec<String>) -> Result<()> {
        if let Some(action) = Action::from_id(command) {
            self.act(action, &rows);
            return Ok(());
        }
        match command {
            "remove" => self.ask_remove(&rows),
            "down" => self.ask_down(&rows),
            actions::INSPECT => {
                let known: Vec<String> = rows
                    .into_iter()
                    .filter(|id| self.find(id).is_some())
                    .collect();
                for id in known {
                    self.inspect_json(&id);
                }
                Ok(())
            }
            actions::LOGS => self.show_logs(rows),
            actions::SHELL => {
                self.open_shells(rows);
                Ok(())
            }
            _ => Err(format!("unknown command `{command}`").into()),
        }
    }

    /// Start, Stop or Restart on the rows' containers the action applies
    /// to, in one `docker <verb> <ids…>`.
    fn act(&mut self, action: Action, rows: &[String]) {
        let mut ids: Vec<String> = Vec::new();
        for row in rows {
            let targets: Vec<&Container> = match row.strip_prefix(list::GROUP_PREFIX) {
                Some(project) => self.project_containers(project),
                None => self.find(row).into_iter().collect(),
            };
            for container in targets {
                if action.applies(&container.state)
                    && !self.pending.contains_key(&container.id)
                    && !ids.contains(&container.id)
                {
                    ids.push(container.id.clone());
                }
            }
        }
        if ids.is_empty() {
            wisp_sdk::info!("nothing to {}", action.verb());
            return;
        }
        let mut args = vec![action.verb().to_owned()];
        args.extend(ids.iter().cloned());
        self.start_job(Job {
            verb: action.verb(),
            args,
            given: ids.clone(),
            rows: ids,
            pending: action.pending(),
            project: None,
        });
    }

    /// Remove…: asks first, then `docker rm [-f] <id>`.
    fn ask_remove(&mut self, rows: &[String]) -> Result<()> {
        // The tree selects one row at a time, so a row menu or a key names
        // one container.
        let Some(container) = rows.iter().find_map(|id| self.find(id)).cloned() else {
            wisp_sdk::info!("Remove… needs a container row");
            return Ok(());
        };
        let (title, message) = actions::remove_question(&container);
        let asked = ui::confirm(&ConfirmOptions::new(title, message, "Remove").destructive())?;
        wisp_sdk::spawn(async move {
            if asked.await {
                wisp_sdk::with_plugin(|docker: &mut Docker| {
                    docker.start_job(Job {
                        verb: "remove",
                        args: actions::rm_args(&container),
                        given: vec![container.id.clone()],
                        rows: vec![container.id.clone()],
                        pending: Pending::Removing,
                        project: None,
                    })
                });
            }
            Ok(())
        });
        Ok(())
    }

    /// Down…: asks first, then `docker compose -p <project> down`, run
    /// with an empty folder of the plugin's own as Compose's project
    /// directory (see [`actions::down_args`]).
    fn ask_down(&mut self, rows: &[String]) -> Result<()> {
        let project = rows
            .iter()
            .find_map(|row| match row.strip_prefix(list::GROUP_PREFIX) {
                Some(project) => Some(project.to_owned()),
                None => self
                    .find(row)
                    .map(|container| container.project.clone())
                    .filter(|project| !project.is_empty()),
            });
        let Some(project) = project else {
            wisp_sdk::info!("Down… needs a Compose project");
            return Ok(());
        };
        let (title, message) = actions::down_question(&project);
        let asked = ui::confirm(&ConfirmOptions::new(title, message, "Down").destructive())?;
        wisp_sdk::spawn(async move {
            if asked.await {
                // An empty folder of the plugin's own; should making it
                // fail, Compose says so and Down fails, running nothing.
                let empty = actions::compose_dir(&storage::scratch_dir());
                if let Err(error) = wisp_sdk::fs::create_dir_all(&empty) {
                    wisp_sdk::warn!("{error}");
                }
                let empty = empty.display().to_string();
                wisp_sdk::with_plugin(|docker: &mut Docker| {
                    let rows = docker
                        .project_containers(&project)
                        .iter()
                        .map(|container| container.id.clone())
                        .collect();
                    docker.start_job(Job {
                        verb: "take down",
                        args: actions::down_args(&project, &empty),
                        given: Vec::new(),
                        rows,
                        pending: Pending::Removing,
                        project: Some(project),
                    })
                });
            }
            Ok(())
        });
        Ok(())
    }

    /// Marks the rows pending and runs the job; the re-list after it shows
    /// the real state.
    fn start_job(&mut self, job: Job) {
        for id in &job.rows {
            self.pending.insert(
                id.clone(),
                PendingEntry {
                    pending: job.pending,
                    done_at: None,
                },
            );
        }
        let args: Vec<&str> = job.args.iter().map(String::as_str).collect();
        match Process::spawn(self.command_line(&args)) {
            Ok(process) => {
                self.redraw();
                wisp_sdk::spawn(async move {
                    let captured = process.wait_with_output().await;
                    wisp_sdk::with_plugin(|docker: &mut Docker| docker.job_done(job, captured));
                    Ok(())
                });
            }
            Err(error) => {
                wisp_sdk::warn!("docker {}: {error}", job.args.join(" "));
                for id in &job.rows {
                    self.pending.remove(id);
                }
                let names = self.names(&job.given, &job.project);
                ui::error(actions::failure_notice(
                    job.verb,
                    &names,
                    &error.to_string(),
                ));
                self.redraw();
            }
        }
    }

    fn names(&self, ids: &[String], project: &Option<String>) -> Vec<String> {
        match project {
            Some(project) => vec![project.clone()],
            None => ids
                .iter()
                .map(|id| match self.find(id) {
                    Some(container) => container.name.clone(),
                    None => id.chars().take(12).collect(),
                })
                .collect(),
        }
    }

    fn job_done(&mut self, job: Job, captured: Captured) {
        if !captured.status.success() {
            let stderr = String::from_utf8_lossy(&captured.stderr);
            let stdout = String::from_utf8_lossy(&captured.stdout);
            let how = match captured.status.code {
                Some(code) => format!("exited with code {code}"),
                None => "ended by a signal".to_owned(),
            };
            wisp_sdk::warn!("docker {} {how}: {}", job.args.join(" "), stderr.trim_end());
            let line = docker::first_line(&stderr);
            if actions::daemon_gone(&stderr) {
                self.pending.clear();
                self.failed(Failure::Down(line));
                return;
            }
            let mut failed = actions::failed_ids(&job.given, &stdout);
            if failed.is_empty() {
                failed = job.given.clone();
            }
            let names = self.names(&failed, &job.project);
            ui::error(actions::failure_notice(job.verb, &names, &line));
        }
        for id in &job.rows {
            if let Some(entry) = self.pending.get_mut(id) {
                entry.done_at = Some(self.lists_started);
            }
        }
        if self.daemon == Daemon::Up && self.watches_list() {
            self.relist();
        } else {
            self.pending.retain(|_, entry| entry.done_at.is_none());
        }
        self.redraw();
    }

    /// Drops the pending badges whose job ended before the list that just
    /// arrived began.
    pub(crate) fn listed_pending(&mut self, serial: u64) {
        self.pending
            .retain(|_, entry| entry.done_at.is_none_or(|done| done >= serial));
    }

    /// A command from the palette with no row: a quick pick of the
    /// containers it applies to (Stop lists running ones), or of the
    /// Compose projects for Down…. Use the live list while the tool or
    /// a Compose document watches it. Otherwise read `docker ps` first.
    pub(crate) fn pick(&mut self, command: &str) {
        if self.watches_list() && self.listed {
            let containers = self.containers.clone();
            return self.open_pick(command.to_owned(), containers);
        }
        let process = match Process::spawn(self.command_line(&docker::ps_args())) {
            Ok(process) => process,
            Err(error) => {
                ui::error(format!("Couldn't list containers: {error}"));
                return;
            }
        };
        let command = command.to_owned();
        wisp_sdk::spawn(async move {
            let captured = process.wait_with_output().await;
            let stdout = String::from_utf8_lossy(&captured.stdout);
            let parsed = docker::parse_ps(&stdout);
            match parsed {
                Ok(containers) if captured.status.success() => {
                    wisp_sdk::with_plugin(|docker: &mut Docker| {
                        docker.open_pick(command, containers)
                    });
                }
                _ => {
                    let line = docker::first_line(&String::from_utf8_lossy(&captured.stderr));
                    ui::error(format!("Couldn't list containers: {line}"));
                }
            }
            Ok(())
        });
    }

    fn open_pick(&mut self, command: String, containers: Vec<Container>) {
        let (title, placeholder, rows, items) = match command.as_str() {
            "down" => {
                let projects: BTreeSet<&str> = containers
                    .iter()
                    .map(|container| container.project.as_str())
                    .filter(|project| !project.is_empty())
                    .collect();
                let items: Vec<PickItem> = projects
                    .iter()
                    .map(|project| {
                        let in_project = containers.iter().filter(|c| c.project == *project);
                        let running = in_project.clone().filter(|c| c.state == "running").count();
                        PickItem::new(*project)
                            .description(format!("{running} of {} running", in_project.count()))
                    })
                    .collect();
                let rows = projects
                    .iter()
                    .map(|project| format!("{}{project}", list::GROUP_PREFIX))
                    .collect();
                ("Down", "Compose project", rows, items)
            }
            _ => {
                let applies = |container: &Container| match Action::from_id(&command) {
                    Some(action) => action.applies(&container.state),
                    None => match command.as_str() {
                        "shell" => container.state == "running",
                        "remove" => container.state != "removing",
                        _ => true,
                    },
                };
                let mut chosen: Vec<&Container> =
                    containers.iter().filter(|c| applies(c)).collect();
                chosen.sort_by(|a, b| a.name.cmp(&b.name));
                let items = chosen
                    .iter()
                    .map(|container| {
                        PickItem::new(container.name.as_str()).description(format!(
                            "{} \u{b7} {}",
                            list::badge(container).0,
                            container.image
                        ))
                    })
                    .collect();
                let rows = chosen
                    .iter()
                    .map(|container| container.id.clone())
                    .collect();
                let title = match command.as_str() {
                    "remove" => "Remove",
                    "inspect-json" => "Inspect as JSON",
                    "logs" => "Show Logs",
                    "shell" => "Open Shell",
                    other => Action::from_id(other)
                        .map(Action::title)
                        .unwrap_or("Docker"),
                };
                (title, "Container", rows, items)
            }
        };
        let rows: Vec<String> = rows;
        if items.is_empty() {
            ui::info(match command.as_str() {
                "down" => "There are no Compose projects.".to_owned(),
                _ => format!("There are no containers to {}.", title.to_lowercase()),
            });
            return;
        }
        // Containers the pick offers become the plugin's list when the
        // list isn't being watched, so the command finds them by id.
        if !(self.watches_list() && self.listed) {
            self.containers = containers;
        }
        let options = PickOptions::new().title(title).placeholder(placeholder);
        let pick = ui::quick_pick(&items, &options);
        wisp_sdk::spawn(async move {
            let Some(chosen) = pick.await else {
                return Ok(());
            };
            let rows: Vec<String> = chosen
                .iter()
                .filter_map(|&i| rows.get(i).cloned())
                .collect();
            // The user's choice is a gesture, so a log tab or terminal
            // opened here takes the keyboard.
            if !rows.is_empty() {
                wisp_sdk::with_plugin(|docker: &mut Docker| docker.on_rows(&command, rows))
                    .transpose()?;
            }
            Ok(())
        });
    }

    /// Inspect as JSON: `docker inspect <id>` into
    /// `<scratch>/inspect/<name>.json`, opened in an editor.
    pub(crate) fn inspect_json(&mut self, id: &str) {
        let name = self.names(&[id.to_owned()], &None).remove(0);
        let process = match Process::spawn(self.command_line(&["inspect", id])) {
            Ok(process) => process,
            Err(error) => {
                ui::error(actions::failure_notice(
                    "inspect",
                    &[name],
                    &error.to_string(),
                ));
                return;
            }
        };
        wisp_sdk::spawn(async move {
            let captured = process.wait_with_output().await;
            if !captured.status.success() {
                let line = docker::first_line(&String::from_utf8_lossy(&captured.stderr));
                ui::error(actions::failure_notice("inspect", &[name], &line));
                return Ok(());
            }
            let folder = storage::scratch_dir().join("inspect");
            wisp_sdk::fs::create_dir_all(&folder)?;
            let path = folder.join(format!("{name}.json"));
            wisp_sdk::fs::write(&path, &captured.stdout)?;
            ui::open_file(&path)
        });
    }

    /// Reads the selected container's `docker inspect` for the details.
    pub(crate) fn inspect_selected(&mut self) {
        let Some(id) = self.selected.clone() else {
            return;
        };
        if self.find(&id).is_none() || self.daemon != Daemon::Up {
            return;
        }
        self.run(&["inspect", &id], Docker::inspected);
    }

    fn inspected(&mut self, ran: crate::Ran) {
        let crate::Ran::Ended(captured) = ran else {
            return;
        };
        match details::parse_inspect(&String::from_utf8_lossy(&captured.stdout)) {
            Some(inspected) if self.selected.as_deref() == Some(inspected.id.as_str()) => {
                self.details = Some(inspected);
                self.redraw();
            }
            Some(_) => {}
            None => wisp_sdk::debug!(
                "docker inspect: {}",
                docker::first_line(&String::from_utf8_lossy(&captured.stderr))
            ),
        }
    }

    pub(crate) fn open_published(&self, id: &str) -> Result<()> {
        let Some(container) = self.selected.as_deref().and_then(|s| self.find(s)) else {
            return Ok(());
        };
        if !self.endpoint.starts_with("unix:///") || container.state != "running" {
            return Ok(());
        }
        let ports = local_ports(&container.ports);
        if !port_button(&container.id, &ports).is_some_and(|(button, _)| id == button) {
            return Ok(());
        }
        let (generation, context, endpoint) = (
            self.generation,
            self.settings.context.clone(),
            self.endpoint.clone(),
        );
        let selected = container.id.clone();
        wisp_sdk::spawn(async move {
            let Some(port) = choose_port(ports).await else {
                return Ok(());
            };
            let url = format!("http://127.0.0.1:{port}/");
            let resolved = crate::images::resolve(&context).await;
            if !resolved.is_some_and(|c| c.endpoint == endpoint) {
                ui::error("Docker endpoint changed. Refresh before opening this port.");
                return Ok(());
            }
            let valid = || {
                wisp_sdk::with_plugin(|d: &mut Docker| {
                    d.generation == generation
                        && d.endpoint == endpoint
                        && d.selected.as_ref() == Some(&selected)
                        && d.find(&selected).is_some_and(|c| {
                            c.state == "running" && local_ports(&c.ports).contains(&port)
                        })
                })
                .unwrap_or(false)
            };
            if valid()
                && ui::confirm(&ConfirmOptions::new("Open published port?", &url, "Open"))?.await
                && valid()
            {
                ui::open_browser(&url)?;
            }
            Ok(())
        });
        Ok(())
    }

    /// The pane beside the tree: the selected row's details.
    pub(crate) fn details_pane(&self) -> Element {
        let hint = || {
            view::text("Select a container or a Compose project to see its details.")
                .tone(Tone::Muted)
        };
        let Some(selected) = self.selected.as_deref() else {
            return hint();
        };
        if let Some(project) = selected.strip_prefix(list::GROUP_PREFIX) {
            let containers = self.project_containers(project);
            if containers.is_empty() {
                return hint();
            }
            return view::markdown(details::group_markdown(project, &containers));
        }
        let Some(container) = self.find(selected) else {
            return hint();
        };
        let mut buttons = vec![
            view::button("inspect-json-details", "Inspect as JSON")
                .icon("braces")
                .tooltip("Open docker inspect's JSON in an editor"),
            view::button(format!("copy-id-{}", container.id), "Copy ID"),
        ];
        if self.endpoint.starts_with("unix:///")
            && container.state == "running"
            && let Some((id, label)) = port_button(&container.id, &local_ports(&container.ports))
        {
            buttons.push(view::button(id, label));
        }
        let mut parts = vec![view::toolbar(buttons)];
        if let Some(series) = self.live_series(container) {
            let latest = &series.latest;
            let chart = |label: &str, values: &[f64], tone| {
                view::Graphic::Line(view::Chart {
                    x_label: "Last minute, one sample per second".into(),
                    y_label: label.into(),
                    values: values.iter().map(|x| x.max(0.)).collect(),
                    maximum: stats::cpu_max(values),
                    tone,
                })
            };
            parts.push(view::visual(
                format!("CPU {}", latest.cpu),
                chart("CPU %", &series.cpu, Tone::Info),
            ));
            parts.push(view::visual(
                format!(
                    "Memory {} of {} ({})",
                    stats::memory_text(&latest.mem_usage),
                    stats::memory_limit(&latest.mem_usage),
                    latest.mem_perc
                ),
                chart("Memory %", &series.memory, Tone::Success),
            ));
        }
        match &self.details {
            Some(inspected) if inspected.id == container.id => {
                parts.push(view::markdown(inspected.markdown.as_str()))
            }
            _ => parts.push(view::text("Reading docker inspect…").tone(Tone::Muted)),
        }
        view::stack(parts)
    }

    /// A running container's samples, while the `stats` setting is on.
    fn live_series(&self, container: &Container) -> Option<&stats::Series> {
        match self.settings.stats && container.state == "running" {
            true => self.history.get(&container.id),
            false => None,
        }
    }

    /// The CPU and Memory cells: a sparkline of the last minute with the
    /// CLI's percentage beside it, and the memory in use. Blank for a
    /// container that isn't running. The memory cell's tooltip is the
    /// limit.
    pub(crate) fn stats_cells(&self, container: &Container) -> (Cell, Cell) {
        let Some(series) = self.live_series(container) else {
            return (Cell::text(""), Cell::text(""));
        };
        let cpu = Sparkline::new(series.cpu.clone(), series.latest.cpu.as_str())
            .max(stats::cpu_max(&series.cpu));
        let mut memory = Cell::text(stats::memory_text(&series.latest.mem_usage));
        let limit = stats::memory_limit(&series.latest.mem_usage);
        if !limit.is_empty() {
            memory = memory.tooltip(format!("Limit {limit}"));
        }
        (Cell::from(cpu), memory)
    }

    pub(crate) fn wants_stats(&self) -> bool {
        self.visible && self.settings.stats
    }

    /// Starts streaming `docker stats` after a list, unless it runs or
    /// started less than 5 s ago.
    pub(crate) fn open_stats_if_wanted(&mut self) {
        if !self.wants_stats() || self.stats.is_some() || self.stats_gap.is_some() {
            return;
        }
        let args = ["stats", "--no-trunc", "--format", "json"];
        let process = match Process::spawn(self.command_line(&args)) {
            Ok(process) => process,
            Err(error) => {
                // Not `not_started`: a failing stats stream leaves the list
                // as it is.
                wisp_sdk::warn!("couldn't start docker stats: {error}");
                return;
            }
        };
        wisp_sdk::info!("following docker stats");
        self.stats_serial += 1;
        let serial = self.stats_serial;
        let mut output = process.output();
        self.stats = Some(process);
        self.stats_gap = Some(runtime::set_timer(REOPEN_GAP, false));
        wisp_sdk::spawn(async move {
            while let Some(chunk) = output.next().await {
                wisp_sdk::with_plugin(|docker: &mut Docker| {
                    if docker.stats_serial != serial || docker.stats.is_none() {
                        return;
                    }
                    match chunk.pipe {
                        Pipe::Stdout => docker.stats_bytes(&chunk.bytes),
                        Pipe::Stderr => wisp_sdk::debug!(
                            "docker stats: {}",
                            String::from_utf8_lossy(&chunk.bytes).trim_end()
                        ),
                    }
                });
            }
            wisp_sdk::with_plugin(|docker: &mut Docker| {
                if docker.stats_serial == serial && docker.stats.is_some() {
                    docker.stats = None;
                    wisp_sdk::info!("docker stats ended by itself");
                    docker.forget_stats();
                    docker.redraw();
                }
            });
            Ok(())
        });
    }

    fn stats_bytes(&mut self, bytes: &[u8]) {
        let mut kept = false;
        for frame in self.stats_frames.push(bytes) {
            kept |= self.history.frame(frame);
        }
        if kept {
            self.redraw();
        }
    }

    fn forget_stats(&mut self) {
        self.stats_frames = stats::Frames::default();
        self.history.clear();
    }

    /// Ends the stats stream and drops its history.
    pub(crate) fn end_stats(&mut self, why: &str) {
        if let Some(stats) = self.stats.take() {
            wisp_sdk::info!("ending docker stats: {why}");
            if let Err(error) = stats.terminate() {
                wisp_sdk::debug!("{error}");
            }
        }
        if let Some(timer) = self.stats_gap.take() {
            runtime::cancel_timer(timer);
        }
        self.forget_stats();
    }

    /// The tree's view, for the inline buttons and the pane beside it. The
    /// row menu parts them as the design does: Start, Stop, Restart; Show
    /// Logs, Open Shell; Inspect as JSON.
    pub(crate) fn tree_actions() -> [view::RowAction; 6] {
        use view::RowAction;
        [
            RowAction::new(actions::START, "Start")
                .icon("play")
                .inline()
                .group("state"),
            RowAction::new(actions::STOP, "Stop")
                .icon("square")
                .inline()
                .group("state"),
            RowAction::new(actions::RESTART, "Restart")
                .icon("rotate-ccw")
                .inline()
                .group("state"),
            RowAction::new(actions::LOGS, "Show Logs")
                .icon("scroll-text")
                .inline()
                .group("open"),
            RowAction::new(actions::SHELL, "Open Shell")
                .icon("square-terminal")
                .inline()
                .group("open"),
            RowAction::new(actions::INSPECT, "Inspect as JSON")
                .icon("braces")
                .group("inspect"),
        ]
    }
}
