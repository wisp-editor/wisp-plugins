//! The `docker` command lines the plugin runs, and the reading of what they
//! print. Nothing here calls Wisp, so `cargo test` covers it natively.

use serde::Deserialize;

/// The `ps` template. It names only the fields the plugin reads, so the
/// daemon doesn't compute sizes as it does for `{{json .}}`, and it reads
/// each Compose label with `.Label`, so a comma inside a value never splits
/// it. One JSON object per container per line.
pub const PS_TEMPLATE: &str = concat!(
    r#"{"ID":{{json .ID}},"Names":{{json .Names}},"Image":{{json .Image}},"#,
    r#""State":{{json .State}},"Status":{{json .Status}},"Ports":{{json .Ports}},"#,
    r#""HealthStatus":{{json .HealthStatus}},"#,
    r#""Project":{{json (.Label "com.docker.compose.project")}},"#,
    r#""Service":{{json (.Label "com.docker.compose.service")}},"#,
    r#""Number":{{json (.Label "com.docker.compose.container-number")}},"#,
    r#""WorkingDir":{{json (.Label "com.docker.compose.project.working_dir")}},"#,
    r#""ConfigFiles":{{json (.Label "com.docker.compose.project.config_files")}}}"#,
);

/// The container events that change what the list shows. `stop`, `kill`
/// and `restart` all end in `die` and `start`, and leaving out `exec_*`
/// keeps out the health checks and the plugin's own shells.
pub const EVENT_FILTERS: [&str; 9] = [
    "create",
    "start",
    "die",
    "destroy",
    "pause",
    "unpause",
    "rename",
    "update",
    "health_status",
];

/// What every `docker` the plugin starts has in its environment: no "What's
/// next" hints, which the CLI otherwise prints into a shell as it ends.
pub const ENV: (&str, &str) = ("DOCKER_CLI_HINTS", "false");

/// The arguments of one `docker` run: `--context <name>` first when the
/// `context` setting names one, then the subcommand's own.
pub fn args(context: &str, rest: &[&str]) -> Vec<String> {
    let mut args = Vec::with_capacity(rest.len() + 2);
    if !context.is_empty() {
        args.push("--context".to_owned());
        args.push(context.to_owned());
    }
    args.extend(rest.iter().map(|arg| (*arg).to_owned()));
    args
}

/// `ps -a --no-trunc --format <template>`.
pub fn ps_args() -> Vec<&'static str> {
    vec!["ps", "-a", "--no-trunc", "--format", PS_TEMPLATE]
}

/// `events --format json --filter type=container --filter event=...`.
pub fn events_args() -> Vec<String> {
    let mut args = vec![
        "events".to_owned(),
        "--format".to_owned(),
        "json".to_owned(),
        "--filter".to_owned(),
        "type=container".to_owned(),
    ];
    for event in EVENT_FILTERS {
        args.push("--filter".to_owned());
        args.push(format!("event={event}"));
    }
    args
}

/// What a failed `docker` run means for the tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The context the CLI was told to use doesn't exist. Holds the CLI's
    /// message.
    UnknownContext(String),
    /// The daemon can't be reached. Holds the CLI's message.
    Down(String),
}

/// The first line of the CLI's stderr that holds text.
pub fn first_line(stderr: &str) -> String {
    stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_owned()
}

/// Reads a failed run's stderr: an unknown context says `context not
/// found`; anything else from `version` or `ps` means the daemon can't be
/// reached.
pub fn classify(stderr: &str) -> Failure {
    let line = first_line(stderr);
    if stderr.contains("context not found") || stderr.contains("Failed to initialize") {
        Failure::UnknownContext(line)
    } else {
        Failure::Down(line)
    }
}

/// What `docker version --format json` says that the plugin uses.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Version {
    /// The client's version, such as `29.10.1`.
    pub client: String,
    /// The context the CLI resolved, such as `desktop-linux`.
    pub context: String,
    /// The daemon's OS, `linux` or `windows`.
    pub server_os: String,
}

#[derive(Deserialize)]
struct VersionJson {
    #[serde(rename = "Client")]
    client: Option<ClientJson>,
    #[serde(rename = "Server")]
    server: Option<ServerJson>,
}

#[derive(Deserialize)]
struct ClientJson {
    #[serde(rename = "Version", default)]
    version: String,
    #[serde(rename = "Context", default)]
    context: String,
}

#[derive(Deserialize)]
struct ServerJson {
    #[serde(rename = "Os", default)]
    os: String,
}

/// Reads `docker version --format json`. `None` when it isn't JSON, as
/// from a CLI too old to know `--format json`.
pub fn parse_version(stdout: &str) -> Option<Version> {
    let json: VersionJson = serde_json::from_str(stdout.trim()).ok()?;
    let client = json.client?;
    Some(Version {
        client: client.version,
        context: client.context,
        server_os: json.server.map(|server| server.os).unwrap_or_default(),
    })
}

/// The version in `docker --version`'s `Docker version 17.03.0-ce, build
/// 60ccb22`, or the whole text when it reads otherwise.
pub fn parse_version_text(stdout: &str) -> String {
    let line = first_line(stdout);
    line.strip_prefix("Docker version ")
        .and_then(|rest| rest.split(',').next())
        .unwrap_or(&line)
        .trim()
        .to_owned()
}

/// One line of `docker context ls --format json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct ContextEntry {
    #[serde(rename = "Name", default)]
    pub name: String,
    #[serde(rename = "Current", default)]
    pub current: bool,
    #[serde(rename = "Description", default)]
    pub description: String,
    #[serde(rename = "DockerEndpoint", default)]
    pub endpoint: String,
    #[serde(rename = "Error", default)]
    pub error: String,
}

impl ContextEntry {
    /// Its item's dimmed text in Switch Context…: the endpoint, after
    /// "current" on the context in use, as VS Code's pickers mark the
    /// active choice.
    pub fn pick_description(&self) -> String {
        match (self.current, self.endpoint.is_empty()) {
            (true, true) => "current".to_owned(),
            (true, false) => format!("current · {}", self.endpoint),
            (false, _) => self.endpoint.clone(),
        }
    }
}

/// Reads `docker context ls --format json`, one object per line. `None`
/// when a line isn't JSON.
pub fn parse_contexts(stdout: &str) -> Option<Vec<ContextEntry>> {
    stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// One container as the `ps` template prints it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct Container {
    #[serde(rename = "ID", default)]
    pub id: String,
    #[serde(rename = "Names", default)]
    pub name: String,
    #[serde(rename = "Image", default)]
    pub image: String,
    #[serde(rename = "State", default)]
    pub state: String,
    #[serde(rename = "Status", default)]
    pub status: String,
    #[serde(rename = "Ports", default)]
    pub ports: String,
    #[serde(rename = "HealthStatus", default)]
    pub health: String,
    #[serde(rename = "Project", default)]
    pub project: String,
    #[serde(rename = "Service", default)]
    pub service: String,
    #[serde(rename = "Number", default)]
    pub number: String,
    #[serde(rename = "WorkingDir", default)]
    pub working_dir: String,
    #[serde(rename = "ConfigFiles", default)]
    pub config_files: String,
}

/// Reads the `ps` template's lines. `Err` holds the first line that isn't
/// a JSON object, as from a CLI too old for the template.
pub fn parse_ps(stdout: &str) -> Result<Vec<Container>, String> {
    let mut containers = Vec::new();
    for line in stdout.lines().filter(|line| !line.trim().is_empty()) {
        match serde_json::from_str::<Container>(line) {
            Ok(container) if !container.id.is_empty() => containers.push(container),
            _ => return Err(line.trim().to_owned()),
        }
    }
    Ok(containers)
}

/// One line of `docker events --format json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// The action before any `:`, such as `die` or `health_status`.
    pub action: String,
    /// The container's full id.
    pub id: String,
    /// The container's name.
    pub name: String,
    /// When it happened, in nanoseconds since 1970.
    pub time_nano: i64,
    /// The exit code a `die` carries.
    pub exit_code: Option<i32>,
}

#[derive(Deserialize)]
struct EventJson {
    #[serde(rename = "Action", default)]
    action: String,
    #[serde(rename = "Actor", default)]
    actor: ActorJson,
    #[serde(rename = "timeNano", default)]
    time_nano: i64,
}

#[derive(Deserialize, Default)]
struct ActorJson {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "Attributes", default)]
    attributes: std::collections::BTreeMap<String, String>,
}

/// Reads one event line. `None` for a line that isn't one.
pub fn parse_event(line: &str) -> Option<Event> {
    let json: EventJson = serde_json::from_str(line.trim()).ok()?;
    if json.action.is_empty() {
        return None;
    }
    let action = json
        .action
        .split(':')
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    Some(Event {
        action,
        id: json.actor.id,
        name: json
            .actor
            .attributes
            .get("name")
            .cloned()
            .unwrap_or_default(),
        time_nano: json.time_nano,
        exit_code: json
            .actor
            .attributes
            .get("exitCode")
            .and_then(|code| code.parse().ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_context_says_so() {
        let stdout = include_str!("../tests/data/context-ls.stdout");
        let contexts = parse_contexts(stdout).unwrap();
        let descriptions: Vec<String> = contexts
            .iter()
            .map(ContextEntry::pick_description)
            .collect();
        let current = contexts.iter().position(|context| context.current).unwrap();
        assert!(descriptions[current].starts_with("current · unix://"));
        assert!(
            descriptions
                .iter()
                .filter(|text| text.starts_with("current"))
                .count()
                == 1
        );
    }

    #[test]
    fn context_goes_first() {
        assert_eq!(args("", &["ps"]), vec!["ps"]);
        assert_eq!(
            args("remote", &["version", "--format", "json"]),
            vec!["--context", "remote", "version", "--format", "json"]
        );
    }

    #[test]
    fn events_filter_each_action() {
        let args = events_args();
        assert_eq!(
            &args[..5],
            ["events", "--format", "json", "--filter", "type=container"]
        );
        assert!(args.contains(&"event=health_status".to_owned()));
        assert_eq!(args.len(), 5 + 2 * EVENT_FILTERS.len());
    }

    #[test]
    fn version_up_down_and_old() {
        let up =
            r#"{"Client":{"Version":"29.10.1","Context":"desktop-linux"},"Server":{"Os":"linux"}}"#;
        let version = parse_version(up).unwrap();
        assert_eq!(version.context, "desktop-linux");
        assert_eq!(version.server_os, "linux");
        let down = r#"{"Client":{"Version":"29.10.1","Context":"default"},"Server":null}"#;
        assert_eq!(parse_version(down).unwrap().server_os, "");
        assert_eq!(parse_version("json\n"), None);
        assert_eq!(
            parse_version_text("Docker version 17.03.0-ce, build 60ccb22\n"),
            "17.03.0-ce"
        );
    }

    #[test]
    fn failures() {
        let down = "failed to connect to the docker API at unix:///tmp/x.sock; check if the path is correct\n";
        assert!(
            matches!(classify(down), Failure::Down(line) if line.starts_with("failed to connect"))
        );
        let unknown = "Failed to initialize: unable to resolve docker endpoint: context \"x\": context not found: open ...\n";
        assert!(matches!(classify(unknown), Failure::UnknownContext(_)));
    }

    #[test]
    fn ps_lines() {
        let line = r#"{"ID":"abc","Names":"web","Image":"nginx","State":"running","Status":"Up 5 minutes","Ports":"","HealthStatus":"none","Project":"","Service":"","Number":"","WorkingDir":"","ConfigFiles":""}"#;
        let containers = parse_ps(&format!("{line}\n\n")).unwrap();
        assert_eq!(containers[0].name, "web");
        assert_eq!(parse_ps("json\njson\n"), Err("json".to_owned()));
        assert_eq!(parse_ps(""), Ok(Vec::new()));
    }

    #[test]
    fn event_lines() {
        let line = r#"{"Type":"container","Action":"health_status: healthy","Actor":{"ID":"0c63","Attributes":{"name":"web","exitCode":"137"}},"time":1,"timeNano":1796755323824509764}"#;
        let event = parse_event(line).unwrap();
        assert_eq!(event.action, "health_status");
        assert_eq!(event.exit_code, Some(137));
        assert_eq!(event.time_nano, 1796755323824509764);
        assert_eq!(parse_event("not json"), None);
    }
}
