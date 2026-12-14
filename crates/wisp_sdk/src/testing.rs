//! Feeds Wisp's Testing tool (`wisp:testing`): a tree of test items, runs
//! with their states, messages and output, and coverage. Needs no
//! capability; the `[testing]` table in `wisp-plugin.toml` names the root's
//! label, the run profiles and the tags items may carry.
//!
//! Publish the tree with [`set_roots`] and [`set_children`], built from
//! [`Item`]s. When the user runs tests,
//! [`Plugin::run_requested`](crate::Plugin::run_requested) gets a
//! [`RunRequest`]; answer it with a [`Run`]. Paths are absolute, and lines
//! and columns start at 0:
//!
//! ```no_run
//! use std::time::Duration;
//! use wisp_sdk::testing::{self, Item, Message, Run, RunRequest};
//! use wisp_sdk::{Location, Position, Range};
//!
//! # fn publish() -> wisp_sdk::Result<()> {
//! testing::set_roots(&[Item::file("src/sum.test.ts", "sum.test.ts")
//!     .path("/p/src/sum.test.ts")])?;
//! testing::set_children(
//!     "src/sum.test.ts",
//!     &[Item::test("src/sum.test.ts#adds", "adds")
//!         .path("/p/src/sum.test.ts")
//!         .range(Range::lines(2, 4))],
//! )?;
//! # Ok(())
//! # }
//! # fn answer(request: RunRequest) -> wisp_sdk::Result<()> {
//! let run = Run::answer(&request, "Jest")?;
//! run.started("src/sum.test.ts#adds")?;
//! run.failed(
//!     "src/sum.test.ts#adds",
//!     Some(Duration::from_millis(12)),
//!     &[Message::new("expect(received).toBe(expected)")
//!         .diff("3", "4")
//!         .location(Location::at("/p/src/sum.test.ts", Range::point(Position::new(3, 18))))],
//! )?;
//! run.end()?;
//! # Ok(())
//! # }
//! ```
//!
//! Every call fails with [`ErrorKind::Unavailable`](crate::ErrorKind) for
//! a plugin without `[testing]`. The host checks calls against what this
//! instance has sent, so after a restart (a fresh instance) send the tree
//! again before naming any item; until then the Testing tool shows the
//! last tree, marked out of date.

use std::{path::Path, time::Duration};

use crate::{
    Error, Location, Range, Result,
    bindings::{exports::wisp::testing::events, wisp::testing::host},
    host::{INSIDE_WISP, inside_wisp},
};

pub use events::{Profile, RunRequest};
pub use host::{
    Branch, BuildDiagnostic, Children, DiagnosticOperation, DiagnosticSeverity, FileCoverage,
    InventoryGroup, Item, ItemId, ItemKind, LineHits, Message, RequestId, RunId, TestState,
};

impl Item {
    /// An item with `id` (the plugin's own, unique among its items, such
    /// as `src/sum.test.ts#adds`), showing `label`, with known children
    /// and nothing else set. [`Item::test`] and its siblings name the kind.
    ///
    /// ```
    /// use wisp_sdk::testing::{Children, Item, ItemKind};
    ///
    /// let item = Item::suite("a.test.ts#math", "math")
    ///     .path("/p/a.test.ts")
    ///     .tag("unit")
    ///     .description("3 tests")
    ///     .lazy();
    /// assert_eq!(item.kind, ItemKind::Suite);
    /// assert_eq!(item.children, Children::Lazy);
    /// ```
    pub fn new(id: impl Into<String>, label: impl Into<String>, kind: ItemKind) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind,
            path: None,
            range: None,
            tags: Vec::new(),
            description: None,
            children: Children::Known,
        }
    }

    /// A folder item.
    pub fn folder(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, ItemKind::Folder)
    }

    /// A file item.
    pub fn file(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, ItemKind::File)
    }

    /// A suite item, such as a `describe` block.
    pub fn suite(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, ItemKind::Suite)
    }

    /// A test item.
    pub fn test(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self::new(id, label, ItemKind::Test)
    }

    /// The absolute path of the item's file.
    pub fn path(mut self, path: impl AsRef<Path>) -> Self {
        self.path = Some(path.as_ref().to_string_lossy().into_owned());
        self
    }

    /// Where the item is in its file. A test with a range gets a gutter
    /// mark, and Run Test at Cursor finds it there.
    pub fn range(mut self, range: Range) -> Self {
        self.range = Some(range);
        self
    }

    /// Adds a tag from `[testing] tags`. An undeclared tag fails the call
    /// that sends the item.
    pub fn tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.push(tag.into());
        self
    }

    /// Dimmed text after the label.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Children arrive when the user expands the item, through
    /// [`Plugin::resolve_children`](crate::Plugin::resolve_children).
    pub fn lazy(mut self) -> Self {
        self.children = Children::Lazy;
        self
    }
}

impl Message {
    /// A failure message, such as `expect(received).toBe(expected)`.
    ///
    /// ```
    /// use wisp_sdk::{Location, testing::Message};
    ///
    /// let message = Message::new("expected 4")
    ///     .diff("4", "3")
    ///     .frame(Location::file("/p/src/sum.ts"));
    /// assert_eq!(message.expected.as_deref(), Some("4"));
    /// assert_eq!(message.stack.len(), 1);
    /// ```
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            expected: None,
            actual: None,
            location: None,
            stack: Vec::new(),
        }
    }

    /// The expected and actual values, which the details pane shows as a
    /// diff.
    pub fn diff(mut self, expected: impl Into<String>, actual: impl Into<String>) -> Self {
        self.expected = Some(expected.into());
        self.actual = Some(actual.into());
        self
    }

    /// Where it failed, such as the `expect` call. The editor shows the
    /// message's first line after that line.
    pub fn location(mut self, location: Location) -> Self {
        self.location = Some(location);
        self
    }

    /// Adds a stack frame, innermost first.
    pub fn frame(mut self, location: Location) -> Self {
        self.stack.push(location);
        self
    }
}

impl FileCoverage {
    /// Coverage of the file at `path`, with no lines or branches yet.
    ///
    /// ```
    /// use wisp_sdk::testing::FileCoverage;
    ///
    /// let file = FileCoverage::new("/p/src/sum.ts").line(0, 3).line(1, 0).branch(1, false);
    /// assert_eq!(file.lines.len(), 2);
    /// ```
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_string_lossy().into_owned(),
            lines: Vec::new(),
            branches: Vec::new(),
        }
    }

    /// Adds a line that can run (starting at 0) and how often it ran.
    pub fn line(mut self, line: u32, hits: u32) -> Self {
        self.lines.push(LineHits { line, hits });
        self
    }

    /// Adds a branch on `line` and whether any run took it.
    pub fn branch(mut self, line: u32, taken: bool) -> Self {
        self.branches.push(Branch { line, taken });
        self
    }
}

impl RunRequest {
    /// Whether the user asked for every test (`include` is empty).
    pub fn runs_all(&self) -> bool {
        self.include.is_empty()
    }
}

impl BuildDiagnostic {
    /// A compiler message for an existing project file. The span uses zero-based
    /// lines and UTF-8 byte columns.
    pub fn new(
        path: impl AsRef<Path>,
        range: Range,
        severity: DiagnosticSeverity,
        message: impl Into<String>,
    ) -> Self {
        Self {
            location: Location::at(path, range),
            severity,
            message: message.into(),
        }
    }
}

/// Replaces this provider's compiler report in Problems and open editors.
/// Pass an empty slice to clear it. The latest active operation owns the report.
/// Each report may contain up to 4096 diagnostics and 4 MiB of paths and messages.
pub fn replace_diagnostics(
    operation: DiagnosticOperation,
    diagnostics: &[BuildDiagnostic],
) -> Result<()> {
    inside_wisp("testing.replace-diagnostics");
    host::replace_diagnostics(operation, diagnostics)
        .map_err(|e| Error::host("testing.replace-diagnostics", e))
}

/// Updates the progress row of an active collection.
pub fn collection_progress(collection: u64, message: &str) -> Result<()> {
    inside_wisp("testing.collection-progress");
    host::collection_progress(collection, message)
        .map_err(|e| Error::host("testing.collection-progress", e))
}

/// Replaces covered scopes together on success. On error the previous inventory remains.
pub fn finish_collection(
    collection: u64,
    outcome: std::result::Result<&[InventoryGroup], &str>,
) -> Result<()> {
    inside_wisp("testing.finish-collection");
    host::finish_collection(collection, outcome)
        .map_err(|e| Error::host("testing.finish-collection", e))
}

/// Replaces the roots of the plugin's Testing tree. Items not in `items`
/// are removed with their descendants.
pub fn set_roots(items: &[Item]) -> Result<()> {
    inside_wisp("testing.set-children");
    host::set_children(None, items).map_err(|e| Error::host("testing.set-children", e))
}

/// Replaces the children of `parent`. Items not in `items` are removed
/// with their descendants. Fails with
/// [`ErrorKind::NotFound`](crate::ErrorKind) for an unknown parent.
pub fn set_children(parent: &str, items: &[Item]) -> Result<()> {
    inside_wisp("testing.set-children");
    host::set_children(Some(parent), items)
        .map_err(|e| Error::from(e).context(format!("testing.set-children `{parent}`")))
}

/// Replaces an item's fields, keeping its place and children.
pub fn update_item(item: &Item) -> Result<()> {
    inside_wisp("testing.update-item");
    host::update_item(item).map_err(|e| Error::host("testing.update-item", e))
}

/// Removes an item and its descendants. Removing one that doesn't exist
/// does nothing.
pub fn remove_item(id: &str) {
    inside_wisp("testing.remove-item");
    host::remove_item(id);
}

/// A run in the Testing tool, from [`Run::begin`] or [`Run::answer`].
/// Until it ends, the tool shows it as going. Dropping it ends it, so keep
/// it in the task or state that feeds it. Its methods fail with
/// [`ErrorKind::NotFound`](crate::ErrorKind) for an item this instance
/// hasn't sent.
pub struct Run {
    id: RunId,
    ended: bool,
}

impl Run {
    /// Begins a run answering `request`, or on the plugin's own account
    /// with `None` (as a watch mode does). `name` shows with the run, such
    /// as `Jest (watch)`.
    pub fn begin(request: Option<RequestId>, name: &str) -> Result<Run> {
        inside_wisp("testing.begin-run");
        let id = host::begin_run(request, name).map_err(|e| Error::host("testing.begin-run", e))?;
        Ok(Run { id, ended: false })
    }

    /// Begins the run the user asked for with `request`.
    pub fn answer(request: &RunRequest, name: &str) -> Result<Run> {
        Self::begin(Some(request.request), name)
    }

    /// The run's id, which
    /// [`Plugin::run_cancelled`](crate::Plugin::run_cancelled) names.
    pub fn id(&self) -> RunId {
        self.id
    }

    /// Sets `item`'s state in the run, with how long it took and why it
    /// failed. Each call replaces the item's state and messages.
    pub fn set_state(
        &self,
        item: &str,
        state: TestState,
        duration: Option<Duration>,
        messages: &[Message],
    ) -> Result<()> {
        inside_wisp("testing.set-state");
        let duration = duration.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        host::set_state(self.id, item, state, duration, messages)
            .map_err(|e| Error::from(e).context(format!("testing.set-state `{item}`")))
    }

    /// Marks `item` queued.
    pub fn queued(&self, item: &str) -> Result<()> {
        self.set_state(item, TestState::Queued, None, &[])
    }

    /// Marks `item` running.
    pub fn started(&self, item: &str) -> Result<()> {
        self.set_state(item, TestState::Running, None, &[])
    }

    /// Marks `item` passed.
    pub fn passed(&self, item: &str, duration: Option<Duration>) -> Result<()> {
        self.set_state(item, TestState::Passed, duration, &[])
    }

    /// Marks `item` failed, with why.
    pub fn failed(
        &self,
        item: &str,
        duration: Option<Duration>,
        messages: &[Message],
    ) -> Result<()> {
        self.set_state(item, TestState::Failed, duration, messages)
    }

    /// Marks `item` errored: it couldn't run, as when its file doesn't
    /// compile.
    pub fn errored(&self, item: &str, messages: &[Message]) -> Result<()> {
        self.set_state(item, TestState::Errored, None, messages)
    }

    /// Records that this run could not verify the item's outcome.
    pub fn unknown(&self, item: &str, messages: &[Message]) -> Result<()> {
        inside_wisp("testing.set-unknown");
        host::set_unknown(self.id, item, messages)
            .map_err(|e| Error::from(e).context(format!("testing.set-unknown `{item}`")))
    }

    /// Marks `item` skipped.
    pub fn skipped(&self, item: &str) -> Result<()> {
        self.set_state(item, TestState::Skipped, None, &[])
    }

    /// Adds output to the run, drawn as a terminal draws it, so ANSI
    /// colors show.
    pub fn append_output(&self, output: impl AsRef<[u8]>) -> Result<()> {
        self.append_output_for(output, None, None)
    }

    /// Adds output that also shows in `item`'s details, and belongs to
    /// `location` when given.
    pub fn append_output_for(
        &self,
        output: impl AsRef<[u8]>,
        item: Option<&str>,
        location: Option<&Location>,
    ) -> Result<()> {
        inside_wisp("testing.append-output");
        host::append_output(self.id, output.as_ref(), item, location)
            .map_err(|e| Error::host("testing.append-output", e))
    }

    /// Sets the run's coverage, replacing what earlier calls set for the
    /// same files.
    pub fn set_coverage(&self, files: &[FileCoverage]) -> Result<()> {
        inside_wisp("testing.set-coverage");
        host::set_coverage(self.id, files).map_err(|e| Error::host("testing.set-coverage", e))
    }

    /// Ends the run. Items still queued or running in it turn skipped in the
    /// Testing tool.
    pub fn end(mut self) -> Result<()> {
        self.ended = true;
        inside_wisp("testing.end-run");
        host::end_run(self.id).map_err(|e| Error::host("testing.end-run", e))
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        if !self.ended && INSIDE_WISP {
            let _ = host::end_run(self.id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Position;

    #[test]
    fn items_build_the_record_the_host_takes() {
        let item = Item::test("a.test.ts#adds", "adds")
            .path("/p/a.test.ts")
            .range(Range::lines(3, 5))
            .tag("slow");
        assert_eq!(
            item,
            Item {
                id: "a.test.ts#adds".into(),
                label: "adds".into(),
                kind: ItemKind::Test,
                path: Some("/p/a.test.ts".into()),
                range: Some(Range {
                    start: Position { line: 3, column: 0 },
                    end: Position { line: 6, column: 0 },
                }),
                tags: vec!["slow".into()],
                description: None,
                children: Children::Known,
            }
        );
    }

    #[test]
    fn messages_and_coverage_build_up() {
        let at = Location::at("/p/a.ts", Range::point(Position::new(1, 2)));
        let message = Message::new("boom").location(at.clone()).frame(at.clone());
        assert_eq!(message.location, Some(at));
        assert_eq!(message.expected, None);
        let file = FileCoverage::new("/p/a.ts").line(0, 1).branch(0, true);
        assert_eq!(file.lines, [LineHits { line: 0, hits: 1 }]);
        assert_eq!(
            file.branches,
            [Branch {
                line: 0,
                taken: true
            }]
        );
    }

    #[test]
    fn an_empty_include_runs_everything() {
        let request = RunRequest {
            request: 1,
            profile: Profile::Run,
            include: vec![],
            exclude: vec!["a".into()],
        };
        assert!(request.runs_all());
    }
}
