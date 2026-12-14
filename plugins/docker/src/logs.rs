//! Logs and shells: one log tab per container, following `docker logs`
//! piped into the tab's stream, and a new terminal for each Open Shell.
//!
//! A log tab follows `docker logs --follow --tail <log_tail> <id>`. When
//! the container stops the CLI exits, and once the `die` event and the
//! exit are both in, the tab gets a faint "Container stopped at <time>".
//! On `start` it gets "Container started at <time>" and follows again
//! with `--since` set to the `die` event's time, so no line repeats; with
//! no `die` seen (the tab opened on a stopped container) the time comes
//! from `docker inspect`'s `State.FinishedAt`. On `destroy` it gets
//! "Container removed" and the stream ends. Closing the tab ends its
//! `docker logs`. While a log tab follows a container, the event stream
//! runs even with the tool out of sight.

use wisp_sdk::{
    Result,
    process::Process,
    terminal::{self, Options},
    ui,
    view::{self, Element, Log, Tone, View},
};

use crate::{Docker, Ran, docker, list};

/// The many view of log tabs, keyed by the container's full id.
pub(crate) const LOGS: &str = "logs";

/// The shell Open Shell runs on a Linux daemon: bash where the image has
/// it, else sh.
const SHELL_SCRIPT: &str = "command -v bash >/dev/null 2>&1 && exec bash || exec sh";

/// One open log tab.
pub(crate) struct LogTab {
    /// The container's name, for the tab's title and the log.
    name: String,
    log: Log,
    /// The `docker logs` piped into `log`, while it runs.
    follow: Option<Process>,
    /// Which follow is the tab's own, so the end of one the plugin ended
    /// is ignored.
    serial: u64,
    /// The last `die` event's time, in nanoseconds, until a start uses it.
    died_at: Option<i64>,
    /// "Container stopped at" is written for that `die`.
    stop_marked: bool,
    /// A `start` that came while the old follow still ran: its time.
    started_at: Option<i64>,
    /// The container is gone; the stream has ended.
    removed: bool,
}

impl LogTab {
    fn new(name: String, log: Log) -> Self {
        LogTab {
            name,
            log,
            follow: None,
            serial: 0,
            died_at: None,
            stop_marked: false,
            started_at: None,
            removed: false,
        }
    }

    /// Appends a faint line, as the markers are.
    fn mark(&self, text: &str) {
        if let Err(error) = self.log.append(marker(text)) {
            wisp_sdk::debug!("{error}");
        }
    }

    /// Ends its `docker logs`, if one runs.
    fn end_follow(&mut self, why: &str) {
        if let Some(follow) = self.follow.take() {
            wisp_sdk::info!("ending docker logs for {}: {why}", self.name);
            if let Err(error) = follow.terminate() {
                wisp_sdk::debug!("{error}");
            }
        }
    }
}

/// A log tab's title.
pub fn title(name: &str) -> String {
    format!("{name} logs")
}

/// A marker line: ANSI faint, on a line of its own.
pub fn marker(text: &str) -> String {
    format!("\x1b[2m{text}\x1b[0m\n")
}

/// `--since` as `docker logs` reads an event's `timeNano`:
/// `<seconds>.<nanoseconds>`. The raw integer would be read as seconds.
pub fn since(time_nano: i64) -> String {
    let seconds = time_nano.div_euclid(1_000_000_000);
    let nanos = time_nano.rem_euclid(1_000_000_000);
    format!("{seconds}.{nanos:09}")
}

/// An event's time to the second, in UTC: `2026-12-08 18:42:03 UTC`.
pub fn utc(time_nano: i64) -> String {
    let seconds = time_nano.div_euclid(1_000_000_000);
    let days = seconds.div_euclid(86_400);
    let clock = seconds.rem_euclid(86_400);
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC",
        clock / 3600,
        clock % 3600 / 60,
        clock % 60
    )
}

/// `logs --follow`: with `--tail` for a new follow, with `--since` (and
/// no tail) for one that resumes after a restart.
pub fn follow_args(tail: i64, timestamps: bool, since: Option<&str>, id: &str) -> Vec<String> {
    let mut args = vec!["logs".to_owned(), "--follow".to_owned()];
    if since.is_none() {
        args.push("--tail".to_owned());
        args.push(tail.max(0).to_string());
    }
    if timestamps {
        args.push("--timestamps".to_owned());
    }
    if let Some(since) = since {
        args.push("--since".to_owned());
        args.push(since.to_owned());
    }
    args.push(id.to_owned());
    args
}

/// `exec -it <id>` with `cmd` for a Windows daemon, else `sh -c` that
/// prefers bash. The daemon keeps the shell running after its client
/// ends, until it exits or the container stops, as for any `docker exec`.
pub fn shell_args(id: &str, server_os: &str) -> Vec<String> {
    let mut args = vec!["exec".to_owned(), "-it".to_owned(), id.to_owned()];
    match server_os == "windows" {
        true => args.push("cmd".to_owned()),
        false => args.extend(["sh", "-c", SHELL_SCRIPT].map(str::to_owned)),
    }
    args
}

/// `State.FinishedAt` as `{{json .State.FinishedAt}}` prints it; `None`
/// for Go's zero time (the container never ran) or what isn't a time.
pub fn finished_at(stdout: &str) -> Option<String> {
    let text: String = serde_json::from_str(stdout.trim()).ok()?;
    match text.is_empty() || text.starts_with("0001-01-01") {
        true => None,
        false => Some(text),
    }
}

impl Docker {
    /// Whether a log tab still follows a container, which keeps the event
    /// stream running with the tool out of sight.
    pub(crate) fn follows_logs(&self) -> bool {
        self.tabs.values().any(|tab| !tab.removed)
    }

    /// Show Logs on rows: a tab per container, a group row standing for
    /// its containers.
    pub(crate) fn show_logs(&mut self, rows: Vec<String>) -> Result<()> {
        let mut ids: Vec<String> = Vec::new();
        for row in rows {
            match row.strip_prefix(list::GROUP_PREFIX) {
                Some(project) => {
                    let mut members = self.project_containers(project);
                    members.sort_by(|a, b| a.name.cmp(&b.name));
                    ids.extend(members.iter().map(|container| container.id.clone()));
                }
                None => ids.push(row),
            }
        }
        for id in ids {
            self.show_log(&id)?;
        }
        Ok(())
    }

    /// Opens the container's tab and follows its log, or brings the open
    /// tab forward.
    fn show_log(&mut self, id: &str) -> Result<()> {
        if let Some(tab) = self.tabs.get(id) {
            view::open(LOGS, Some(id), Some(&title(&tab.name)))?;
            return Ok(());
        }
        let name = self.container_name(id);
        self.tabs
            .insert(id.to_owned(), LogTab::new(name.clone(), Log::create()?));
        self.follow(id, None);
        view::open(LOGS, Some(id), Some(&title(&name)))?;
        self.ensure_events();
        Ok(())
    }

    fn container_name(&self, id: &str) -> String {
        match self.find(id) {
            Some(container) => container.name.clone(),
            None => id.chars().take(12).collect(),
        }
    }

    /// A log tab Wisp has open that the plugin doesn't follow: after a
    /// restart, each open tab follows again.
    pub(crate) fn log_tab_opened(&mut self, view: &View) {
        let Some(id) = view.key.clone() else { return };
        if self.tabs.contains_key(&id) {
            return;
        }
        let log = match Log::create() {
            Ok(log) => log,
            Err(error) => return wisp_sdk::warn!("{error}"),
        };
        wisp_sdk::info!("following the logs of {id} again");
        self.tabs
            .insert(id.clone(), LogTab::new(self.container_name(&id), log));
        self.follow(&id, None);
        view::invalidate(view);
        self.ensure_events();
    }

    /// The user closed a log tab: its `docker logs` ends, and the event
    /// stream too when nothing else needs it.
    pub(crate) fn log_tab_closed(&mut self, view: &View) {
        let Some(id) = view.key.as_deref() else {
            return;
        };
        if let Some(mut tab) = self.tabs.remove(id) {
            tab.end_follow("the tab closed");
            if !tab.removed
                && let Err(error) = tab.log.end()
            {
                wisp_sdk::debug!("{error}");
            }
        }
        self.drop_events_unless_wanted("no log tab is open and the tool is out of sight");
    }

    /// Runs `docker logs --follow` for the tab, piped into its stream.
    fn follow(&mut self, id: &str, since: Option<String>) {
        let args = follow_args(
            self.settings.log_tail,
            self.settings.log_timestamps,
            since.as_deref(),
            id,
        );
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let command = self.command_line(&args);
        self.follow_serial += 1;
        let serial = self.follow_serial;
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        let process = match Process::spawn(command) {
            Ok(process) => process,
            Err(error) => {
                wisp_sdk::warn!("{error}");
                return tab.mark(&format!("Couldn't run docker logs: {error}"));
            }
        };
        if let Err(error) = process.pipe_to(&tab.log) {
            wisp_sdk::warn!("{error}");
        }
        wisp_sdk::info!("following the logs of {}", tab.name);
        let mut output = process.output();
        tab.follow = Some(process);
        tab.serial = serial;
        let id = id.to_owned();
        wisp_sdk::spawn(async move {
            // The output goes to the stream; this only waits for the end.
            while output.next().await.is_some() {}
            wisp_sdk::with_plugin(|docker: &mut Docker| docker.follow_ended(&id, serial));
            Ok(())
        });
    }

    /// A follow ended by itself, as when its container stops.
    fn follow_ended(&mut self, id: &str, serial: u64) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        if tab.serial != serial || tab.follow.is_none() {
            return;
        }
        let status = tab.follow.take().and_then(|follow| follow.try_status());
        match status {
            Some(status) => wisp_sdk::info!("docker logs for {} ended with {status}", tab.name),
            None => wisp_sdk::info!("docker logs for {} ended", tab.name),
        }
        if let Some(died) = tab.died_at
            && !tab.stop_marked
        {
            tab.mark(&format!("Container stopped at {}", utc(died)));
            tab.stop_marked = true;
        } else if let Some(status) = status
            && !status.success()
        {
            tab.mark(&format!("docker logs ended with {status}"));
        }
        if let Some(started) = tab.started_at.take() {
            self.resume(id, started);
        }
    }

    /// An event on a container with a log tab: the markers, following
    /// again after a start, and the end after a removal.
    pub(crate) fn log_event(&mut self, event: &docker::Event) {
        let Some(tab) = self.tabs.get_mut(&event.id) else {
            return;
        };
        if tab.removed {
            return;
        }
        match event.action.as_str() {
            "die" => {
                tab.died_at = Some(event.time_nano);
                tab.stop_marked = tab.follow.is_none();
                if tab.stop_marked {
                    tab.mark(&format!("Container stopped at {}", utc(event.time_nano)));
                }
            }
            "start" => match tab.follow.is_some() {
                true => tab.started_at = Some(event.time_nano),
                false => self.resume(&event.id, event.time_nano),
            },
            "destroy" => {
                tab.end_follow("the container was removed");
                tab.removed = true;
                tab.mark("Container removed");
                if let Err(error) = tab.log.end() {
                    wisp_sdk::debug!("{error}");
                }
                view::invalidate(&View::keyed(LOGS, event.id.as_str()));
                self.drop_events_unless_wanted("no log tab follows a container");
            }
            "rename" if !event.name.is_empty() => {
                tab.name = event.name.clone();
                let view = View::keyed(LOGS, event.id.as_str());
                if let Err(error) = view::set_title(&view, &title(&tab.name)) {
                    wisp_sdk::debug!("{error}");
                }
            }
            _ => {}
        }
    }

    /// The container started again: a marker, then a follow from the
    /// `die` event's time, or from `State.FinishedAt` when no `die` came.
    fn resume(&mut self, id: &str, started: i64) {
        let Some(tab) = self.tabs.get_mut(id) else {
            return;
        };
        tab.mark(&format!("Container started at {}", utc(started)));
        tab.stop_marked = false;
        match tab.died_at.take() {
            Some(died) => self.follow(id, Some(since(died))),
            None => {
                let rest = ["inspect", "--format", "{{json .State.FinishedAt}}", id];
                let id = id.to_owned();
                self.run_then(&rest, move |docker, ran| {
                    let since = match ran {
                        Ran::Ended(captured) if captured.status.success() => {
                            finished_at(&String::from_utf8_lossy(&captured.stdout))
                        }
                        _ => {
                            wisp_sdk::warn!("couldn't read when {id} stopped");
                            None
                        }
                    };
                    docker.follow(&id, since);
                });
            }
        }
    }

    /// The Timestamps setting changed: each tab starts over in a new
    /// stream, its follow run again with or without `--timestamps`.
    pub(crate) fn follow_all_again(&mut self) {
        let ids: Vec<String> = self
            .tabs
            .iter()
            .filter(|(_, tab)| !tab.removed)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let Some(tab) = self.tabs.get_mut(&id) else {
                continue;
            };
            tab.end_follow("the timestamps setting changed");
            let log = match Log::create() {
                Ok(log) => log,
                Err(error) => {
                    wisp_sdk::warn!("{error}");
                    continue;
                }
            };
            if let Err(error) = tab.log.end() {
                wisp_sdk::debug!("{error}");
            }
            *tab = LogTab::new(std::mem::take(&mut tab.name), log);
            self.follow(&id, None);
            view::invalidate(&View::keyed(LOGS, id.as_str()));
        }
    }

    /// Ends every follow, as when the plugin stops.
    pub(crate) fn end_all_follows(&mut self, why: &str) {
        for tab in self.tabs.values_mut() {
            tab.end_follow(why);
        }
    }

    /// A log tab: the Timestamps toggle over the stream.
    pub(crate) fn log_render(&self, view: &View) -> Element {
        let Some(tab) = view.key.as_deref().and_then(|id| self.tabs.get(id)) else {
            return view::text("This tab doesn't follow a container.").tone(Tone::Muted);
        };
        let toggle =
            view::toggle("timestamps", "Timestamps", self.settings.log_timestamps).icon("clock");
        view::stack([view::toolbar([toggle]), view::log("output", &tab.log)])
    }

    /// Open Shell on rows: a new terminal for each running container.
    pub(crate) fn open_shells(&mut self, rows: Vec<String>) {
        let mut targets: Vec<(String, String)> = Vec::new();
        for row in rows {
            if row.starts_with(list::GROUP_PREFIX) {
                wisp_sdk::info!("Open Shell needs a container, not {row}");
                continue;
            }
            match self.find(&row) {
                Some(container) if container.state != "running" => {
                    ui::info(format!(
                        "{} isn't running, so it has no shell to open.",
                        container.name
                    ));
                }
                _ => targets.push((row.clone(), self.container_name(&row))),
            }
        }
        if targets.is_empty() {
            return;
        }
        // The daemon's OS decides the shell; read it first when the tool
        // hasn't.
        if self.version.server_os.is_empty() {
            self.run_then(&["version", "--format", "json"], move |docker, ran| {
                if let Ran::Ended(captured) = ran
                    && let Some(version) =
                        docker::parse_version(&String::from_utf8_lossy(&captured.stdout))
                {
                    docker.version.server_os = version.server_os;
                }
                for (id, name) in &targets {
                    docker.open_shell(id, name);
                }
            });
            return;
        }
        for (id, name) in &targets {
            self.open_shell(id, name);
        }
    }

    /// The title of the next shell in the container `id`, numbered from
    /// the second one on.
    fn shell_title(&mut self, id: &str, name: &str) -> String {
        let opened = self.shells.entry(id.to_owned()).or_default();
        *opened += 1;
        shell_title(name, *opened)
    }

    fn open_shell(&mut self, id: &str, name: &str) {
        let args = shell_args(id, &self.version.server_os);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (key, value) = docker::ENV;
        let options = Options::new("docker", self.shell_title(id, name))
            .args(docker::args(&self.settings.context, &args))
            .env(key, value);
        let shell = match terminal::open(&options) {
            Ok(shell) => shell,
            Err(error) => {
                wisp_sdk::warn!("{error}");
                ui::error(format!("Couldn't open a shell in {name}: {error}"));
                return;
            }
        };
        let name = name.to_owned();
        wisp_sdk::spawn(async move {
            match shell.exited().await {
                Some(code) => wisp_sdk::info!("the shell in {name} exited with code {code}"),
                None => wisp_sdk::info!("a signal ended the shell in {name}"),
            }
            Ok(())
        });
    }
}

/// "Shell: web-1" for the first shell in a container, "Shell: web-1 (2)"
/// for the second, as VS Code numbers terminals of one profile.
fn shell_title(name: &str, opened: u32) -> String {
    match opened {
        0 | 1 => format!("Shell: {name}"),
        n => format!("Shell: {name} ({n})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_shells_are_numbered() {
        assert_eq!(shell_title("web-1", 1), "Shell: web-1");
        assert_eq!(shell_title("web-1", 2), "Shell: web-1 (2)");
    }

    #[test]
    fn since_splits_nine_digits() {
        assert_eq!(since(1796755323824509764), "1796755323.824509764");
        assert_eq!(since(1796755323000000005), "1796755323.000000005");
    }

    #[test]
    fn utc_reads_the_event_time() {
        assert_eq!(utc(1796755323824509764), "2026-12-08 18:42:03 UTC");
        assert_eq!(utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(951_782_400 * 1_000_000_000), "2000-02-29 00:00:00 UTC");
    }

    #[test]
    fn follow_args_tail_or_since() {
        assert_eq!(
            follow_args(1000, false, None, "abc"),
            ["logs", "--follow", "--tail", "1000", "abc"]
        );
        assert_eq!(
            follow_args(1000, true, Some("1.000000002"), "abc"),
            [
                "logs",
                "--follow",
                "--timestamps",
                "--since",
                "1.000000002",
                "abc"
            ]
        );
    }

    #[test]
    fn shells_by_os() {
        assert_eq!(shell_args("abc", "linux")[3..5], ["sh", "-c"]);
        assert_eq!(shell_args("abc", "windows"), ["exec", "-it", "abc", "cmd"]);
    }

    #[test]
    fn finished_at_skips_the_zero_time() {
        assert_eq!(
            finished_at("\"2026-12-08T18:40:04.927486542Z\"\n").as_deref(),
            Some("2026-12-08T18:40:04.927486542Z")
        );
        assert_eq!(finished_at("\"0001-01-01T00:00:00Z\"\n"), None);
        assert_eq!(finished_at("not json"), None);
    }
}
