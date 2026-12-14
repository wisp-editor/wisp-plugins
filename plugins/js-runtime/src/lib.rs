//! Derive choices from the active file's package. Never execute a command
//! assembled from package text. The selected manager receives an argv.
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};
use wisp_sdk::{
    Activation, Plugin, Result, commands::Invocation, debug, interop, runtime, ui, workspace,
};

struct Runtimes;

#[derive(Deserialize)]
struct Project {
    package: PathBuf,
    runtime: String,
    manager: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Choice {
    File(&'static str),
    Attach(&'static str),
    Script(String, String),
}

impl Choice {
    fn name(&self) -> String {
        match self {
            Self::File(runtime) => format!("Debug current file with {runtime}"),
            Self::Attach(runtime) => format!("Attach to {runtime}"),
            Self::Script(manager, name) => format!("{manager} run {name}"),
        }
    }

    fn configuration(
        &self,
        cwd: &Path,
        file: &Path,
        endpoint: &str,
    ) -> Result<(&'static str, Value)> {
        let node = "pwa-node";
        let inspector = "js-inspector";
        let mut config = json!({"request":"launch","cwd":cwd,"sourceMaps":true});
        let kind = match self {
            Self::File(runtime) => {
                config["program"] = json!(file);
                if *runtime == "node" {
                    node
                } else {
                    config["runtime"] = json!(runtime);
                    inspector
                }
            }
            Self::Script(manager, name) => {
                config["runtimeExecutable"] = json!(manager);
                config["runtimeArgs"] = json!(["run", name]);
                node
            }
            Self::Attach(runtime) => {
                config["request"] = json!("attach");
                if *runtime == "node" {
                    let port = endpoint
                        .parse::<u16>()
                        .ok()
                        .filter(|p| *p != 0)
                        .ok_or("Expected a local inspector port.")?;
                    config["address"] = json!("127.0.0.1");
                    config["port"] = json!(port);
                    node
                } else {
                    if !local_inspector(endpoint) {
                        return Err("Paste a local inspector WebSocket URL.".into());
                    }
                    config["runtime"] = json!(runtime);
                    config["inspectorUrl"] = json!(endpoint);
                    inspector
                }
            }
        };
        if kind == node {
            config["pauseForSourceMap"] = json!(true);
            config["autoAttachChildProcesses"] = json!(true);
            config["console"] = json!("internalConsole");
        }
        Ok((kind, config))
    }
}

fn local_inspector(url: &str) -> bool {
    let Some((port, id)) = url
        .strip_prefix("ws://127.0.0.1:")
        .or_else(|| url.strip_prefix("ws://localhost:"))
        .and_then(|rest| rest.split_once('/'))
    else {
        return false;
    };
    port.len() <= 5
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
        && !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn paths(root: &Path, file: &Path, project: &Project) -> Result<(PathBuf, PathBuf)> {
    let file = file.strip_prefix(root).unwrap_or(file);
    let safe = |p: &Path| {
        p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
    };
    if file.as_os_str().is_empty()
        || !safe(file)
        || !safe(&project.package)
        || !(project.package == Path::new(".") || file.starts_with(&project.package))
    {
        return Err("Invalid package for this file.".into());
    }
    let cwd = if project.package == Path::new(".") {
        root.to_owned()
    } else {
        root.join(&project.package)
    };
    Ok((cwd, root.join(file)))
}

fn choices(project: &Project, scripts: BTreeMap<String, String>) -> Vec<Choice> {
    let mut runtimes = ["node", "bun", "deno"];
    runtimes.sort_by_key(|name| *name != project.runtime);
    let mut choices: Vec<_> = runtimes.into_iter().map(Choice::File).collect();
    let manager = project.manager.as_deref().unwrap_or("npm");
    if matches!(manager, "npm" | "pnpm" | "yarn" | "bun") {
        choices.extend(
            scripts
                .into_keys()
                .filter(|s| {
                    !s.is_empty() && !s.starts_with('-') && !s.chars().any(char::is_control)
                })
                .map(|name| Choice::Script(manager.to_owned(), name)),
        );
    }
    choices.extend(runtimes.into_iter().map(Choice::Attach));
    choices
}

async fn resolve(file: &Path) -> Result<Project> {
    let query = json!({"file":file}).to_string();
    let value = interop::request("project", &query).await?;
    Ok(serde_json::from_str(&value)?)
}

fn scripts(dir: &Path) -> Result<BTreeMap<String, String>> {
    let manifest = dir.join("package.json");
    let mut bytes = Vec::new();
    match manifest.symlink_metadata() {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Err("Expected a regular package.json".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(e.into()),
    }
    fs::File::open(manifest)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("package.json exceeds 1 MiB".into());
    }
    #[derive(Deserialize)]
    struct Package {
        #[serde(default)]
        scripts: BTreeMap<String, String>,
    }
    Ok(serde_json::from_slice::<Package>(&bytes)?.scripts)
}

impl Plugin for Runtimes {
    fn activate(_: Activation) -> Result<Self> {
        Ok(Self)
    }
    fn command(&mut self, _: &str, _: Invocation) -> Result<()> {
        let root = runtime::project_root().ok_or("Open a project first.")?;
        let active = workspace::active_editor()?.ok_or("Open a script first.")?;
        let input = PathBuf::from(active.path);
        wisp_sdk::spawn(async move {
            let project = resolve(&input).await?;
            let (cwd, file) = paths(&root, &input, &project)?;
            let scripts_before = scripts(&cwd)?;
            let items = choices(&project, scripts_before.clone());
            let labels: Vec<_> = items
                .iter()
                .map(|c| ui::PickItem::new(c.name()).description(cwd.display().to_string()))
                .collect();
            let Some(selected) =
                ui::quick_pick(&labels, &ui::PickOptions::new().title("Debug this package")).await
            else {
                return Ok(());
            };
            let Some(choice) = selected.first().and_then(|i| items.get(*i)) else {
                return Ok(());
            };
            let mut endpoint = String::new();
            if let Choice::Attach(runtime) = choice {
                let prompt = if *runtime == "node" {
                    "Local Node inspector port"
                } else {
                    "Inspector WebSocket URL from the local runtime"
                };
                let Some(answer) = ui::input(&ui::InputOptions::new().title(prompt)).await else {
                    return Ok(());
                };
                endpoint = answer.trim().into();
            }
            let current = resolve(&input).await?;
            if current.package != project.package
                || current.manager != project.manager
                || current.runtime != project.runtime
                || scripts_before != scripts(&cwd)?
            {
                return Err("The package changed. Choose a debug session again.".into());
            }
            let (ty, config) = choice.configuration(&cwd, &file, &endpoint)?;
            debug::start(&choice.name(), ty, &config)?.detach();
            Ok(())
        });
        Ok(())
    }
}

wisp_sdk::export!(Runtimes);

#[cfg(test)]
mod tests;
