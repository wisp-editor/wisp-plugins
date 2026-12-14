//! Files, through WASI, with errors that name the capability a path needs.
//!
//! A plugin reaches two folders, each at its real absolute path: the
//! project, with the `workspace` capability (`workspace = ["read"]`, or
//! `["write"]` to change files), and its scratch folder
//! ([`storage::scratch_dir`](crate::storage::scratch_dir)), always.
//! `std::fs` works on both, but fails without the capability with an
//! error that can't say why. These helpers check first: a path in the
//! project without the capability fails with
//! [`ErrorKind::MissingCapability`](crate::ErrorKind), naming
//! `workspace:read` or `workspace:write` and what to add to
//! `wisp-plugin.toml`. A relative path is relative to the project root.
//!
//! ```no_run
//! use wisp_sdk::fs;
//!
//! # fn config() -> wisp_sdk::Result<()> {
//! if fs::exists("jest.config.js")? {
//!     let config = fs::read_to_string("jest.config.js")?;
//! }
//! let report = wisp_sdk::storage::scratch_dir().join("report.json");
//! fs::write(&report, b"{}")?;
//! # Ok(())
//! # }
//! ```
//!
//! A symlink that leads out of the project fails, as does any path
//! outside both folders.

use std::{
    cell::OnceCell,
    path::{Component, Path, PathBuf},
};

use crate::{Error, ErrorKind, Result};

/// How far the project folder is open to the plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Only WASI's preopens say, so a native build never makes one.
#[cfg_attr(not(target_family = "wasm"), allow(dead_code))]
enum Open {
    Read,
    Write,
}

/// What an operation does to a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Read,
    Write,
}

/// The folders the plugin reaches.
#[derive(Clone, Debug)]
struct Places {
    root: Option<PathBuf>,
    /// How the project folder is preopened, or `None` without the
    /// `workspace` capability.
    open: Option<Open>,
    scratch: PathBuf,
}

const PLACE: &str = "under `[capabilities]` in wisp-plugin.toml";

impl Places {
    /// The current instance's folders, read once.
    fn current() -> Places {
        thread_local! {
            static PLACES: OnceCell<Places> = const { OnceCell::new() };
        }
        PLACES.with(|places| {
            places
                .get_or_init(|| {
                    let root = crate::runtime::project_root();
                    let open = root.as_deref().and_then(preopened);
                    Places {
                        root,
                        open,
                        scratch: crate::storage::scratch_dir(),
                    }
                })
                .clone()
        })
    }

    /// `path` made absolute, after checking the plugin may `access` it.
    fn check(&self, path: &Path, access: Access) -> Result<PathBuf> {
        let absolute = if path.is_absolute() {
            normalize(path)
        } else {
            match &self.root {
                Some(root) => normalize(&root.join(path)),
                None => {
                    return Err(Error::new(
                        ErrorKind::InvalidArgument,
                        format!(
                            "`{}` is relative, and this window has no project folder to \
                             resolve it against",
                            path.display()
                        ),
                    ));
                }
            }
        };
        // A window without a scratch folder answers "", which every path
        // starts with.
        if !self.scratch.as_os_str().is_empty() && absolute.starts_with(&self.scratch) {
            return Ok(absolute);
        }
        match &self.root {
            Some(root) if absolute.starts_with(root) => match (self.open, access) {
                (None, _) => Err(Error::missing_capability(
                    "workspace:read",
                    format!("add `workspace = [\"read\"]` {PLACE}"),
                )),
                (Some(Open::Read), Access::Write) => Err(Error::missing_capability(
                    "workspace:write",
                    format!("add \"write\" to `workspace` {PLACE}"),
                )),
                _ => Ok(absolute),
            },
            _ => Err(Error::new(
                ErrorKind::InvalidArgument,
                format!(
                    "`{}` is outside {}the scratch folder ({}), the only places a plugin can reach",
                    absolute.display(),
                    match &self.root {
                        Some(root) => format!("the project ({}) and ", root.display()),
                        None => String::new(),
                    },
                    self.scratch.display()
                ),
            )),
        }
    }
}

/// How WASI preopened `root`: read-only, read-write, or not at all.
#[cfg(target_family = "wasm")]
fn preopened(root: &Path) -> Option<Open> {
    use wasip2::filesystem::{preopens::get_directories, types::DescriptorFlags};

    let (folder, _) = get_directories()
        .into_iter()
        .find(|(_, path)| Path::new(path) == root)?;
    match folder.get_flags() {
        Ok(flags) if flags.contains(DescriptorFlags::MUTATE_DIRECTORY) => Some(Open::Write),
        _ => Some(Open::Read),
    }
}

#[cfg(not(target_family = "wasm"))]
fn preopened(_root: &Path) -> Option<Open> {
    None
}

/// `path` without `.` and with each `..` applied, as text: the host's
/// sandbox refuses an escape either way, and this keeps the check honest.
fn normalize(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    normal
}

/// `path` made absolute and checked for `access`, with errors naming
/// `call` and the path.
fn checked(path: &Path, access: Access, call: &str) -> Result<PathBuf> {
    Places::current()
        .check(path, access)
        .map_err(|e| e.context(format!("{call} {}", path.display())))
}

fn io(call: &str, path: &Path, error: std::io::Error) -> Error {
    Error::from(error).context(format!("{call} {}", path.display()))
}

/// `path` as an absolute path: a relative one joined to the project root.
/// Checks nothing else.
pub fn resolve(path: impl AsRef<Path>) -> Result<PathBuf> {
    let path = path.as_ref();
    let places = Places::current();
    match (&places.root, path.is_absolute()) {
        (_, true) => Ok(normalize(path)),
        (Some(root), false) => Ok(normalize(&root.join(path))),
        (None, false) => places.check(path, Access::Read),
    }
}

/// The whole file at `path`.
pub fn read(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let path = checked(path.as_ref(), Access::Read, "fs.read")?;
    std::fs::read(&path).map_err(|e| io("fs.read", &path, e))
}

/// The whole file at `path`, as UTF-8 text.
pub fn read_to_string(path: impl AsRef<Path>) -> Result<String> {
    let path = checked(path.as_ref(), Access::Read, "fs.read_to_string")?;
    std::fs::read_to_string(&path).map_err(|e| io("fs.read_to_string", &path, e))
}

/// Writes `contents` to `path`, replacing the file or creating it. In the
/// project this needs `workspace = ["write"]`.
pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> Result<()> {
    let path = checked(path.as_ref(), Access::Write, "fs.write")?;
    std::fs::write(&path, contents).map_err(|e| io("fs.write", &path, e))
}

/// Creates the folder at `path` and any missing parents.
pub fn create_dir_all(path: impl AsRef<Path>) -> Result<()> {
    let path = checked(path.as_ref(), Access::Write, "fs.create_dir_all")?;
    std::fs::create_dir_all(&path).map_err(|e| io("fs.create_dir_all", &path, e))
}

/// Removes the file at `path`.
pub fn remove_file(path: impl AsRef<Path>) -> Result<()> {
    let path = checked(path.as_ref(), Access::Write, "fs.remove_file")?;
    std::fs::remove_file(&path).map_err(|e| io("fs.remove_file", &path, e))
}

/// Whether something exists at `path`.
pub fn exists(path: impl AsRef<Path>) -> Result<bool> {
    let path = checked(path.as_ref(), Access::Read, "fs.exists")?;
    std::fs::exists(&path).map_err(|e| io("fs.exists", &path, e))
}

/// The absolute paths of the entries of the folder at `path`, sorted.
pub fn read_dir(path: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    let path = checked(path.as_ref(), Access::Read, "fs.read_dir")?;
    let entries = std::fs::read_dir(&path).map_err(|e| io("fs.read_dir", &path, e))?;
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| io("fs.read_dir", &path, e))?;
    paths.sort();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(open: Option<Open>) -> Places {
        Places {
            root: Some("/p".into()),
            open,
            scratch: "/data/scratch/jest".into(),
        }
    }

    #[test]
    fn project_paths_need_the_workspace_capability() {
        let error = places(None)
            .check(Path::new("jest.config.js"), Access::Read)
            .unwrap_err();
        assert_eq!(error.capability(), Some("workspace:read"));
        assert_eq!(
            error.to_string(),
            "missing capability `workspace:read`: add `workspace = [\"read\"]` under \
             `[capabilities]` in wisp-plugin.toml"
        );
        assert_eq!(
            places(Some(Open::Read)).check(Path::new("src/../a.ts"), Access::Read),
            Ok(PathBuf::from("/p/a.ts"))
        );
        let error = places(Some(Open::Read))
            .check(Path::new("/p/out.json"), Access::Write)
            .unwrap_err();
        assert_eq!(error.capability(), Some("workspace:write"));
        assert_eq!(
            error.hint(),
            Some("add \"write\" to `workspace` under `[capabilities]` in wisp-plugin.toml")
        );
        assert!(
            places(Some(Open::Write))
                .check(Path::new("/p/out.json"), Access::Write)
                .is_ok()
        );
    }

    #[test]
    fn no_scratch_folder_opens_nothing() {
        let places = Places {
            scratch: PathBuf::new(),
            ..places(None)
        };
        let error = places
            .check(Path::new("package.json"), Access::Read)
            .unwrap_err();
        assert_eq!(error.capability(), Some("workspace:read"));
    }

    #[test]
    fn the_scratch_folder_needs_nothing() {
        assert_eq!(
            places(None).check(Path::new("/data/scratch/jest/r.json"), Access::Write),
            Ok(PathBuf::from("/data/scratch/jest/r.json"))
        );
    }

    #[test]
    fn other_places_are_refused_by_name() {
        let error = places(Some(Open::Write))
            .check(Path::new("/p/../etc/passwd"), Access::Read)
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        assert_eq!(
            error.to_string(),
            "invalid argument: `/etc/passwd` is outside the project (/p) and the scratch \
             folder (/data/scratch/jest), the only places a plugin can reach"
        );
        let no_project = Places {
            root: None,
            ..places(None)
        };
        assert_eq!(
            no_project
                .check(Path::new("a.ts"), Access::Read)
                .unwrap_err()
                .to_string(),
            "invalid argument: `a.ts` is relative, and this window has no project folder to \
             resolve it against"
        );
    }
}
