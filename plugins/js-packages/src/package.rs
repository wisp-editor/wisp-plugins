//! Resolve only the selected package. Compare the material shown at
//! confirmation with current ownership and disk contents before launch.
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
};
use wisp_sdk::{Result, interop, workspace};

const SECTIONS: [&str; 4] = [
    "dependencies",
    "devDependencies",
    "peerDependencies",
    "optionalDependencies",
];

#[derive(Debug, PartialEq, Deserialize)]
struct Owner {
    package: PathBuf,
    workspace: PathBuf,
    manager: Option<String>,
    lockfile: Option<PathBuf>,
}

#[derive(Debug, PartialEq)]
pub struct Package {
    pub manager: String,
    pub scripts: BTreeMap<String, String>,
    pub dependencies: BTreeMap<String, Vec<String>>,
    pub lock: PathBuf,
    pub workspace: PathBuf,
    pub declares_workspaces: bool,
    owner: Owner,
    // Include workspace metadata as a parent package can affect execution.
    snapshot: BTreeMap<PathBuf, Option<Vec<u8>>>,
}

fn relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

fn read(path: &Path, limit: u64) -> Result<Option<Vec<u8>>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(m) if !m.is_file() => {
            return Err(format!("Expected a regular file at {}", path.display()).into());
        }
        Ok(_) => (),
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(format!("{} exceeds {limit} bytes", path.display()).into());
    }
    Ok(Some(bytes))
}

pub fn inventory(root: &Path) -> Result<Vec<PathBuf>> {
    let found = workspace::find_files(["**/package.json"], 16385)?;
    if found.len() > 16384 {
        return Err("Over 16,384 manifests. Ignore generated directories in .gitignore.".into());
    }
    let mut dirs = Vec::new();
    for path in found {
        let rel = path
            .strip_prefix(root)
            .map_err(|_| "Expected a project file.")?;
        if !relative(rel)
            || rel.components().any(|part| {
                matches!(
                    part.as_os_str().to_str(),
                    Some(
                        "node_modules"
                            | "dist"
                            | "build"
                            | ".next"
                            | ".nuxt"
                            | ".output"
                            | "coverage"
                            | ".svelte-kit"
                    )
                )
            })
        {
            continue;
        }
        dirs.push(path.parent().unwrap().to_owned());
    }
    if dirs.len() > 1024 {
        return Err("Too many packages. Open a smaller workspace.".into());
    }
    dirs.sort();
    Ok(dirs)
}

pub fn display(root: &Path, dir: &Path) -> String {
    let rel = dir.strip_prefix(root).expect("package under project");
    if rel.as_os_str().is_empty() {
        ".".to_owned()
    } else {
        rel.display().to_string()
    }
}

impl Package {
    pub async fn resolve(root: &Path, dir: &Path) -> Result<Self> {
        let file = dir.join("package.json");
        let query = serde_json::json!({"file": file}).to_string();
        let owner: Owner = serde_json::from_str(&interop::request("project", &query).await?)?;
        Self::load(root, dir, owner)
    }

    pub async fn recheck(&self, root: &Path, dir: &Path, trust: workspace::Trust) -> Result<()> {
        if Self::resolve(root, dir).await? != *self || !trust.is_current() || !trust.is_trusted() {
            return Err("Project changed. Choose the package again.".into());
        }
        Ok(())
    }

    fn load(root: &Path, dir: &Path, owner: Owner) -> Result<Self> {
        let base = |path: &Path| {
            if path == Path::new(".") {
                root.to_owned()
            } else {
                root.join(path)
            }
        };
        let workspace = base(&owner.workspace);
        if !relative(&owner.package)
            || !relative(&owner.workspace)
            || base(&owner.package) != dir
            || !dir.starts_with(&workspace)
        {
            return Err("Unexpected package ownership.".into());
        }
        let manager = owner.manager.as_deref().unwrap_or("npm");
        let lock_name = match manager {
            "npm" => "package-lock.json",
            "pnpm" => "pnpm-lock.yaml",
            "yarn" => "yarn.lock",
            "bun" => "bun.lock",
            _ => return Err("Choose an npm, pnpm, Yarn or Bun package.".into()),
        };
        let lock = match &owner.lockfile {
            Some(path) if relative(path) && root.join(path).parent() == Some(&workspace) => {
                root.join(path)
            }
            Some(_) => return Err("Unexpected workspace lockfile.".into()),
            None => workspace.join(lock_name),
        };
        let mut snapshot = BTreeMap::new();
        let file = dir.join("package.json");
        for base in [dir, workspace.as_path()] {
            for name in [
                "package.json",
                "pnpm-workspace.yaml",
                ".npmrc",
                ".yarnrc",
                ".yarnrc.yml",
                "bunfig.toml",
            ] {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    snapshot.entry(base.join(name))
                {
                    let bytes = read(entry.key(), 1024 * 1024)?;
                    entry.insert(bytes);
                }
            }
        }
        snapshot.insert(lock.clone(), read(&lock, 16 * 1024 * 1024)?);
        let data: serde_json::Value =
            serde_json::from_slice(snapshot[&file].as_deref().ok_or("Missing package.json.")?)?;
        let scripts = data
            .get("scripts")
            .cloned()
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let mut dependencies = BTreeMap::<String, Vec<String>>::new();
        for section in SECTIONS {
            if let Some(entries) = data[section].as_object() {
                for (name, range) in entries {
                    dependencies
                        .entry(name.clone())
                        .or_default()
                        .push(format!("{section} {range}"));
                }
            }
        }
        Ok(Self {
            manager: manager.into(),
            scripts,
            dependencies,
            lock,
            workspace,
            declares_workspaces: data.get("workspaces").is_some(),
            owner,
            snapshot,
        })
    }

    // A manager can rediscover a different parent above the open folder.
    // Pin the workspace selected by the project service whenever possible.
    pub fn scoped_args(&self, dir: &Path, args: &[String]) -> Result<Vec<String>> {
        let mut flags = Vec::new();
        match self.manager.as_str() {
            "npm" => {
                flags.push(format!("--prefix={}", self.workspace.display()));
                if dir != self.workspace {
                    flags.push(format!("--workspace={}", dir.display()));
                    flags.push("--include-workspace-root=false".into());
                } else {
                    flags.push("--workspaces=false".into());
                }
            }
            "pnpm" => {
                if self.snapshot[&self.workspace.join("pnpm-workspace.yaml")].is_none() {
                    flags.push("--ignore-workspace".into());
                }
                if args[0] != "run" {
                    for (path, bytes) in &self.snapshot {
                        if matches!(
                            path.file_name().and_then(|v| v.to_str()),
                            Some(".npmrc" | "pnpm-workspace.yaml")
                        ) && let Some(bytes) = bytes
                            && custom_lockfile(bytes)
                        {
                            return Err(
                                "Review custom pnpm lockfile settings in the terminal.".into()
                            );
                        }
                    }
                    flags.push(format!("--lockfile-dir={}", self.workspace.display()));
                    flags.push("--shared-workspace-lockfile".into());
                }
            }
            _ => {}
        }
        flags.extend_from_slice(args);
        Ok(flags)
    }

    pub fn add(&self, spec: &str) -> Result<Vec<String>> {
        let (name, version) = spec
            .rsplit_once('@')
            .ok_or("Enter a name and version, such as kleur@4.1.5.")?;
        if !valid_name(name) || !exact(version) {
            return Err("Use a registry package and an exact x.y.z version.".into());
        }
        if self.dependencies.contains_key(name) {
            return Err("This dependency already exists.".into());
        }
        let verb = if self.manager == "npm" {
            "install"
        } else {
            "add"
        };
        Ok(vec![verb.into(), "-E".into(), spec.into()])
    }

    pub fn remove(&self, name: &str) -> Result<Vec<String>> {
        if !self.dependencies.contains_key(name) || !valid_name(name) {
            return Err("Choose a registry dependency.".into());
        }
        let verb = if self.manager == "npm" {
            "uninstall"
        } else {
            "remove"
        };
        Ok(vec![verb.into(), name.into()])
    }
}

fn custom_lockfile(bytes: &[u8]) -> bool {
    String::from_utf8_lossy(bytes).lines().any(|line| {
        let key = line
            .split(['=', ':'])
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches(['\'', '"'])
            .replace(['-', '_'], "")
            .to_ascii_lowercase();
        matches!(
            key.as_str(),
            "lockfiledir"
                | "lockfiledirectory"
                | "sharedworkspacelockfile"
                | "gitbranchlockfile"
                | "mergegitbranchlockfiles"
                | "mergegitbranchlockfilesbranchpattern"
        )
    })
}

fn valid_name(name: &str) -> bool {
    let part = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['-', '.', '_'])
            && s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
    };
    name.len() <= 214
        && match name.strip_prefix('@') {
            Some(s) => s
                .split_once('/')
                .is_some_and(|(scope, id)| part(scope) && part(id)),
            None => part(name),
        }
}

fn exact(version: &str) -> bool {
    let mut parts = version.split('.');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|p| p.parse::<u32>().is_ok_and(|n| n.to_string() == p))
    }) && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn include_workspace_files_in_the_selected_packages_preview() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let package = root.join("apps/api");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("package.json"),
            r#"{"devDependencies":{"@types/node":"24"}} "#,
        )
        .unwrap();
        let lock = root.join("pnpm-lock.yaml");
        let load = || {
            Package::load(
                root,
                &package,
                Owner {
                    package: "apps/api".into(),
                    workspace: ".".into(),
                    manager: Some("pnpm".into()),
                    lockfile: Some("pnpm-lock.yaml".into()),
                },
            )
            .unwrap()
        };
        let original = load();
        assert_eq!(original.lock, lock);
        assert_eq!(
            original.add("@scope/library@1.2.3").unwrap(),
            ["add", "-E", "@scope/library@1.2.3"]
        );
        assert!(original.add("@types/node@22.1.0").is_err());
        assert_eq!(
            original.remove("@types/node").unwrap(),
            ["remove", "@types/node"]
        );
        fs::write(lock, "lockfileVersion: '9.0'").unwrap();
        let changed = load();
        assert_ne!(original, changed);
        fs::write(root.join("pnpm-workspace.yaml"), "packages: ['apps/*']").unwrap();
        assert_ne!(changed, load());
        let member = load();
        assert!(
            member
                .scoped_args(&package, &member.remove("@types/node").unwrap())
                .unwrap()
                .contains(&format!("--lockfile-dir={}", root.display()))
        );
        fs::write(root.join(".npmrc"), "shared-workspace-lockfile=false").unwrap();
        let custom = load();
        assert_ne!(member, custom);
        assert!(
            custom
                .scoped_args(&package, &custom.remove("@types/node").unwrap())
                .is_err()
        );
        assert!(custom_lockfile(b"lockfileDir: ../outside"));
        assert!(custom_lockfile(
            b"mergeGitBranchLockfilesBranchPattern: ['main']"
        ));
        assert!(custom_lockfile(b"merge-git-branch-lockfiles=true"));
        assert!(custom_lockfile(b"lockfile-dir=../outside"));
    }

    #[test]
    #[ignore = "requires npm on PATH"]
    fn npm_configuration_cannot_expand_a_selection() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let local = root.join("local");
        fs::create_dir(&local).unwrap();
        fs::write(
            local.join("package.json"),
            r#"{"name":"is-number","version":"7.0.0"}"#,
        )
        .unwrap();
        let member = root.join("app");
        fs::create_dir(&member).unwrap();
        fs::write(
            root.join(".npmrc"),
            "workspaces=true\ninclude-workspace-root=true\n",
        )
        .unwrap();
        for (name, dir) in [("root", &root), ("app", &member)] {
            let data = serde_json::json!({
                "name":name,"version":"1.0.0","private":true,
                "workspaces": if name=="root" { vec!["app"] } else {vec![]},
                "scripts":{"probe":"node -e \"require('fs').writeFileSync('selected','yes')\""},
                "dependencies":{"is-number":format!("file:{}",local.display())}
            });
            fs::write(dir.join("package.json"), data.to_string()).unwrap();
        }
        let load = |dir: &Path| {
            Package::load(
                &root,
                dir,
                Owner {
                    package: display(&root, dir).into(),
                    workspace: ".".into(),
                    manager: Some("npm".into()),
                    lockfile: None,
                },
            )
            .unwrap()
        };
        let run = |dir: &Path, args: Vec<String>| {
            let result = std::process::Command::new("npm")
                .current_dir(dir)
                .env("npm_config_offline", "true")
                .args(load(dir).scoped_args(dir, &args).unwrap())
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
        };
        for (dir, other) in [(&root, &member), (&member, &root)] {
            run(dir, vec!["run".into(), "probe".into()]);
            assert!(dir.join("selected").exists());
            assert!(!other.join("selected").exists());
            fs::remove_file(dir.join("selected")).unwrap();
        }
        let original = fs::read(member.join("package.json")).unwrap();
        run(&root, load(&root).remove("is-number").unwrap());
        assert_eq!(original, fs::read(member.join("package.json")).unwrap());
        assert!(
            !fs::read_to_string(root.join("package.json"))
                .unwrap()
                .contains("is-number")
        );
    }

    #[test]
    fn registry_arguments_exclude_options_paths_and_urls() {
        for name in ["is-number", "@angular/core", "@a/b.c"] {
            assert!(valid_name(name));
        }
        for name in [
            "",
            "--help",
            "../a",
            "@a/-b",
            "@a/b/c",
            "git+ssh:foo",
            "x y",
            "x@a",
            "a\n",
        ] {
            assert!(!valid_name(name));
        }
        assert!(exact("0.1.2"));
        for bad in [
            "1.0",
            "2.3.4.5",
            "^0.1.2",
            "1.0.0 --flag",
            "1.2.+3",
            "01.0.0",
        ] {
            assert!(!exact(bad));
        }
    }
}
