use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Component, Path, PathBuf},
};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub file: PathBuf,
    pub manager: Option<String>,
    pub runtime: Option<String>,
    pub tool: Option<String>,
    pub executable: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
pub struct Project {
    pub package: PathBuf,
    pub workspace: PathBuf,
    pub manager: Option<String>,
    pub runtime: String,
    pub lockfile: Option<PathBuf>,
    pub configs: Vec<PathBuf>,
    pub executable: Option<PathBuf>,
}

type Result<T> = std::result::Result<T, String>;

const LOCKS: &[(&str, &str)] = &[
    ("npm", "npm-shrinkwrap.json"),
    ("npm", "package-lock.json"),
    ("pnpm", "pnpm-lock.yaml"),
    ("yarn", "yarn.lock"),
    ("bun", "bun.lock"),
    ("bun", "bun.lockb"),
    ("deno", "deno.lock"),
];

const CONFIGS: &[&str] = &[
    "tsconfig.json",
    "jsconfig.json",
    "angular.json",
    "vite.config.ts",
    "vite.config.js",
    "jest.config.cjs",
    "jest.config.js",
    "jest.config.ts",
    "jest.config.mjs",
    "jest.config.json",
    "vitest.config.ts",
    "vitest.config.js",
    "vitest.config.mts",
    "vitest.config.mjs",
    "eslint.config.js",
    "eslint.config.mjs",
    "eslint.config.ts",
    ".eslintrc.json",
    ".prettierrc",
    ".prettierrc.json",
    "prettier.config.js",
    "prettier.config.mjs",
    "biome.json",
    "biome.jsonc",
    ".oxlintrc.json",
    ".oxfmtrc.json",
    ".nvmrc",
    ".node-version",
    ".npmrc",
    ".yarnrc.yml",
    "bunfig.toml",
    "deno.json",
    "deno.jsonc",
    "pnpm-workspace.yaml",
];

#[derive(Default, Deserialize)]
struct Manifest {
    #[serde(rename = "packageManager")]
    manager: Option<String>,
    workspaces: Option<Members>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Members {
    Patterns(Vec<String>),
    Yarn { packages: Vec<String> },
}

#[derive(Deserialize)]
struct Pnpm {
    packages: Option<Vec<String>>,
}

fn includes(patterns: &[String], relative: &Path) -> Result<bool> {
    let mut member = false;
    for pattern in patterns {
        let (pattern, include) = match pattern.strip_prefix('!') {
            Some(pattern) => (pattern, false),
            None => (pattern.as_str(), true),
        };
        let glob =
            globset::GlobBuilder::new(pattern.trim_start_matches("./").trim_end_matches('/'))
                .literal_separator(true)
                .build()
                .map_err(|e| e.to_string())?;
        if glob.compile_matcher().is_match(relative) {
            member = include;
        }
    }
    Ok(member)
}

fn relative(root: &Path, path: &Path) -> Result<PathBuf> {
    let path = path.strip_prefix(root).unwrap_or(path);
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err("Expected a file within the project.".into());
    }
    Ok(path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .collect())
}

// Inspect one entry at a time. Reject directory aliases for ownership
// rather than walking through a link into a different project.
fn metadata(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn regular(path: &Path) -> Result<bool> {
    let Some(m) = metadata(path)? else {
        return Ok(false);
    };
    if m.is_symlink() {
        return Err(format!(
            "Cannot establish ownership through {}",
            path.display()
        ));
    }
    Ok(m.is_file())
}

fn manifest(path: &Path) -> Result<Option<Manifest>> {
    if !regular(path)? {
        return Ok(None);
    }
    serde_json::from_slice(&read_config(path)?)
        .map(Some)
        .map_err(|e| format!("{}: {e}", path.display()))
}

fn read_config(path: &Path) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(1024 * 1024 + 1).read_to_end(&mut data))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if data.len() > 1024 * 1024 {
        return Err(format!("{} exceeds 1 MiB.", path.display()));
    }
    Ok(data)
}

// Keep the shim name for process approval. Validate its target separately.
// A package manager may point .bin/tool at ../tool/cli or a pnpm store.
fn tool_exists(base: &Path, candidate: &Path) -> Result<bool> {
    let mut path = candidate.to_owned();
    for _ in 0..32 {
        let mut current = base.to_owned();
        let mut rest = path
            .strip_prefix(base)
            .map_err(|_| "Tool outside workspace.")?
            .components();
        while let Some(part) = rest.next() {
            match part {
                Component::Normal(name) => current.push(name),
                Component::ParentDir if current != base => {
                    current.pop();
                    continue;
                }
                Component::CurDir => continue,
                _ => return Err("Tool symlink outside workspace.".into()),
            }
            let Some(meta) = metadata(&current)? else {
                return Ok(false);
            };
            if meta.is_symlink() {
                let target = fs::read_link(&current).map_err(|e| e.to_string())?;
                current.pop();
                let target = if target.is_absolute() {
                    current = base.to_owned();
                    target
                        .strip_prefix(base)
                        .map_err(|_| "Tool symlink outside workspace.")?
                } else {
                    &target
                };
                // Leave parent components for the next pass. A preceding
                // path component might itself be a symlink.
                current.push(target);
                path = current.join(rest.as_path());
                break;
            }
            if rest.as_path().as_os_str().is_empty() {
                return Ok(meta.is_file());
            }
        }
    }
    Err("Too many tool symlinks.".into())
}

fn executable(root: &Path, dirs: &[&Path], query: &Query) -> Result<Option<PathBuf>> {
    let Some(name) = &query.tool else {
        if query.executable.is_some() {
            return Err("An executable override requires a tool name.".into());
        }
        return Ok(None);
    };
    if name.is_empty()
        || matches!(name.as_str(), "." | "..")
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("Expected a bare tool name.".into());
    }
    let base = root.join(dirs.last().unwrap());
    if let Some(path) = &query.executable {
        let path = relative(root, path)?;
        if path.file_name() != Some(name.as_ref()) || !tool_exists(&base, &root.join(&path))? {
            return Err(format!("Missing or mismatched override for {name}."));
        }
        return Ok(Some(path));
    }
    for dir in dirs {
        let path = dir.join("node_modules/.bin").join(name);
        if tool_exists(&base, &root.join(&path))? {
            return Ok(Some(path));
        }
    }
    Err(format!("No local {name} in this workspace."))
}

fn manager_name(value: &str) -> Result<&str> {
    if LOCKS.iter().any(|(name, _)| *name == value) {
        Ok(value)
    } else {
        Err(format!("Unsupported package manager {value}."))
    }
}

fn deno_project(dir: &Path) -> Result<bool> {
    Ok(regular(&dir.join("deno.json"))? || regular(&dir.join("deno.jsonc"))?)
}

fn package_for<'a>(root: &Path, file: &'a Path) -> Result<&'a Path> {
    for dir in file.ancestors().skip(1) {
        let folder = root.join(dir);
        if regular(&folder.join("package.json"))? || deno_project(&folder)? {
            return Ok(dir);
        }
    }
    Err("No package or Deno project for this file.".into())
}

#[derive(Default)]
struct Workspace {
    managers: std::collections::BTreeSet<String>,
    locks: Vec<(&'static str, PathBuf)>,
    root: PathBuf,
}

fn workspace_for(root: &Path, package: &Path, override_name: Option<&str>) -> Result<Workspace> {
    let mut result = Workspace {
        root: package.into(),
        ..Default::default()
    };
    for dir in package.ancestors() {
        let folder = root.join(dir);
        let manifest = manifest(&folder.join("package.json"))?;
        let deno = deno_project(&folder)?;
        let pnpm = regular(&folder.join("pnpm-workspace.yaml"))?;
        let members = manifest.as_ref().and_then(|m| m.workspaces.as_ref());
        let mut locks = Vec::new();
        for &(manager, name) in LOCKS {
            if regular(&folder.join(name))? {
                locks.push((manager, dir.join(name)));
            }
        }
        if dir != package {
            let rel = package.strip_prefix(dir).unwrap();
            let belongs = if pnpm && matches!(override_name, None | Some("pnpm")) {
                let yaml = read_config(&folder.join("pnpm-workspace.yaml"))?;
                let config: Pnpm = serde_yaml_ng::from_slice(&yaml).map_err(|e| e.to_string())?;
                match config.packages {
                    Some(patterns) => includes(&patterns, rel)?,
                    None => true,
                }
            } else if let Some(Members::Patterns(patterns) | Members::Yarn { packages: patterns }) =
                members
            {
                includes(patterns, rel)?
            } else if deno || pnpm || manifest.is_some() || !locks.is_empty() {
                break;
            } else {
                continue;
            };
            if !belongs {
                break;
            }
        }
        result.root = dir.into();
        if override_name.is_none()
            && let Some(manager) = manifest.as_ref().and_then(|m| m.manager.as_deref())
        {
            result
                .managers
                .insert(manager_name(manager.split('@').next().unwrap())?.to_owned());
        }
        if deno {
            result.managers.insert("deno".to_owned());
        }
        if pnpm {
            result.managers.insert("pnpm".to_owned());
        }
        for &(manager, _) in &locks {
            result.managers.insert(manager.to_owned());
        }
        result.locks = locks;
        if deno || pnpm || !result.locks.is_empty() || members.is_some() {
            break;
        }
    }
    Ok(result)
}

pub fn resolve(root: &Path, query: Query) -> Result<Project> {
    let file = relative(root, &query.file)?;
    let mut path = root.to_owned();
    for part in file.components() {
        path.push(part);
        if metadata(&path)?.is_some_and(|m| m.is_symlink()) {
            return Err("Symlinked project paths have ambiguous ownership.".into());
        }
    }
    let package = package_for(root, &file)?;
    let Workspace {
        mut managers,
        locks,
        root: workspace,
    } = workspace_for(root, package, query.manager.as_deref())?;
    let mut configs = Vec::new();
    for dir in file
        .ancestors()
        .skip(1)
        .take_while(|d| d.starts_with(&workspace))
    {
        for &name in CONFIGS {
            if regular(&root.join(dir).join(name))? {
                configs.push(dir.join(name));
            }
        }
    }
    let package_dirs: Vec<_> = package
        .ancestors()
        .take_while(|d| d.starts_with(&workspace))
        .collect();
    let manager = match &query.manager {
        Some(name) => Some(manager_name(name)?.to_owned()),
        None if managers.len() > 1 => {
            return Err(format!("Conflicting package managers: {managers:?}."));
        }
        None => managers.pop_first(),
    };
    let runtime = match query.runtime.as_deref() {
        Some(r @ ("bun" | "deno" | "node")) => r,
        Some(_) => return Err("Unsupported runtime.".into()),
        None => match manager.as_deref() {
            Some("deno") => "deno",
            Some("bun") => "bun",
            _ => "node",
        },
    };
    let display = |p: &Path| {
        if p.as_os_str().is_empty() {
            PathBuf::from(".")
        } else {
            p.to_owned()
        }
    };
    Ok(Project {
        package: display(package),
        workspace: display(&workspace),
        runtime: runtime.to_owned(),
        lockfile: locks
            .into_iter()
            .find(|(m, _)| Some(*m) == manager.as_deref())
            .map(|(_, path)| path),
        manager,
        configs,
        executable: executable(root, &package_dirs, &query)?,
    })
}
