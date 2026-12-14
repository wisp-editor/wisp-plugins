//! What a container or a Compose group offers, the command lines the
//! actions run, the pending badges, and reading what a failed run says.
//! Nothing here calls Wisp, so `cargo test` covers it natively.

use crate::docker::Container;

/// The row actions, by id. Their ids are the commands' ids too.
pub const START: &str = "start";
pub const STOP: &str = "stop";
pub const RESTART: &str = "restart";
pub const LOGS: &str = "logs";
pub const SHELL: &str = "shell";
pub const INSPECT: &str = "inspect-json";

/// An action that runs `docker <verb> <ids…>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

impl Action {
    pub fn from_id(id: &str) -> Option<Action> {
        match id {
            START => Some(Action::Start),
            STOP => Some(Action::Stop),
            RESTART => Some(Action::Restart),
            _ => None,
        }
    }

    pub fn verb(self) -> &'static str {
        match self {
            Action::Start => "start",
            Action::Stop => "stop",
            Action::Restart => "restart",
        }
    }

    /// The title, as the command's and the quick pick's.
    pub fn title(self) -> &'static str {
        match self {
            Action::Start => "Start",
            Action::Stop => "Stop",
            Action::Restart => "Restart",
        }
    }

    pub fn pending(self) -> Pending {
        match self {
            Action::Start => Pending::Starting,
            Action::Stop => Pending::Stopping,
            Action::Restart => Pending::Restarting,
        }
    }

    /// Whether the action applies to a container in `state`: Start when
    /// created or exited, Stop when running, paused or restarting,
    /// Restart when not created.
    pub fn applies(self, state: &str) -> bool {
        match self {
            Action::Start => can_start(state),
            Action::Stop => is_stoppable(state),
            Action::Restart => state != "created" && state != "removing",
        }
    }
}

/// What a row shows while the plugin's command on it runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pending {
    Starting,
    Stopping,
    Restarting,
    Removing,
}

impl Pending {
    pub fn badge(self) -> &'static str {
        match self {
            Pending::Starting => "starting…",
            Pending::Stopping => "stopping…",
            Pending::Restarting => "restarting…",
            Pending::Removing => "removing…",
        }
    }
}

pub fn can_start(state: &str) -> bool {
    matches!(state, "created" | "exited")
}

/// Running, paused or restarting: Stop applies, and `docker rm` needs
/// `-f`.
pub fn is_stoppable(state: &str) -> bool {
    matches!(state, "running" | "paused" | "restarting")
}

/// The row actions a container in `state` offers, in the menu's order:
/// Start or Stop, Restart, Show Logs, Open Shell (when running), Inspect
/// as JSON.
pub fn container_actions(state: &str) -> Vec<&'static str> {
    let mut actions = Vec::with_capacity(6);
    if can_start(state) {
        actions.push(START);
    }
    if is_stoppable(state) {
        actions.push(STOP);
    }
    if Action::Restart.applies(state) {
        actions.push(RESTART);
    }
    actions.push(LOGS);
    if state == "running" {
        actions.push(SHELL);
    }
    actions.push(INSPECT);
    actions
}

/// The row actions a Compose group offers: each of Start, Stop and
/// Restart that applies to one of its containers.
pub fn group_actions<'a>(states: impl IntoIterator<Item = &'a str> + Clone) -> Vec<&'static str> {
    [Action::Start, Action::Stop, Action::Restart]
        .into_iter()
        .filter(|action| {
            states
                .clone()
                .into_iter()
                .any(|state| action.applies(state))
        })
        .map(|action| match action {
            Action::Start => START,
            Action::Stop => STOP,
            Action::Restart => RESTART,
        })
        .collect()
}

/// `rm <id>`, with `-f` for a container that isn't stopped. Anonymous
/// volumes stay (no `-v`).
pub fn rm_args(container: &Container) -> Vec<String> {
    let mut args = vec!["rm".to_owned()];
    if is_stoppable(&container.state) {
        args.push("-f".to_owned());
    }
    args.push(container.id.clone());
    args
}

/// `compose --project-directory <empty> -p <project> down`, which works
/// from the project label without its files. Volumes stay.
///
/// Compose reads `.env` from its project directory, which is the working
/// directory unless given, and the plugin's processes start in the project.
/// A project's `.env` can name a Compose file (`COMPOSE_FILE`) whose
/// `provider` service runs a program from the project on `down`, so
/// `empty`, a folder of the plugin's own, takes its place, and Down runs
/// nothing the folder supplies.
pub fn down_args(project: &str, empty: &str) -> Vec<String> {
    [
        "compose",
        "--project-directory",
        empty,
        "-p",
        project,
        "down",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The folder [`down_args`] gives Compose: `compose` in the plugin's
/// scratch folder, which holds nothing.
pub fn compose_dir(scratch: &std::path::Path) -> std::path::PathBuf {
    scratch.join("compose")
}

/// Remove…'s question and its note, plain text as a confirm's are.
pub fn remove_question(container: &Container) -> (String, String) {
    let title = format!("Remove the container {}?", container.name);
    let message = match is_stoppable(&container.state) {
        true => "It is running and will be stopped first.",
        false => "Its anonymous volumes stay.",
    };
    (title, message.to_owned())
}

/// Down…'s question and its note.
pub fn down_question(project: &str) -> (String, String) {
    (
        format!("Stop and remove the containers and networks of the Compose project {project}?"),
        "Volumes stay.".to_owned(),
    )
}

/// The ids a `docker start|stop|restart|rm` run didn't act on: it prints
/// each id it acted on, as given, one per line, and goes on past the
/// ones it can't, so a group action can partly succeed.
pub fn failed_ids(given: &[String], stdout: &str) -> Vec<String> {
    let done: Vec<&str> = stdout.lines().map(str::trim).collect();
    given
        .iter()
        .filter(|id| !done.contains(&id.as_str()))
        .cloned()
        .collect()
}

/// Whether a failed run's stderr says the daemon went away, rather than
/// that the action failed.
pub fn daemon_gone(stderr: &str) -> bool {
    stderr.contains("failed to connect to the docker API")
        || stderr.contains("Cannot connect to the Docker daemon")
}

/// The notice for a failed action: "Couldn't stop web-1: <line>". A
/// notice is plain text, so the names go in bare.
pub fn failure_notice(verb: &str, names: &[String], line: &str) -> String {
    let names = names.join(", ");
    match line.is_empty() {
        true => format!("Couldn't {verb} {names}."),
        false => format!("Couldn't {verb} {names}: {line}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn down_runs_compose_outside_the_project() {
        assert_eq!(
            down_args("wisp-kit", "/s/compose"),
            [
                "compose",
                "--project-directory",
                "/s/compose",
                "-p",
                "wisp-kit",
                "down"
            ]
        );
        assert_eq!(
            compose_dir(std::path::Path::new("/s")),
            std::path::Path::new("/s/compose")
        );
    }

    use super::*;

    fn container(state: &str) -> Container {
        Container {
            id: "abc".into(),
            name: "web-1".into(),
            state: state.into(),
            ..Container::default()
        }
    }

    #[test]
    fn actions_follow_the_state() {
        assert_eq!(
            container_actions("running"),
            vec![STOP, RESTART, LOGS, SHELL, INSPECT]
        );
        assert_eq!(container_actions("created"), vec![START, LOGS, INSPECT]);
        assert_eq!(
            container_actions("exited"),
            vec![START, RESTART, LOGS, INSPECT]
        );
        assert_eq!(
            container_actions("paused"),
            vec![STOP, RESTART, LOGS, INSPECT]
        );
        assert_eq!(container_actions("dead"), vec![RESTART, LOGS, INSPECT]);
        assert_eq!(group_actions(["running", "running"]), vec![STOP, RESTART]);
        assert_eq!(
            group_actions(["exited", "running"]),
            vec![START, STOP, RESTART]
        );
        assert_eq!(group_actions(["created"]), vec![START]);
    }

    #[test]
    fn rm_forces_only_what_runs() {
        assert_eq!(rm_args(&container("running")), ["rm", "-f", "abc"]);
        assert_eq!(rm_args(&container("paused")), ["rm", "-f", "abc"]);
        assert_eq!(rm_args(&container("exited")), ["rm", "abc"]);
        assert_eq!(
            remove_question(&container("running")).1,
            "It is running and will be stopped first."
        );
    }

    #[test]
    fn a_group_stop_can_partly_succeed() {
        // tests/data/action-group-stop: two stopped, the missing one named
        // on stderr.
        let given =
            ["wisp-kit-paused", "wisp-kit-created", "wisp-kit-no-such-id"].map(String::from);
        let stdout = include_str!("../tests/data/action-group-stop.stdout");
        assert_eq!(failed_ids(&given, stdout), ["wisp-kit-no-such-id"]);
        assert_eq!(
            failure_notice("stop", &["web-1".into()], "Error response from daemon: x"),
            "Couldn't stop web-1: Error response from daemon: x"
        );
        assert!(daemon_gone(include_str!(
            "../tests/data/version-daemon-down.stderr"
        )));
        assert!(!daemon_gone(include_str!(
            "../tests/data/action-stop-missing.stderr"
        )));
    }
}
