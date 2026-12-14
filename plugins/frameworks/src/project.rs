use super::Definition;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    io::Read,
    path::{Component, Path, PathBuf},
};
use wisp_sdk::{Result, interop, runtime, workspace::Trust};

type Entries = BTreeMap<String, String>;

#[derive(Deserialize)]
struct Owner {
    package: PathBuf,
    manager: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Manifest {
    dependencies: Entries,
    dev_dependencies: Entries,
    peer_dependencies: Entries,
    scripts: Entries,
}

#[derive(Debug, PartialEq)]
pub(crate) struct Package {
    pub dir: PathBuf,
    pub manager: String,
    scripts: Entries,
    manifest: Vec<u8>,
}

fn read(path: &Path) -> Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        return Err("Expected a regular file.".into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > 1024 * 1024 {
        return Err("File exceeds 1 MiB.".into());
    }
    Ok(bytes)
}

impl Package {
    pub async fn resolve<D: Definition>(file: &Path) -> Result<Self> {
        let root = runtime::project_root().ok_or("Open a project first.")?;
        let request = json!({"file":file}).to_string();
        let info = interop::request("project", &request).await?;
        let Owner { package, manager } = serde_json::from_str(&info)?;
        let file = file.strip_prefix(&root).unwrap_or(file);
        if ![file, package.as_path()].iter().all(|path| {
            !path.as_os_str().is_empty()
                && path
                    .components()
                    .all(|c| matches!(c, Component::CurDir | Component::Normal(_)))
        }) || (package != Path::new(".") && !file.starts_with(&package))
        {
            return Err("Invalid package for this file.".into());
        }
        let dir = if package == Path::new(".") {
            root
        } else {
            root.join(package)
        };
        Self::load::<D>(dir, manager.unwrap_or_else(|| "npm".into()))
    }

    pub fn load<D: Definition>(dir: PathBuf, manager: String) -> Result<Self> {
        if !matches!(manager.as_str(), "npm" | "pnpm" | "bun" | "yarn") {
            return Err("Unsupported package manager.".into());
        }
        let manifest = read(&dir.join("package.json"))?;
        let data: Manifest = serde_json::from_slice(&manifest)?;
        let has = |dep: &&str| {
            data.dependencies.contains_key(*dep)
                || data.dev_dependencies.contains_key(*dep)
                || data.peer_dependencies.contains_key(*dep)
        };
        if !D::DEPENDENCIES.iter().any(has) || D::EXCLUDE.iter().any(has) {
            return Err(format!("The selected package does not use {}.", D::NAME).into());
        }
        Ok(Self {
            dir,
            manager,
            scripts: data.scripts,
            manifest,
        })
    }

    pub async fn recheck<D: Definition>(&self, file: &Path, trust: Trust) -> Result<()> {
        if Self::resolve::<D>(file).await? != *self || !trust.is_current() {
            return Err("Project changed. Choose the command again.".into());
        }
        Ok(())
    }

    pub fn script(&self, action: &str) -> Result<&'static str> {
        let names: &[&'static str] = match action {
            "dev" => &["dev", "start", "serve"],
            "build" => &["build"],
            "test" => &["test"],
            _ => return Err("Unknown script.".into()),
        };
        names
            .iter()
            .copied()
            .find(|name| {
                self.scripts
                    .get(*name)
                    .is_some_and(|s| !s.trim().is_empty())
            })
            .ok_or_else(|| format!("No {action} script in {}.", self.dir.display()).into())
    }
}
