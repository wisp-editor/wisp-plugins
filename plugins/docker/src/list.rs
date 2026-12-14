//! The list as the tool shows it: Compose groups and standalone containers
//! in a stable order, filtered by Show Stopped and the filter field, with
//! the words of each cell. Nothing here calls Wisp, so `cargo test` covers
//! it natively.

use std::path::Path;

use wisp_sdk::view::Tone;

use crate::docker::Container;

/// The prefix of a group row's id, so it never meets a container's id.
pub const GROUP_PREFIX: &str = "compose:";

/// One Compose project's row and the containers under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub project: String,
    pub working_dir: String,
    pub config_files: String,
    /// Its working dir is the window's project folder or inside it.
    pub this_project: bool,
    /// How many of all its containers run, and how many it has, whatever
    /// is shown.
    pub running: usize,
    pub total: usize,
    /// The containers shown under it, as indexes into the list, in order.
    pub shown: Vec<usize>,
}

impl Group {
    pub fn row_id(&self) -> String {
        format!("{GROUP_PREFIX}{}", self.project)
    }
}

/// What the tree shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Arranged {
    /// Groups with something shown, this project's first, then by name.
    pub groups: Vec<Group>,
    /// Containers without a Compose project, by name, as indexes.
    pub singles: Vec<usize>,
    /// Containers Show Stopped would show besides these.
    pub hidden_stopped: usize,
}

/// Whether a container counts as live: running, paused or restarting.
/// Show Stopped off hides the others.
pub fn is_live(container: &Container) -> bool {
    matches!(
        container.state.as_str(),
        "running" | "paused" | "restarting"
    )
}

/// Whether the filter's text is in the container's name, service, image or
/// Compose project, ignoring case. An empty filter matches all.
pub fn matches(container: &Container, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    if filter.is_empty() {
        return true;
    }
    [
        &container.name,
        &container.service,
        &container.image,
        &container.project,
    ]
    .iter()
    .any(|text| text.to_lowercase().contains(&filter))
}

/// Whether a Compose working dir is the project folder or inside it.
pub fn in_project(working_dir: &str, project_root: Option<&Path>) -> bool {
    match project_root {
        Some(root) if !working_dir.is_empty() => Path::new(working_dir).starts_with(root),
        _ => false,
    }
}

fn number(container: &Container) -> u32 {
    container.number.parse().unwrap_or(0)
}

/// Orders the list: groups by name with this project's first, a group's
/// containers by service and number, standalone containers by name. State
/// never moves a row.
pub fn arrange(
    containers: &[Container],
    project_root: Option<&Path>,
    show_stopped: bool,
    filter: &str,
) -> Arranged {
    let mut arranged = Arranged::default();
    let shows = |c: &Container| (show_stopped || is_live(c)) && matches(c, filter);
    let mut order: Vec<usize> = (0..containers.len()).collect();
    order.sort_by(|&a, &b| {
        let (a, b) = (&containers[a], &containers[b]);
        (&a.project, &a.service, number(a), &a.name).cmp(&(
            &b.project,
            &b.service,
            number(b),
            &b.name,
        ))
    });
    for index in order {
        let container = &containers[index];
        if !show_stopped && !is_live(container) && matches(container, filter) {
            arranged.hidden_stopped += 1;
        }
        if container.project.is_empty() {
            if shows(container) {
                arranged.singles.push(index);
            }
            continue;
        }
        let group = match arranged
            .groups
            .iter_mut()
            .position(|group| group.project == container.project)
        {
            Some(position) => &mut arranged.groups[position],
            None => {
                arranged.groups.push(Group {
                    project: container.project.clone(),
                    working_dir: container.working_dir.clone(),
                    config_files: container.config_files.clone(),
                    this_project: false,
                    running: 0,
                    total: 0,
                    shown: Vec::new(),
                });
                arranged.groups.last_mut().expect("just pushed")
            }
        };
        group.total += 1;
        if container.state == "running" {
            group.running += 1;
        }
        if group.working_dir.is_empty() {
            group.working_dir = container.working_dir.clone();
        }
        if shows(container) {
            group.shown.push(index);
        }
    }
    arranged.groups.retain(|group| !group.shown.is_empty());
    for group in &mut arranged.groups {
        group.this_project = in_project(&group.working_dir, project_root);
    }
    arranged
        .groups
        .sort_by(|a, b| (!a.this_project, &a.project).cmp(&(!b.this_project, &b.project)));
    arranged
        .singles
        .sort_by(|&a, &b| containers[a].name.cmp(&containers[b].name));
    arranged
}

/// The Name cell: the service for a Compose container, with its number
/// when its group has more than one of that service, and the container's
/// name otherwise.
pub fn display_name(container: &Container, containers: &[Container]) -> String {
    if container.service.is_empty() {
        return container.name.clone();
    }
    let replicas = containers
        .iter()
        .filter(|c| c.project == container.project && c.service == container.service)
        .count();
    if replicas > 1 && !container.number.is_empty() {
        format!("{}-{}", container.service, container.number)
    } else {
        container.service.clone()
    }
}

/// The exit code in `Exited (137) 2 hours ago`.
pub fn exit_code(status: &str) -> Option<i32> {
    let rest = status.strip_prefix("Exited (")?;
    rest.split(')').next()?.trim().parse().ok()
}

/// The State badge's text and tone: success for running and healthy,
/// danger for unhealthy, dead and a non-zero exit, warning for paused and
/// restarting, default otherwise.
pub fn badge(container: &Container) -> (String, Tone) {
    match container.state.as_str() {
        "running" => match container.health.as_str() {
            "healthy" => ("running (healthy)".to_owned(), Tone::Success),
            "unhealthy" => ("running (unhealthy)".to_owned(), Tone::Danger),
            "starting" => ("running (starting)".to_owned(), Tone::Default),
            _ => ("running".to_owned(), Tone::Success),
        },
        "paused" => ("paused".to_owned(), Tone::Warning),
        "restarting" => ("restarting".to_owned(), Tone::Warning),
        "exited" => match exit_code(&container.status) {
            Some(0) => ("exited (0)".to_owned(), Tone::Default),
            Some(code) => (format!("exited ({code})"), Tone::Danger),
            None => ("exited".to_owned(), Tone::Default),
        },
        "dead" => ("dead".to_owned(), Tone::Danger),
        "" => ("unknown".to_owned(), Tone::Default),
        other => (other.to_owned(), Tone::Default),
    }
}

/// The Ports cell from `ps`'s `Ports`: `0.0.0.0:18080->80/tcp, [::]:18080->80/tcp`
/// reads `18080→80/tcp`. Published ports come first, each once (IPv4 and
/// IPv6 print the same mapping twice), then ports only exposed, at most two
/// and then `+N`.
pub fn ports(text: &str) -> String {
    let mut published: Vec<String> = Vec::new();
    let mut exposed: Vec<String> = Vec::new();
    for part in text.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        match part.split_once("->") {
            Some((host, container)) => {
                let host = match host.rsplit_once(':') {
                    Some((ip, port)) if is_any_address(ip) => port.to_owned(),
                    Some((ip, port)) => format!("{ip}:{port}"),
                    None => host.to_owned(),
                };
                let mapping = format!("{host}\u{2192}{container}");
                if !published.contains(&mapping) {
                    published.push(mapping);
                }
            }
            None => {
                if !exposed.iter().any(|p| p == part) {
                    exposed.push(part.to_owned());
                }
            }
        }
    }
    let all: Vec<String> = published.into_iter().chain(exposed).collect();
    if all.len() <= 2 {
        all.join(", ")
    } else {
        format!("{}, +{}", all[..2].join(", "), all.len() - 2)
    }
}

fn is_any_address(ip: &str) -> bool {
    matches!(ip, "0.0.0.0" | "[::]" | "::" | "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn container(name: &str, state: &str, project: &str, service: &str, number: &str) -> Container {
        Container {
            id: format!("id-{name}"),
            name: name.to_owned(),
            image: "alpine:3.19".to_owned(),
            state: state.to_owned(),
            status: String::new(),
            health: "none".to_owned(),
            project: project.to_owned(),
            service: service.to_owned(),
            number: number.to_owned(),
            working_dir: if project == "here" {
                "/src/app/deploy".to_owned()
            } else {
                format!("/elsewhere/{project}")
            },
            ..Container::default()
        }
    }

    fn sample() -> Vec<Container> {
        vec![
            container("zeta", "running", "", "", ""),
            container("shop-web-2", "running", "shop", "web", "2"),
            container("alpha", "exited", "", "", ""),
            container("shop-web-1", "exited", "shop", "web", "1"),
            container("shop-db-1", "running", "shop", "db", "1"),
            container("here-api-1", "running", "here", "api", "1"),
        ]
    }

    #[test]
    fn order_groups_this_project_first_then_singles() {
        let containers = sample();
        let arranged = arrange(&containers, Some(Path::new("/src/app")), true, "");
        let groups: Vec<&str> = arranged.groups.iter().map(|g| g.project.as_str()).collect();
        assert_eq!(groups, ["here", "shop"]);
        assert!(arranged.groups[0].this_project);
        let shop: Vec<&str> = arranged.groups[1]
            .shown
            .iter()
            .map(|&i| containers[i].name.as_str())
            .collect();
        assert_eq!(shop, ["shop-db-1", "shop-web-1", "shop-web-2"]);
        assert_eq!(
            (arranged.groups[1].running, arranged.groups[1].total),
            (2, 3)
        );
        let singles: Vec<&str> = arranged
            .singles
            .iter()
            .map(|&i| containers[i].name.as_str())
            .collect();
        assert_eq!(singles, ["alpha", "zeta"]);
    }

    #[test]
    fn show_stopped_off_and_filter() {
        let containers = sample();
        let arranged = arrange(&containers, None, false, "");
        assert_eq!(arranged.hidden_stopped, 2);
        assert_eq!(arranged.singles.len(), 1);
        assert_eq!(arranged.groups[1].shown.len(), 2);
        let arranged = arrange(&containers, None, true, "WEB");
        assert_eq!(arranged.groups.len(), 1);
        assert!(arranged.singles.is_empty());
    }

    #[test]
    fn names_of_replicas() {
        let containers = sample();
        assert_eq!(display_name(&containers[1], &containers), "web-2");
        assert_eq!(display_name(&containers[4], &containers), "db");
        assert_eq!(display_name(&containers[0], &containers), "zeta");
    }

    #[test]
    fn badges() {
        let mut c = container("a", "running", "", "", "");
        assert_eq!(badge(&c), ("running".to_owned(), Tone::Success));
        c.health = "unhealthy".to_owned();
        assert_eq!(badge(&c).1, Tone::Danger);
        c.state = "exited".to_owned();
        c.status = "Exited (137) 2 hours ago".to_owned();
        assert_eq!(badge(&c), ("exited (137)".to_owned(), Tone::Danger));
        c.status = "Exited (0) 2 hours ago".to_owned();
        assert_eq!(badge(&c), ("exited (0)".to_owned(), Tone::Default));
        c.state = "paused".to_owned();
        assert_eq!(badge(&c).1, Tone::Warning);
        c.state = "dead".to_owned();
        assert_eq!(badge(&c).1, Tone::Danger);
        c.state = "removing".to_owned();
        assert_eq!(badge(&c), ("removing".to_owned(), Tone::Default));
    }

    #[test]
    fn port_text() {
        assert_eq!(
            ports("0.0.0.0:18080->80/tcp, [::]:18080->80/tcp"),
            "18080\u{2192}80/tcp"
        );
        assert_eq!(ports(""), "");
        assert_eq!(
            ports("80/tcp, 0.0.0.0:8443->443/tcp"),
            "8443\u{2192}443/tcp, 80/tcp"
        );
        assert_eq!(
            ports("127.0.0.1:5432->5432/tcp, 0.0.0.0:1->1/tcp, 0.0.0.0:2->2/tcp, 9/udp"),
            "127.0.0.1:5432\u{2192}5432/tcp, 1\u{2192}1/tcp, +2"
        );
    }
}
