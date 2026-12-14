//! A command owns its picker, preview and process until completion.
mod package;

use package::{Package, display, inventory};
use std::{cell::Cell, rc::Rc};
use wisp_sdk::{
    Activation, Plugin, Result,
    commands::Invocation,
    process::{Command, Process, Signal},
    runtime,
    ui::{self, PickItem},
    workspace::{self, Trust},
};

#[derive(Default)]
struct Packages {
    busy: bool,
    process: Option<Rc<Process>>,
    stopped: Rc<Cell<bool>>,
}

impl Plugin for Packages {
    fn activate(_: Activation) -> Result<Self> {
        Ok(Self::default())
    }
    fn command(&mut self, id: &str, _: Invocation) -> Result<()> {
        if id == "stop" {
            if let Some(child) = &self.process
                && child.try_status().is_none()
                && !self.stopped.get()
            {
                child.kill(Signal::Kill)?;
                self.stopped.set(true);
            } else {
                ui::info("No package process is running.");
            }
            return Ok(());
        }
        if self.busy {
            ui::warning("Finish the active package command first.");
            return Ok(());
        }
        self.busy = true;
        let trust = workspace::trust();
        let id = id.to_owned();
        wisp_sdk::spawn(async move {
            let result = choose(&id, trust).await;
            wisp_sdk::with_plugin(|state: &mut Packages| *state = Self::default());
            if let Err(error) = &result {
                ui::error(error.to_string());
            }
            result
        });
        Ok(())
    }
    fn deactivate(&mut self) {
        if let Some(child) = self.process.take() {
            let _ = child.terminate();
        }
    }
}
wisp_sdk::export!(Packages);

async fn pick(title: &str, items: Vec<PickItem>) -> Option<usize> {
    if items.is_empty() {
        ui::info("No matching items in this package or workspace.");
        return None;
    }
    let selected = ui::quick_pick(&items, &ui::PickOptions::new().title(title)).await?;
    selected
        .first()
        .copied()
        .filter(|&index| index < items.len())
}

async fn choose(id: &str, trust: Trust) -> Result<()> {
    let root = runtime::project_root().ok_or("Open a project first.")?;
    let dirs = inventory(&root)?;
    let items = dirs
        .iter()
        .map(|dir| PickItem::new(display(&root, dir)))
        .collect();
    let Some(index) = pick("Choose a package", items).await else {
        return Ok(());
    };
    let dir = &dirs[index];
    let package = Package::resolve(&root, dir).await?;
    let label = display(&root, dir);
    let (args, change) = match id {
        "run" => {
            let items = package
                .scripts
                .iter()
                .map(|(name, body)| PickItem::new(name).description(body))
                .collect();
            let Some(i) = pick(
                &format!("Run a script in {label} with {}", package.manager),
                items,
            )
            .await
            else {
                return Ok(());
            };
            let (name, body) = package.scripts.iter().nth(i).unwrap();
            if body.trim().is_empty()
                || name.trim().is_empty()
                || name.starts_with('-')
                || name.chars().any(char::is_control)
            {
                return Err("Choose a script with an unambiguous name.".into());
            }
            (vec!["run".into(), name.clone()], None)
        }
        "add" => {
            let Some(spec) = ui::input(
                &ui::InputOptions::new()
                    .title("Add an exact dependency")
                    .placeholder("kleur@4.1.5"),
            )
            .await
            else {
                return Ok(());
            };
            (
                package.add(&spec)?,
                Some(format!("Add {spec} to dependencies")),
            )
        }
        "dependencies" | "remove" => {
            let items = package
                .dependencies
                .iter()
                .map(|(name, entries)| PickItem::new(name).description(entries.join(", ")))
                .collect();
            let title = if id == "remove" {
                "Choose a dependency to remove"
            } else {
                "Declared dependencies"
            };
            let Some(i) = pick(title, items).await else {
                return Ok(());
            };
            let (name, entries) = package.dependencies.iter().nth(i).unwrap();
            let detail = format!("{name} · {}", entries.join(", "));
            if id == "dependencies" {
                ui::info(format!("{label} · {detail}"));
                return Ok(());
            }
            (package.remove(name)?, Some(format!("Remove {detail}")))
        }
        _ => return Err("Unknown package command.".into()),
    };
    let command = format!("{} {}", package.manager, args.join(" "));
    let argv = package.scoped_args(dir, &args)?;
    if let Some(change) = change {
        let command = format!("{} {}", package.manager, argv.join(" "));
        let message = format!(
            "{change}\nRun {command} in {label}\nThis can change {label}/package.json and {}, install packages and run lifecycle scripts.",
            display(&root, &package.lock)
        );
        let dialog =
            ui::ConfirmOptions::new("Apply dependency change?", message, "Apply").destructive();
        if !ui::confirm(&dialog)?.await {
            return Ok(());
        }
        if matches!(package.manager.as_str(), "yarn" | "bun") {
            package.recheck(&root, dir, trust).await?;
            verify_manager_root(&package, dir).await?;
        }
    }
    package.recheck(&root, dir, trust).await?;
    let process = start(&package, dir, &argv)?;
    let stopped = wisp_sdk::with_plugin(|state: &mut Packages| state.stopped.clone())
        .expect("active command");
    ui::info(format!(
        "Running {command} in {label}. See the plugin log for output."
    ));
    let mut output = process.output();
    while let Some(chunk) = output.next().await {
        wisp_sdk::info!("{}", String::from_utf8_lossy(&chunk.bytes));
    }
    let status = process.wait().await;
    if stopped.get() {
        wisp_sdk::info!("Stopped {command}");
        ui::info(format!("Stopped {command}"));
    } else if status.success() {
        wisp_sdk::info!("Finished {command}");
        ui::info(format!("Finished {command}"));
    } else {
        return Err(format!("{command} exited with {status}. See the plugin log.").into());
    }
    Ok(())
}

fn start(package: &Package, dir: &std::path::Path, argv: &[String]) -> Result<Rc<Process>> {
    let process = Rc::new(
        Command::new(&package.manager)
            .args(argv.iter().cloned())
            .env("COREPACK_ENABLE_AUTO_PIN", "0")
            .cwd(dir)
            .spawn()?,
    );
    wisp_sdk::with_plugin(|state: &mut Packages| state.process = Some(process.clone()));
    Ok(process)
}

// These managers can adopt a workspace above the open folder. Check the
// manager's own answer after confirmation and before re-reading the preview.
async fn verify_manager_root(package: &Package, dir: &std::path::Path) -> Result<()> {
    use wisp_sdk::process::Pipe;
    let args: &[&str] = match package.manager.as_str() {
        "bun" => &["pm", "bin"],
        "yarn" => &["--silent", "workspaces", "info"],
        _ => return Ok(()),
    };
    let process = start(
        package,
        dir,
        &args.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    )?;
    let mut output = process.output();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    while let Some(chunk) = output.next().await {
        if stdout.len() + stderr.len() + chunk.bytes.len() > 1024 * 1024 {
            let _ = process.terminate();
            return Err("Workspace listing exceeds 1 MiB.".into());
        }
        if matches!(chunk.pipe, Pipe::Stdout) {
            stdout.extend(chunk.bytes)
        } else {
            stderr.extend(chunk.bytes)
        }
    }
    let status = process.wait().await;
    if wisp_sdk::with_plugin(|state: &mut Packages| state.stopped.get()) != Some(false) {
        return Err("Package command stopped.".into());
    }
    let workspace = &package.workspace;
    let matches = if package.manager == "bun" {
        status.success()
            && std::path::Path::new(String::from_utf8_lossy(&stdout).trim())
                == workspace.join("node_modules/.bin")
    } else if status.success() {
        let listing: serde_json::Value = serde_json::from_slice(&stdout)?;
        if dir == workspace {
            // A workspace root must declare its own members. A listing
            // from an enclosing project may otherwise look valid.
            package.declares_workspaces
        } else {
            listing.as_object().is_some_and(|members| {
                members.values().any(|v| {
                    v["location"]
                        .as_str()
                        .is_some_and(|rel| workspace.join(rel) == dir)
                })
            })
        }
    } else {
        dir == workspace
            && String::from_utf8_lossy(&stderr).contains("Cannot find the root of your workspace")
    };
    if !matches {
        return Err("Manager workspace differs from preview. Open the owning workspace or check manager support.".into());
    }
    Ok(())
}
