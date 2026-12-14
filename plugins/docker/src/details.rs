//! The details beside the tree: `docker inspect`'s object for a container,
//! or a Compose group's labels, as Markdown sections of key and value
//! tables. Nothing here calls Wisp, so `cargo test` covers it natively.

use serde_json::Value;

use crate::{docker::Container, list};

/// What the details pane needs from one `docker inspect` object.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspected {
    pub id: String,
    /// The container's name without the leading `/`.
    pub name: String,
    pub markdown: String,
}

/// Reads `docker inspect <id>`'s output, a JSON array of one object.
pub fn parse_inspect(stdout: &str) -> Option<Inspected> {
    let array: Value = serde_json::from_str(stdout).ok()?;
    let object = array.as_array()?.first()?;
    let id = text(object, "/Id");
    if id.is_empty() {
        return None;
    }
    Some(Inspected {
        id,
        name: text(object, "/Name").trim_start_matches('/').to_owned(),
        markdown: container_markdown(object),
    })
}

/// The string at a JSON pointer, or empty.
fn text(value: &Value, pointer: &str) -> String {
    match value.pointer(pointer) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

/// A command line from a JSON array of words, or a string.
fn words(value: &Value, pointer: &str) -> String {
    match value.pointer(pointer) {
        Some(Value::Array(words)) => words
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" "),
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

/// Escapes what Markdown would read as markup inside a table cell.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '|' | '*' | '_' | '`' | '<' | '>' | '[' | ']' | '#' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

/// A time as Docker prints it (`2026-12-08T18:40:45.62916213Z`) to the
/// second (`2026-12-08 18:40:45 UTC`); Go's zero time reads nothing.
pub fn time(text: &str) -> String {
    if text.is_empty() || text.starts_with("0001-01-01") {
        return String::new();
    }
    let (date, rest) = text.split_once('T').unwrap_or((text, ""));
    let clock: String = rest.chars().take(8).collect();
    match clock.is_empty() {
        true => date.to_owned(),
        false => format!("{date} {clock} UTC"),
    }
}

/// A section: a heading over a table with `headers`; rows with an empty
/// first cell are left out, and a section with no rows is too.
fn section(out: &mut String, title: &str, headers: &[&str], rows: &[Vec<String>]) {
    let rows: Vec<&Vec<String>> = rows
        .iter()
        .filter(|row| row.iter().skip(1).any(|cell| !cell.is_empty()) || headers.len() == 1)
        .collect();
    if rows.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(&format!("### {title}\n\n"));
    out.push_str(&format!("| {} |\n", headers.join(" | ")));
    out.push_str(&format!("|{}\n", " --- |".repeat(headers.len())));
    for row in rows {
        let cells: Vec<String> = row.iter().map(|cell| escape(cell)).collect();
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
}

fn pair(key: &str, value: String) -> Vec<String> {
    vec![key.to_owned(), value]
}

/// A container's sections: Overview, Ports, Mounts, Networks, Compose
/// (when its labels are there), Labels, Environment.
fn container_markdown(object: &Value) -> String {
    let mut out = String::new();
    let state = text(object, "/State/Status");
    let mut state_line = state.clone();
    let health = text(object, "/State/Health/Status");
    if !health.is_empty() {
        state_line.push_str(&format!(" ({health})"));
    }
    let started = time(&text(object, "/State/StartedAt"));
    let finished = time(&text(object, "/State/FinishedAt"));
    let running = object
        .pointer("/State/Running")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let exit_code = text(object, "/State/ExitCode");
    let mut platform = text(object, "/ImageManifestDescriptor/platform/os");
    let arch = text(object, "/ImageManifestDescriptor/platform/architecture");
    if !arch.is_empty() {
        platform = format!("{platform}/{arch}");
        let variant = text(object, "/ImageManifestDescriptor/platform/variant");
        if !variant.is_empty() {
            platform = format!("{platform}/{variant}");
        }
    }
    if platform.is_empty() {
        platform = text(object, "/Platform");
    }
    let mut restart = text(object, "/HostConfig/RestartPolicy/Name");
    let count = text(object, "/RestartCount");
    if !count.is_empty() && count != "0" {
        restart = format!("{restart}, restarted {count} times");
    }
    let mut overview = vec![
        pair(
            "Name",
            text(object, "/Name").trim_start_matches('/').to_owned(),
        ),
        pair("ID", text(object, "/Id")),
        pair("Image", text(object, "/Config/Image")),
        pair("Image ID", text(object, "/Image")),
        pair("Digest", text(object, "/ImageManifestDescriptor/digest")),
        pair("State", state_line),
    ];
    match running {
        true => overview.push(pair("Started", started)),
        false => {
            overview.push(pair("Finished", finished));
            if !state.is_empty() && state != "created" {
                overview.push(pair("Exit code", exit_code));
            }
        }
    }
    overview.extend([
        pair("Restart policy", restart),
        pair("Command", words(object, "/Config/Cmd")),
        pair("Entrypoint", words(object, "/Config/Entrypoint")),
        pair("Created", time(&text(object, "/Created"))),
        pair("Platform", platform),
    ]);
    section(&mut out, "Overview", &["Field", "Value"], &overview);

    let mut ports = Vec::new();
    if let Some(Value::Object(map)) = object.pointer("/NetworkSettings/Ports") {
        for (port, bindings) in map {
            let mut hosts: Vec<String> = Vec::new();
            for binding in bindings.as_array().into_iter().flatten() {
                let ip = text(binding, "/HostIp");
                let host_port = text(binding, "/HostPort");
                let host = match ip.as_str() {
                    "" | "0.0.0.0" | "::" => host_port,
                    _ => format!("{ip}:{host_port}"),
                };
                if !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
            let hosts = match hosts.is_empty() {
                true => "not published".to_owned(),
                false => hosts.join(", "),
            };
            ports.push(vec![port.clone(), hosts]);
        }
    }
    section(&mut out, "Ports", &["Container", "Host"], &ports);

    let mounts: Vec<Vec<String>> = object
        .pointer("/Mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|mount| {
            let mut source = text(mount, "/Name");
            if source.is_empty() {
                source = text(mount, "/Source");
            }
            let mut mode = text(mount, "/Mode");
            let writable = mount.pointer("/RW").and_then(Value::as_bool);
            if mode.is_empty() {
                mode = match writable {
                    Some(false) => "ro".to_owned(),
                    _ => "rw".to_owned(),
                };
            }
            vec![source, text(mount, "/Destination"), mode]
        })
        .collect();
    section(
        &mut out,
        "Mounts",
        &["Source", "Destination", "Mode"],
        &mounts,
    );

    let mut networks = Vec::new();
    if let Some(Value::Object(map)) = object.pointer("/NetworkSettings/Networks") {
        for (name, network) in map {
            networks.push(vec![
                name.clone(),
                text(network, "/IPAddress"),
                text(network, "/Gateway"),
            ]);
        }
    }
    section(
        &mut out,
        "Networks",
        &["Network", "IP address", "Gateway"],
        &networks,
    );

    let label = |key: &str| {
        object
            .pointer("/Config/Labels")
            .and_then(|labels| labels.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let project = label("com.docker.compose.project");
    if !project.is_empty() {
        section(
            &mut out,
            "Compose",
            &["Field", "Value"],
            &[
                pair("Project", project),
                pair("Service", label("com.docker.compose.service")),
                pair(
                    "Working dir",
                    label("com.docker.compose.project.working_dir"),
                ),
                pair(
                    "Config files",
                    label("com.docker.compose.project.config_files"),
                ),
            ],
        );
    }

    let mut labels: Vec<Vec<String>> = Vec::new();
    if let Some(Value::Object(map)) = object.pointer("/Config/Labels") {
        for (key, value) in map {
            labels.push(vec![key.clone(), value.as_str().unwrap_or("").to_owned()]);
        }
    }
    labels.sort();
    section(&mut out, "Labels", &["Name", "Value"], &labels);

    let environment: Vec<Vec<String>> = object
        .pointer("/Config/Env")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|entry| {
            let (key, value) = entry.split_once('=').unwrap_or((entry, ""));
            vec![key.to_owned(), value.to_owned()]
        })
        .collect();
    section(&mut out, "Environment", &["Name", "Value"], &environment);
    out
}

/// A Compose group's details: the project, its working dir and config
/// files, and its containers with their states.
pub fn group_markdown(project: &str, containers: &[&Container]) -> String {
    let mut out = String::new();
    let first = containers.first();
    section(
        &mut out,
        "Compose project",
        &["Field", "Value"],
        &[
            pair("Project", project.to_owned()),
            pair(
                "Working dir",
                first.map(|c| c.working_dir.clone()).unwrap_or_default(),
            ),
            pair(
                "Config files",
                first.map(|c| c.config_files.clone()).unwrap_or_default(),
            ),
        ],
    );
    let rows: Vec<Vec<String>> = containers
        .iter()
        .map(|container| vec![container.name.clone(), list::badge(container).0])
        .collect();
    section(&mut out, "Containers", &["Name", "State"], &rows);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_compose_container() {
        let inspected =
            parse_inspect(include_str!("../tests/data/inspect-compose.stdout")).unwrap();
        assert_eq!(inspected.name, "wisp-kit-web-1");
        let md = &inspected.markdown;
        assert!(md.starts_with(
            "### Overview\n\n| Field | Value |\n| --- | --- |\n| Name | wisp-kit-web-1 |\n"
        ));
        assert!(md.contains("| State | running |"));
        assert!(md.contains("| Started | 2026-12-08 18:40:45 UTC |"));
        assert!(md.contains("| Platform | linux/arm64/v8 |"));
        assert!(
            md.contains("### Ports\n\n| Container | Host |\n| --- | --- |\n| 80/tcp | 18081 |\n")
        );
        assert!(md.contains("| wisp-kit\\_default |"));
        assert!(md.contains("### Compose\n"));
        assert!(md.contains("| Service | web |"));
        assert!(md.contains("| NGINX\\_VERSION | 1.27.5 |"));
        assert!(!md.contains("Exit code"));
    }

    #[test]
    fn a_container_with_a_health_check() {
        let inspected = parse_inspect(include_str!("../tests/data/inspect-nginx.stdout")).unwrap();
        assert_eq!(inspected.name, "wisp-kit-web");
        assert!(inspected.markdown.contains("| State | running (healthy) |"));
        assert!(!inspected.markdown.contains("### Compose"));
    }

    #[test]
    fn missing_and_times() {
        assert_eq!(parse_inspect("[]\n"), None);
        assert_eq!(time("0001-01-01T00:00:00Z"), "");
        assert_eq!(escape("a|b*c"), "a\\|b\\*c");
    }
}
