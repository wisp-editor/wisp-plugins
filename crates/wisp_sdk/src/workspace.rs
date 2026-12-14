//! The project the window has open (`wisp:workspace`): finding and watching
//! files, the active editor, and syntax queries. File contents go through
//! `std::fs` or [`wisp_sdk::fs`](crate::fs), not this module.
//!
//! Needs `workspace = ["read"]` under `[capabilities]` in
//! `wisp-plugin.toml` (or `"write"`, which implies read). Without it every file and editor
//! call fails with [`ErrorKind::MissingCapability`](crate::ErrorKind).
//! Saves, unsaved edits and editor changes arrive at
//! [`Plugin::document_saved`](crate::Plugin::document_saved),
//! [`Plugin::document_changed`](crate::Plugin::document_changed) and
//! [`Plugin::active_editor_changed`](crate::Plugin::active_editor_changed)
//! without a watch. [`query`] reads an editor's unsaved text when it has
//! some, so a plugin that parses files reparses on either of the first two.
//!
//! ```no_run
//! use wisp_sdk::workspace;
//!
//! # fn discover() -> wisp_sdk::Result<()> {
//! let tests = workspace::find_files(["**/*.test.{js,ts}"], 5_000)?;
//! let mut watch = workspace::watch(["**/*.test.{js,ts}"])?;
//! wisp_sdk::spawn(async move {
//!     loop {
//!         for change in watch.changed().await {
//!             wisp_sdk::info!("{:?} {}", change.kind, change.path);
//!         }
//!     }
//! });
//! # Ok(())
//! # }
//! ```

use std::{collections::VecDeque, path::PathBuf};

use crate::{
    Error, Result,
    bindings::{
        exports::wisp::workspace::events,
        wisp::workspace::{host, types},
    },
    executor::{self, Guard, Route, Shared},
    host::{INSIDE_WISP, inside_wisp},
};

pub use crate::bindings::exports::wisp::workspace::annotations::{Hint, Snapshot};
pub use crate::bindings::exports::wisp::workspace::editor_actions::{
    Button, Decoration, EditorAction, Tone,
};

/// Ask Wisp to refresh a document's hints, or every subscribed document.
pub fn invalidate_hints(document: Option<u64>) {
    inside_wisp("workspace.invalidate-hints");
    host::invalidate_hints(document);
}

pub use events::{ChangeKind, FileChange};
pub use host::{Capture, QueryMatch};
pub use types::{Editor, WatchId};

/// A snapshot of the window's trust. Capture before prompting or
/// scheduling project work and retain it until the operation ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trust {
    pub(crate) trusted: bool,
    pub(crate) revision: u64,
}

impl Trust {
    /// Whether the project was trusted at this revision.
    pub fn is_trusted(self) -> bool {
        self.trusted
    }

    /// Reject late callbacks, even after trust was restored.
    pub fn is_current(self) -> bool {
        self == trust()
    }

    /// Launch a project-controlled command for this revision. Requires
    /// limited mode and the executable's process grant.
    pub fn spawn(self, command: crate::process::Command) -> Result<crate::process::Process> {
        inside_wisp("workspace.spawn-project");
        let id = host::spawn_project(&command, self.revision)
            .map_err(|e| Error::host("workspace.spawn-project", e))?;
        Ok(crate::process::Process::attached(id))
    }
}

/// Read trust without requiring file access. Re-read on startup.
pub fn trust() -> Trust {
    inside_wisp("workspace.trust-state");
    let (trusted, revision) = host::trust_state();
    Trust { trusted, revision }
}

fn strings<I>(globs: I) -> Vec<String>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    globs.into_iter().map(|g| g.as_ref().to_owned()).collect()
}

/// Files in the project whose paths, relative to the project root, match
/// any of `globs` (such as `**/*.test.{js,ts}`), skipping what
/// `.gitignore` ignores and `.git`. `*` matches within one folder and `**`
/// across folders. Returns absolute paths, at most `limit` of them, in a
/// walk sorted by name. Fails with
/// [`ErrorKind::InvalidArgument`](crate::ErrorKind) for no globs, an
/// absolute glob or one that doesn't parse.
pub fn find_files<I>(globs: I, limit: u32) -> Result<Vec<PathBuf>>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    inside_wisp("workspace.find-files");
    let found = host::find_files(&strings(globs), limit)
        .map_err(|e| Error::host("workspace.find-files", e))?;
    Ok(found.into_iter().map(PathBuf::from).collect())
}

/// Watches the project for files created, changed or removed whose
/// relative paths match any of `globs`, honoring `.gitignore`. Read the
/// batches with [`Watch::changed`]; dropping the [`Watch`] stops it.
pub fn watch<I>(globs: I) -> Result<Watch>
where
    I: IntoIterator,
    I::Item: AsRef<str>,
{
    inside_wisp("workspace.watch");
    let id = host::watch(&strings(globs)).map_err(|e| Error::host("workspace.watch", e))?;
    Ok(Watch::attached(id))
}

/// Stops a watch that was [detached](Watch::detach). Stopping one that
/// doesn't exist does nothing.
pub fn unwatch(watch: WatchId) {
    inside_wisp("workspace.unwatch");
    host::unwatch(watch);
}

/// A watch from [`watch`]. It takes its batches of changes while it lives,
/// and stops watching when dropped.
pub struct Watch {
    id: WatchId,
    batches: Shared<VecDeque<Vec<FileChange>>>,
    guard: Guard,
}

impl Watch {
    pub(crate) fn attached(id: WatchId) -> Self {
        let batches = Shared::new(VecDeque::new());
        let guard = executor::register(Route::Watch(id), &batches).on_drop(move || {
            if INSIDE_WISP {
                host::unwatch(id);
            }
        });
        Self { id, batches, guard }
    }

    /// The watch's id.
    pub fn id(&self) -> WatchId {
        self.id
    }

    /// The next batch of changes. Batches that arrived since the last call
    /// come one per call, oldest first.
    pub async fn changed(&mut self) -> Vec<FileChange> {
        self.batches.wait(|batches| batches.pop_front()).await
    }

    /// Lets go of the watch without stopping it: its changes go to
    /// [`Plugin::files_changed`](crate::Plugin::files_changed) until
    /// [`unwatch`]. Returns its id.
    pub fn detach(mut self) -> WatchId {
        self.guard.detach();
        self.id
    }
}

/// The code editor that has, or last had, the keyboard in this window, or
/// `None` if no code editor is open.
pub fn active_editor() -> Result<Option<Editor>> {
    inside_wisp("workspace.active-editor");
    host::active_editor().map_err(|e| Error::host("workspace.active-editor", e))
}

/// Runs a tree-sitter query over the file at `path` (absolute, in the
/// project) with the grammar Wisp uses for that file, and returns the
/// matches in document order. Predicates `#eq?`, `#not-eq?`, `#match?` and
/// `#not-match?` work, and an open editor's unsaved text counts.
///
/// Fails with [`ErrorKind::Unavailable`](crate::ErrorKind) when Wisp has no
/// grammar for the file, and with
/// [`ErrorKind::InvalidArgument`](crate::ErrorKind) when the query doesn't
/// parse (the message says where), the file is over 2 MiB, or the query
/// finds more than 10,000 matches.
///
/// ```no_run
/// use wisp_sdk::workspace;
///
/// # fn tests_in(path: &str) -> wisp_sdk::Result<()> {
/// let query = r#"(call_expression
///   function: (identifier) @fn (#match? @fn "^(it|test)$")
///   arguments: (arguments (string (string_fragment) @name)))"#;
/// for found in workspace::query(path, query)? {
///     if let Some(name) = found.capture("name") {
///         wisp_sdk::info!("test {} at line {}", name.text, name.range.start.line + 1);
///     }
/// }
/// # Ok(())
/// # }
/// ```
pub fn query(path: impl AsRef<std::path::Path>, query: &str) -> Result<Vec<QueryMatch>> {
    inside_wisp("workspace.query");
    let path = path.as_ref().to_string_lossy();
    host::query(&path, query).map_err(|e| Error::host("workspace.query", e))
}

impl QueryMatch {
    /// The first capture named `name` (without its `@`), if the match has
    /// one.
    pub fn capture(&self, name: &str) -> Option<&Capture> {
        self.captures.iter().find(|capture| capture.name == name)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::{
        Position, Range,
        executor::{deliver, run_until_stalled, spawn},
    };

    #[test]
    fn a_watch_gets_its_batches_in_order() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let out = seen.clone();
        let mut watch = Watch::attached(4);
        spawn(async move {
            loop {
                let batch = watch.changed().await;
                out.borrow_mut().push(batch.len());
            }
        });
        let change = |path: &str| FileChange {
            path: path.into(),
            kind: ChangeKind::Changed,
        };
        let (a, b, c) = (change("/p/a"), change("/p/b"), change("/p/c"));
        deliver::<VecDeque<Vec<FileChange>>>(Route::Watch(4), |q| q.push_back(vec![a, b]));
        deliver::<VecDeque<Vec<FileChange>>>(Route::Watch(4), |q| q.push_back(vec![c]));
        run_until_stalled();
        assert_eq!(*seen.borrow(), [2, 1]);
    }

    #[test]
    fn matches_find_captures_by_name() {
        let at = Position { line: 0, column: 0 };
        let found = QueryMatch {
            pattern: 0,
            captures: vec![Capture {
                name: "name".into(),
                range: Range { start: at, end: at },
                text: "adds".into(),
            }],
        };
        assert_eq!(found.capture("name").map(|c| c.text.as_str()), Some("adds"));
        assert!(found.capture("fn").is_none());
    }
}
