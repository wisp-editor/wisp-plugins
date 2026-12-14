//! Project ownership is a read-only service. Callers retain their own
//! process grants and must re-resolve before each operation.
mod project;

use project::{Query, resolve};
use wisp_sdk::{Activation, Plugin, Result, commands::Invocation, interop, runtime, ui, workspace};

struct Projects;

impl Plugin for Projects {
    fn activate(_: Activation) -> Result<Self> {
        Ok(Self)
    }

    fn service_query(&self, query: interop::Query) -> Result<String> {
        if query.caller.is_empty()
            || query.service != "project"
            || (query.major, query.minor) != (1, 0)
        {
            return Err("Unsupported project query.".into());
        }
        let request: Query = serde_json::from_str(&query.json).map_err(|e| e.to_string())?;
        let root = runtime::project_root().ok_or("Open a project first.")?;
        let info = resolve(&root, request)?;
        Ok(serde_json::to_string(&info).map_err(|e| e.to_string())?)
    }

    fn command(&mut self, _: &str, _: Invocation) -> Result<()> {
        let root = runtime::project_root().ok_or("Open a project first.")?;
        let editor = workspace::active_editor()?.ok_or("Open a file first.")?;
        match resolve(
            &root,
            Query {
                file: editor.path.into(),
                ..Default::default()
            },
        ) {
            Ok(info) => {
                ui::info(format!(
                    "Package {} · workspace {} · {} · {}",
                    info.package.display(),
                    info.workspace.display(),
                    info.runtime,
                    info.manager
                        .as_deref()
                        .unwrap_or("no package manager detected")
                ));
            }
            Err(error) => {
                ui::warning(error);
            }
        }
        Ok(())
    }
}

wisp_sdk::export!(Projects);

#[cfg(test)]
mod tests;
