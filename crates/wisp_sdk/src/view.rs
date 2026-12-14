//! The plugin's own views (`wisp:view`): tools and tabs declared under
//! `[[views]]` in `wisp-plugin.toml`, whose content the plugin describes
//! and Wisp draws. Needs no capability.
//!
//! A view with `many = false` is a tool the user opens from View > Tools,
//! the palette or an area's + button. A view with `many = true` is a tab
//! the plugin opens with [`open`] and a key, one per key.
//!
//! Wisp asks for a view's content with [`Plugin::render`] when it comes
//! into sight, and again after [`invalidate`]. A render is a pure read of
//! the plugin's state, built with this module's functions so that it reads
//! as the tree it makes. Rows come a page at a time from [`Plugin::rows`],
//! and what the user does arrives at [`Plugin::view_event`]:
//!
//! ```no_run
//! use wisp_sdk::{
//!     Activation, Plugin, Result,
//!     view::{self, Cell, Column, Element, Page, Row, RowsRequest, Tone, View, ViewEvent},
//! };
//!
//! struct Containers {
//!     rows: Vec<Row>,
//! }
//!
//! impl Plugin for Containers {
//!     fn activate(_activation: Activation) -> Result<Self> {
//!         Ok(Containers { rows: Vec::new() })
//!     }
//!
//!     fn render(&mut self, _view: &View) -> Result<Element> {
//!         Ok(view::stack([
//!             view::toolbar([view::button("refresh", "Refresh").icon("refresh-cw")]),
//!             view::table("list", "containers")
//!                 .columns([Column::new("Name").width(200), Column::new("State")])
//!                 .empty("No containers."),
//!         ]))
//!     }
//!
//!     fn rows(&mut self, request: RowsRequest) -> Result<Page> {
//!         Ok(Page::from_slice(&self.rows, &request))
//!     }
//!
//!     fn view_event(&mut self, view: View, event: ViewEvent) -> Result<()> {
//!         if event == ViewEvent::Clicked("refresh".into()) {
//!             self.rows = vec![Row::new(
//!                 "web-1",
//!                 [Cell::text("web-1"), Cell::badge("running").tone(Tone::Success)],
//!             )];
//!             view::source_changed(&view, "containers", None);
//!         }
//!         Ok(())
//!     }
//! }
//! # wisp_sdk::export!(Containers);
//! ```
//!
//! # Nodes
//!
//! Layout: [`stack`] (top to bottom), [`row`] (side by side), [`split`]
//! (two panes with a divider), [`separator`]. Controls: [`toolbar`] holding
//! [`button`], [`toggle`], [`text_field`] and [`separator`]; buttons also go
//! in a [`callout`]. Content: [`text`], [`markdown`], [`badge`],
//! [`sparkline`], [`log`], and the rows nodes [`list`], [`table`] and
//! [`tree`]. [`nothing`] draws nothing, for a part that's sometimes absent.
//!
//! Nodes that send events or keep state take an id first: buttons, toggles,
//! text fields, rows nodes, splits and logs. Ids are unique within a
//! render, and Wisp keeps each one's state across renders by its id: scroll,
//! selection, expansion, a split's divider, focus, and a field's text while
//! it has the keyboard.
//!
//! # Limits
//!
//! A render takes at most 2,000 nodes and a depth of 32; titles and text at
//! most 4 KiB each, badges at most 32 characters, Markdown at most 256 KiB,
//! the whole render at most 1 MiB; ids at most 128 bytes. A render that
//! breaks one fails, and Wisp keeps the last good render under a strip
//! naming the node and the limit, such as "view.render: node 4 (`badge`)
//! text is 41 characters; badges take at most 32".
//!
//! [`Plugin::render`]: crate::Plugin::render
//! [`Plugin::rows`]: crate::Plugin::rows
//! [`Plugin::view_event`]: crate::Plugin::view_event

use std::fmt;

use crate::{
    Error, Result,
    bindings::wisp::view::{host, types},
    host::inside_wisp,
};

pub use types::{
    ActionOnRows, Align, Badge, Button, Callout, Cell, Choice, Choices, Column, Field, FieldText,
    Form, FormActions, Input, Kind, LogId, Node, Page, Row, RowAction, RowRef, Rows, RowsRef,
    SelectionMode, SortRequest, Sparkline, Text, TextCell, TextField, Toggle, Toggled, Tone, View,
    ViewEvent,
};

/// The most bytes one `append-log` call takes; [`Log::append`] splits
/// longer appends.
const MAX_APPEND: usize = 64 * 1024;

impl View {
    /// The single view `id`, which has no key: a tool such as
    /// `containers`.
    ///
    /// ```
    /// use wisp_sdk::view::View;
    ///
    /// assert_eq!(View::single("containers").to_string(), "containers");
    /// assert_eq!(View::keyed("logs", "web-1").to_string(), "logs `web-1`");
    /// ```
    pub fn single(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            key: None,
        }
    }

    /// The tab of the `many` view `id` opened with `key`.
    pub fn keyed(id: impl Into<String>, key: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            key: Some(key.into()),
        }
    }
}

impl fmt::Display for View {
    /// The view's id, then its key in backticks for a `many` view.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "{} `{key}`", self.id),
            None => f.write_str(&self.id),
        }
    }
}

/// Opens a view, or brings it forward when it's open: a single view with
/// no key, a `many` view with a key, one tab per key, at most 20 of one
/// kind. `title` replaces a `many` view's title from `[[views]]`, such as
/// "Logs: web-1". The tab takes the keyboard only when the plugin opens it
/// for something the user did: a command, a click, a row action, Enter on
/// a row or an answer to its prompt. That lasts until the plugin opens one
/// view or terminal for it, 5 seconds pass, or the user presses a key or
/// clicks again.
///
/// Fails with [`ErrorKind::InvalidArgument`](crate::ErrorKind) for a view
/// that isn't declared, a key for a single view, no key for a `many` view,
/// or a 21st open view of one kind.
///
/// ```no_run
/// use wisp_sdk::view;
///
/// # fn logs() -> wisp_sdk::Result<()> {
/// let logs = view::open("logs", Some("web-1"), Some("Logs: web-1"))?;
/// view::set_title(&logs, "Logs: web-1 (stopped)")?;
/// # Ok(())
/// # }
/// ```
pub fn open(id: &str, key: Option<&str>, title: Option<&str>) -> Result<View> {
    inside_wisp("view.open");
    host::open(id, key, title).map_err(|e| Error::host("view.open", e))
}

/// Closes an open view. Fails with
/// [`ErrorKind::NotFound`](crate::ErrorKind) for one that isn't open.
pub fn close(view: &View) -> Result<()> {
    inside_wisp("view.close");
    host::close(view).map_err(|e| Error::host("view.close", e))
}

/// Sets an open view's title. Fails with
/// [`ErrorKind::NotFound`](crate::ErrorKind) for one that isn't open.
pub fn set_title(view: &View, title: &str) -> Result<()> {
    inside_wisp("view.set-title");
    host::set_title(view, title).map_err(|e| Error::host("view.set-title", e))
}

/// Says a view's content changed, so Wisp asks for a render: at once when
/// it's in sight, at most one per 50 ms, or when it comes into sight. Calls
/// in between ask for one render. Wisp logs a call for a view that isn't
/// open.
pub fn invalidate(view: &View) {
    inside_wisp("view.invalidate");
    host::invalidate(view);
}

/// Says the rows of `source` changed under `parent` (a row id), or the
/// whole source when `None`. Wisp drops the pages it holds there and asks
/// for those in sight again; selection and expansion stay by row id.
pub fn source_changed(view: &View, source: &str, parent: Option<&str>) {
    inside_wisp("view.source-changed");
    host::source_changed(view, source, parent);
}

/// A log stream that [`log`] nodes show. Wisp keeps its last 5,000 lines,
/// with ANSI colors, and the bytes go to Wisp without a round trip through
/// the plugin: from [`Log::append`], or from a process's output through
/// [`Process::pipe_to`](crate::process::Process::pipe_to).
///
/// Streams end with the instance, and an instance holds at most 64. A view
/// showing an ended stream keeps its lines and says it ended. Dropping a
/// `Log` leaves the stream as it is.
///
/// ```no_run
/// use wisp_sdk::{process::Command, view::{self, Log}};
///
/// # fn follow() -> wisp_sdk::Result<()> {
/// let log = Log::create()?;
/// let docker = Command::new("docker").args(["logs", "-f", "web-1"]).spawn()?;
/// docker.pipe_to(&log)?;
/// wisp_sdk::spawn(async move {
///     let status = docker.wait().await;
///     log.append(format!("\x1b[2mdocker logs ended with {status}\x1b[0m\r\n"))?;
///     log.end()
/// });
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Log {
    id: LogId,
}

impl Log {
    /// Starts a stream. Fails with
    /// [`ErrorKind::InvalidArgument`](crate::ErrorKind) when the instance
    /// holds 64 already.
    pub fn create() -> Result<Log> {
        inside_wisp("view.create-log");
        let id = host::create_log().map_err(|e| Error::host("view.create-log", e))?;
        Ok(Log { id })
    }

    /// The stream's id, which a [`log`] node shows.
    pub fn id(&self) -> LogId {
        self.id
    }

    /// Adds bytes to the stream, in calls of at most 64 KiB. Fails with
    /// [`ErrorKind::NotFound`](crate::ErrorKind) once the stream ended.
    pub fn append(&self, bytes: impl AsRef<[u8]>) -> Result<()> {
        inside_wisp("view.append-log");
        for chunk in bytes.as_ref().chunks(MAX_APPEND) {
            host::append_log(self.id, chunk).map_err(|e| Error::host("view.append-log", e))?;
        }
        Ok(())
    }

    /// Empties the stream in every view that shows it.
    pub fn clear(&self) -> Result<()> {
        inside_wisp("view.clear-log");
        host::clear_log(self.id).map_err(|e| Error::host("view.clear-log", e))
    }

    /// Ends the stream: its views keep its lines and say it ended.
    pub fn end(&self) -> Result<()> {
        inside_wisp("view.end-log");
        host::end_log(self.id).map_err(|e| Error::host("view.end-log", e))
    }

    pub(crate) fn pipe(process: u64, log: &Log) -> Result<()> {
        inside_wisp("view.pipe-to-log");
        host::pipe_to_log(process, log.id).map_err(|e| Error::host("view.pipe-to-log", e))
    }
}

/// What Wisp asks [`Plugin::rows`](crate::Plugin::rows) for: rows of
/// `source` in `view` from `start`, at most `count` of them, under `parent`
/// (a row id) or at the top when `None`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RowsRequest {
    pub view: View,
    pub source: String,
    pub parent: Option<String>,
    pub start: u32,
    pub count: u32,
}

impl Page {
    /// A page of `rows` from a source holding `total` rows under the
    /// parent asked for.
    pub fn new(total: u32, rows: Vec<Row>) -> Self {
        Self { total, rows }
    }

    /// No rows: the source is empty, and the rows node shows its `empty`
    /// text.
    pub fn empty() -> Self {
        Self::new(0, Vec::new())
    }

    /// The rows `request` asks for, cut from all of a source's `rows`, for
    /// small collections that need no paging of their own.
    ///
    /// ```
    /// use wisp_sdk::view::{Page, Row, RowsRequest, View};
    ///
    /// let rows: Vec<Row> = (0..120).map(|i| Row::new(format!("r{i}"), [format!("Row {i}")])).collect();
    /// let request = RowsRequest {
    ///     view: View::single("containers"),
    ///     source: "containers".into(),
    ///     parent: None,
    ///     start: 100,
    ///     count: 50,
    /// };
    /// let page = Page::from_slice(&rows, &request);
    /// assert_eq!(page.total, 120);
    /// assert_eq!(page.rows.len(), 20);
    /// assert_eq!(page.rows[0].id, "r100");
    /// ```
    pub fn from_slice(rows: &[Row], request: &RowsRequest) -> Self {
        let start = (request.start as usize).min(rows.len());
        let end = start.saturating_add(request.count as usize).min(rows.len());
        Self::new(
            u32::try_from(rows.len()).unwrap_or(u32::MAX),
            rows[start..end].to_vec(),
        )
    }
}

impl Row {
    /// A row with `id`, unique in its source, and its cells: at most as
    /// many as the node's columns, or one without columns. Anything that
    /// turns into a [`Cell`] works, a plain string being a text cell.
    ///
    /// ```
    /// use wisp_sdk::view::{Cell, Row, Tone};
    ///
    /// let row = Row::new(
    ///     "web-1",
    ///     [
    ///         Cell::text("web-1").icon("container"),
    ///         Cell::badge("running").tone(Tone::Success),
    ///         Cell::sparkline([1.0, 4.0, 2.5], "CPU 2.5%"),
    ///     ],
    /// )
    /// .item_kind("container")
    /// .actions(["stop", "logs"]);
    /// assert_eq!(row.cells.len(), 3);
    /// assert_eq!(row.item_kind.as_deref(), Some("container"));
    /// ```
    pub fn new<C: Into<Cell>>(id: impl Into<String>, cells: impl IntoIterator<Item = C>) -> Self {
        Self {
            id: id.into(),
            cells: cells.into_iter().map(Into::into).collect(),
            item_kind: None,
            children: false,
            expanded: false,
            busy: false,
            actions: Vec::new(),
        }
    }

    /// What kind of thing the row is, which `view_item` conditions in
    /// `wisp-plugin.toml` read, such as `container`.
    pub fn item_kind(mut self, kind: impl Into<String>) -> Self {
        self.item_kind = Some(kind.into());
        self
    }

    /// Says the row has children, so a tree offers to open it. Wisp asks
    /// for them with the row's id as the request's `parent`.
    pub fn expandable(mut self) -> Self {
        self.children = true;
        self
    }

    /// Opens the row the first time Wisp sees it, as a group a tree shows
    /// open by default. After that Wisp keeps whether the user opened it.
    /// Implies [`Row::expandable`].
    pub fn expanded(mut self) -> Self {
        self.children = true;
        self.expanded = true;
        self
    }

    /// Draws a spinner in place of the first cell's icon, while something
    /// happens to the row.
    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// The ids of the node's actions this row offers, from
    /// [`Element::actions`].
    pub fn actions<A: Into<String>>(mut self, actions: impl IntoIterator<Item = A>) -> Self {
        self.actions = actions.into_iter().map(Into::into).collect();
        self
    }
}

impl Cell {
    /// A text cell, without an icon, in the text color.
    pub fn text(text: impl Into<String>) -> Self {
        Cell::Text(TextCell {
            text: text.into(),
            tone: Tone::Default,
            icon: None,
            tooltip: None,
        })
    }

    /// A badge cell: short text, at most 32 characters, such as
    /// "running".
    pub fn badge(text: impl Into<String>) -> Self {
        Cell::Badge(Badge {
            text: text.into(),
            tone: Tone::Default,
        })
    }

    /// A sparkline the height of the row after its `label`, such as
    /// "12.5%", drawn at the cell's start; the label alone when the cell
    /// has no room for 24 px of line too. The label also names it for
    /// screen readers and is its tooltip.
    pub fn sparkline(values: impl IntoIterator<Item = f64>, label: impl Into<String>) -> Self {
        Cell::Sparkline(Sparkline::new(values, label))
    }

    /// Sets the cell's color by meaning.
    pub fn tone(mut self, tone: Tone) -> Self {
        match &mut self {
            Cell::Text(cell) => cell.tone = tone,
            Cell::Badge(badge) => badge.tone = tone,
            Cell::Sparkline(sparkline) => sparkline.tone = tone,
        }
        self
    }

    /// Draws an icon from Wisp's icon list before a text cell's text. Only
    /// text cells have one; on others it does nothing.
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        if let Cell::Text(cell) = &mut self {
            cell.icon = Some(name.into());
        }
        self
    }

    /// Shows `text` when the pointer rests on a text cell, and gives it to
    /// screen readers as the cell's description, such as the full name a
    /// shortened cell stands for. At most 4 KiB; empty text sets none. Only
    /// text cells have one; on others it does nothing.
    ///
    /// ```
    /// use wisp_sdk::view::{Cell, TextCell, Tone};
    ///
    /// let name = Cell::text("db").icon("container").tooltip("wisp-kit-db-1");
    /// assert_eq!(
    ///     name,
    ///     Cell::Text(TextCell {
    ///         text: "db".into(),
    ///         tone: Tone::Default,
    ///         icon: Some("container".into()),
    ///         tooltip: Some("wisp-kit-db-1".into()),
    ///     })
    /// );
    /// ```
    pub fn tooltip(mut self, text: impl Into<String>) -> Self {
        if let Cell::Text(cell) = &mut self {
            let text = text.into();
            cell.tooltip = (!text.is_empty()).then_some(text);
        }
        self
    }
}

impl From<&str> for Cell {
    fn from(text: &str) -> Self {
        Cell::text(text)
    }
}

impl From<String> for Cell {
    fn from(text: String) -> Self {
        Cell::text(text)
    }
}

impl From<TextCell> for Cell {
    fn from(cell: TextCell) -> Self {
        Cell::Text(cell)
    }
}

impl From<Badge> for Cell {
    fn from(badge: Badge) -> Self {
        Cell::Badge(badge)
    }
}

impl From<Sparkline> for Cell {
    fn from(sparkline: Sparkline) -> Self {
        Cell::Sparkline(sparkline)
    }
}

impl Sparkline {
    /// A trend line of `values`, oldest first, at most 240 finite numbers,
    /// scaled to the largest, in the default chart color.
    pub fn new(values: impl IntoIterator<Item = f64>, label: impl Into<String>) -> Self {
        Self {
            values: values.into_iter().collect(),
            max: None,
            tone: Tone::Default,
            label: label.into(),
        }
    }

    /// The value at the top, such as 100 for a percentage.
    pub fn max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }

    /// Sets the line's color by meaning.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
}

impl Column {
    /// A column headed `title` that shares the width the fixed columns
    /// leave, never less than its heading's width or 120 px (the rows
    /// scroll sideways when the columns don't fit), its cells at the start.
    ///
    /// ```
    /// use wisp_sdk::view::{Align, Column};
    ///
    /// let cpu = Column::new("CPU").width(80).end();
    /// assert_eq!((cpu.width, cpu.align), (Some(80), Align::End));
    /// ```
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            width: None,
            align: Align::Start,
            sortable: false,
        }
    }

    /// Let the user request a sort by this column. Handle `ViewEvent::Sort`
    /// by sorting the source before paging and calling `source_changed`.
    pub fn sortable(mut self) -> Self {
        self.sortable = true;
        self
    }

    /// A fixed width in pixels, held between 24 and 800.
    pub fn width(mut self, px: u32) -> Self {
        self.width = Some(px);
        self
    }

    /// Keeps the cells to the column's end, as for numbers.
    pub fn end(mut self) -> Self {
        self.align = Align::End;
        self
    }
}

impl RowAction {
    /// An action with `id`, unique among the node's actions, in the row's
    /// menu as `title`. Rows offer it by naming its id in
    /// [`Row::actions`].
    ///
    /// ```
    /// use wisp_sdk::view::{RowAction, Tone};
    ///
    /// let stop = RowAction::new("stop", "Stop").icon("square").inline();
    /// let remove = RowAction::new("remove", "Remove…").tone(Tone::Danger);
    /// assert!(stop.inline && !remove.inline);
    /// ```
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            icon: None,
            inline: false,
            tone: Tone::Default,
            group: None,
        }
    }

    /// An icon from Wisp's icon list. An inline action needs one.
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        self.icon = Some(name.into());
        self
    }

    /// Also shows the action as a button at the row's end, on hover and on
    /// the selected row, titled for its tooltip.
    pub fn inline(mut self) -> Self {
        self.inline = true;
        self
    }

    /// Sets the action's color by meaning, such as `Danger` for Remove.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Puts the action in the row menu's group `name`: a line parts two
    /// actions next to each other in different groups, as in VS Code's
    /// menus. Inline buttons don't show it.
    ///
    /// ```
    /// use wisp_sdk::view::RowAction;
    ///
    /// let actions = [
    ///     RowAction::new("stop", "Stop").group("state"),
    ///     RowAction::new("logs", "Show Logs").group("open"),
    /// ];
    /// assert_eq!(actions[1].group.as_deref(), Some("open"));
    /// ```
    pub fn group(mut self, name: impl Into<String>) -> Self {
        self.group = Some(name.into());
        self
    }
}

/// A part of a render: a node with its children, built by this module's
/// functions and their setters. [`Element::into_nodes`] flattens it into
/// the list Wisp takes, which [`Plugin::render`](crate::Plugin::render)
/// does for the plugin.
///
/// A setter that a node's kind doesn't take, such as `icon` on a `text`,
/// fails the render with an error naming the node.
#[derive(Clone, Debug, PartialEq)]
#[must_use = "an Element draws nothing until a render returns it"]
pub struct Element {
    graphic: Option<Box<Attachment>>,
    id: Option<String>,
    /// `None` for [`nothing`].
    kind: Option<Kind>,
    children: Vec<Element>,
    /// The first setter given that the kind doesn't take, and which kinds
    /// take it.
    misused: Option<(&'static str, &'static str)>,
}

impl Element {
    fn new(kind: Kind) -> Self {
        Self {
            id: None,
            kind: Some(kind),
            children: Vec::new(),
            misused: None,
            graphic: None,
        }
    }

    fn with_id(id: impl Into<String>, kind: Kind) -> Self {
        Self::new(kind).id(id)
    }

    fn container(kind: Kind, children: impl IntoIterator<Item = Element>) -> Self {
        Self::new(kind).children(children)
    }

    /// Notes a setter the kind doesn't take, keeping the first.
    fn misuse(&mut self, setter: &'static str, takers: &'static str) {
        self.misused.get_or_insert((setter, takers));
    }

    /// Sets or replaces the node's id, unique within the render. Any node
    /// may have one; those that send events or keep state need one, and
    /// their functions take it first.
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// Adds a child after the others.
    pub fn child(mut self, child: Element) -> Self {
        self.children.push(child);
        self
    }

    /// Adds children after the others, such as a [`callout`]'s buttons.
    pub fn children(mut self, children: impl IntoIterator<Item = Element>) -> Self {
        self.children.extend(children);
        self
    }

    /// An icon from Wisp's icon list, for a button or a toggle.
    pub fn icon(mut self, name: impl Into<String>) -> Self {
        match &mut self.kind {
            Some(Kind::Button(button)) => button.icon = Some(name.into()),
            Some(Kind::Toggle(toggle)) => toggle.icon = Some(name.into()),
            _ => self.misuse("icon", "buttons and toggles"),
        }
        self
    }

    /// Text shown on hover, for a button.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        match &mut self.kind {
            Some(Kind::Button(button)) => button.tooltip = Some(tooltip.into()),
            _ => self.misuse("tooltip", "buttons"),
        }
        self
    }

    /// The color by meaning, for a button, text, badge, callout or
    /// sparkline.
    pub fn tone(mut self, tone: Tone) -> Self {
        match &mut self.kind {
            Some(Kind::Button(button)) => button.tone = tone,
            Some(Kind::Text(text)) if self.graphic.is_none() => text.tone = tone,
            Some(Kind::Badge(badge)) => badge.tone = tone,
            Some(Kind::Callout(callout)) => callout.tone = tone,
            Some(Kind::Sparkline(sparkline)) => sparkline.tone = tone,
            _ => self.misuse("tone", "buttons, texts, badges, callouts and sparklines"),
        }
        self
    }

    /// False disables a button or a form field.
    pub fn enabled(mut self, enabled: bool) -> Self {
        match &mut self.kind {
            Some(Kind::Button(button)) => button.enabled = enabled,
            Some(Kind::Field(field)) => field.enabled = enabled,
            _ => self.misuse("enabled", "buttons and fields"),
        }
        self
    }

    /// Help shown below a field.
    pub fn description(mut self, text: impl Into<String>) -> Self {
        match &mut self.kind {
            Some(Kind::Field(field)) => field.description = Some(text.into()),
            _ => self.misuse("description", "fields"),
        }
        self
    }

    /// Validation error shown with the field after a failed submission.
    pub fn problem(mut self, text: impl Into<String>) -> Self {
        match &mut self.kind {
            Some(Kind::Field(field)) => field.problem = Some(text.into()),
            _ => self.misuse("problem", "fields"),
        }
        self
    }

    /// Disable a form while its submission is in flight.
    pub fn busy(mut self, busy: bool) -> Self {
        match &mut self.kind {
            Some(Kind::EditorForm(form)) => form.busy = busy,
            _ => self.misuse("busy", "forms"),
        }
        self
    }

    /// A text field's text. While the field has the keyboard, the user's
    /// text stays whatever the render says.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        match &mut self.kind {
            Some(Kind::TextField(field)) => field.value = value.into(),
            _ => self.misuse("value", "text fields"),
        }
        self
    }

    /// Sets a text in the editor's monospace font.
    pub fn mono(mut self) -> Self {
        match &mut self.kind {
            Some(Kind::Text(text)) if self.graphic.is_none() => text.mono = true,
            _ => self.misuse("mono", "texts"),
        }
        self
    }

    /// The value at a sparkline's top, such as 100 for a percentage.
    pub fn max(mut self, max: f64) -> Self {
        match &mut self.kind {
            Some(Kind::Sparkline(sparkline)) => sparkline.max = Some(max),
            _ => self.misuse("max", "sparklines"),
        }
        self
    }

    /// A rows node's columns. A row has at most as many cells as there are
    /// columns, or one cell when there are none.
    pub fn columns(mut self, columns: impl IntoIterator<Item = Column>) -> Self {
        match &mut self.kind {
            Some(Kind::Rows(rows)) => rows.columns = columns.into_iter().collect(),
            _ => self.misuse("columns", "lists, tables and trees"),
        }
        self
    }

    /// How many rows the user can select in a rows node: one, the default,
    /// none, or many by stable row ID.
    pub fn selection(mut self, selection: SelectionMode) -> Self {
        match &mut self.kind {
            Some(Kind::Rows(rows)) => rows.selection = selection,
            _ => self.misuse("selection", "lists, tables and trees"),
        }
        self
    }

    /// What the user can do to a rows node's rows, from a row's menu or as
    /// buttons at its end. Each row names those it offers in
    /// [`Row::actions`].
    pub fn actions(mut self, actions: impl IntoIterator<Item = RowAction>) -> Self {
        match &mut self.kind {
            Some(Kind::Rows(rows)) => rows.actions = actions.into_iter().collect(),
            _ => self.misuse("actions", "lists, tables and trees"),
        }
        self
    }

    /// The text a rows node shows when its source has no rows.
    pub fn empty(mut self, text: impl Into<String>) -> Self {
        match &mut self.kind {
            Some(Kind::Rows(rows)) => rows.empty = Some(text.into()),
            _ => self.misuse("empty", "lists, tables and trees"),
        }
        self
    }

    /// Flattens the element into the list Wisp takes: pre-order, node 0
    /// the root, each other node naming its parent's index. [`nothing`] and
    /// its children leave no node, so a render of only `nothing()` is
    /// empty. Fails with a message naming the node when a setter was given
    /// that its kind doesn't take.
    ///
    /// ```
    /// use wisp_sdk::view::{self, Kind};
    ///
    /// let nodes = view::stack([
    ///     view::toolbar([view::button("refresh", "Refresh").icon("refresh-cw")]),
    ///     view::text("3 containers").icon("container"),
    /// ])
    /// .into_nodes();
    /// assert_eq!(
    ///     nodes.unwrap_err(),
    ///     "node 3 (`text`) was given `icon`, which only buttons and toggles take"
    /// );
    ///
    /// let nodes = view::stack([view::text("Hello"), view::nothing()]).into_nodes().unwrap();
    /// assert_eq!(nodes.len(), 2);
    /// assert_eq!(nodes[1].parent, Some(0));
    /// assert!(matches!(nodes[1].kind, Kind::Text(_)));
    /// ```
    pub fn into_nodes(self) -> std::result::Result<Vec<Node>, String> {
        self.flatten(|_, _| Ok(()))
    }

    pub(crate) fn into_render(self) -> std::result::Result<Vec<Node>, String> {
        self.flatten(|index, graphic| (graphic.send)(index, &graphic.data))
    }

    fn flatten(
        self,
        mut attach: impl FnMut(u32, &Attachment) -> std::result::Result<(), String>,
    ) -> std::result::Result<Vec<Node>, String> {
        let mut nodes = Vec::new();
        let mut pending = vec![(self, None)];
        while let Some((element, parent)) = pending.pop() {
            let Some(kind) = element.kind else { continue };
            let index = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
            if let Some((setter, takers)) = element.misused {
                return Err(format!(
                    "node {index} (`{}`) was given `{setter}`, which only {takers} take",
                    if element.graphic.is_some() {
                        "visual"
                    } else {
                        kind_name(&kind)
                    }
                ));
            }
            if let Some(graphic) = element.graphic {
                attach(index, &graphic)?;
            }
            nodes.push(Node {
                parent,
                id: element.id,
                kind,
            });
            pending.extend(
                element
                    .children
                    .into_iter()
                    .rev()
                    .map(|child| (child, Some(index))),
            );
        }
        Ok(nodes)
    }
}

pub use crate::bindings::wisp::visual::host::{Chart, Edge, Graphic, Raster, Topology, Vertex};

// Keep the WIT import reachable only from plugins constructing graphics.
// Equality compares the payload. All attachments use the same sender.
#[derive(Clone, Debug)]
struct Attachment {
    data: Graphic,
    send: fn(u32, &Graphic) -> std::result::Result<(), String>,
}

impl PartialEq for Attachment {
    fn eq(&self, other: &Self) -> bool {
        self.data == other.data
    }
}

/// Native graphic with a required, visible summary for assistive technology.
/// The host receives the attachment only when returning a render. Local
/// `into_nodes` inspection shows the text fallback.
pub fn visual(summary: impl Into<String>, graphic: Graphic) -> Element {
    let mut node = text(summary);
    node.graphic = Some(Box::new(Attachment {
        data: graphic,
        send: |index, data| {
            crate::bindings::wisp::visual::host::attach(index, data)
                .map_err(|error| crate::Error::host("visual.attach", error).to_string())
        },
    }));
    node
}

/// A node's kind as Wisp's errors name it: a rows node by its form.
fn kind_name(kind: &Kind) -> &'static str {
    match kind {
        Kind::EditorForm(_) => "form",
        Kind::Field(_) => "field",
        Kind::Tabs(_) => "tabs",
        Kind::Stack => "stack",
        Kind::Row => "row",
        Kind::Split => "split",
        Kind::Separator => "separator",
        Kind::Toolbar => "toolbar",
        Kind::Button(_) => "button",
        Kind::Toggle(_) => "toggle",
        Kind::TextField(_) => "text-field",
        Kind::Rows(rows) => match rows.form {
            Form::List => "list",
            Form::Table => "table",
            Form::Tree => "tree",
        },
        Kind::Text(_) => "text",
        Kind::Markdown(_) => "markdown",
        Kind::Badge(_) => "badge",
        Kind::Callout(_) => "callout",
        Kind::Log(_) => "log",
        Kind::Sparkline(_) => "sparkline",
    }
}

/// A group of labelled controls. The plugin owns its draft. Handle
/// changes before submitting it and discard the draft on cancellation.
pub fn form(
    id: impl Into<String>,
    submit: impl Into<String>,
    cancel: impl Into<String>,
    children: impl IntoIterator<Item = Element>,
) -> Element {
    Element::container(
        Kind::EditorForm(FormActions {
            submit: submit.into(),
            cancel: cancel.into(),
            busy: false,
        }),
        children,
    )
    .id(id)
}

fn field(id: impl Into<String>, label: impl Into<String>, input: Input) -> Element {
    Element::with_id(
        id,
        Kind::Field(Field {
            label: label.into(),
            description: None,
            problem: None,
            enabled: true,
            input,
        }),
    )
}

/// A single-line form field. Edits arrive as changes with the field ID.
pub fn input(id: impl Into<String>, label: impl Into<String>, value: impl Into<String>) -> Element {
    field(
        id,
        label,
        Input::Text(TextField {
            placeholder: String::new(),
            value: value.into(),
        }),
    )
}

/// A labelled checkbox. Its event carries the new state.
pub fn checkbox(id: impl Into<String>, label: impl Into<String>, checked: bool) -> Element {
    field(id, label, Input::Checkbox(checked))
}

impl Choice {
    /// A stable option ID and its display label.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
        }
    }
}

/// A tab strip. The guest renders the selected body separately and receives
/// `ViewEvent::Changed` with the new choice ID.
pub fn tabs(
    id: impl Into<String>,
    items: impl IntoIterator<Item = Choice>,
    selected: impl Into<String>,
) -> Element {
    Element::with_id(
        id,
        Kind::Tabs(Choices {
            items: items.into_iter().collect(),
            selected: Some(selected.into()),
        }),
    )
}

/// A single choice. Its change event carries the option ID.
pub fn dropdown(
    id: impl Into<String>,
    label: impl Into<String>,
    items: impl IntoIterator<Item = Choice>,
    selected: Option<&str>,
) -> Element {
    field(
        id,
        label,
        Input::Dropdown(Choices {
            items: items.into_iter().collect(),
            selected: selected.map(str::to_owned),
        }),
    )
}

/// Draws nothing, and leaves no node: for a part of a render that's
/// sometimes absent, and the render of a view with nothing to show.
///
/// ```
/// use wisp_sdk::view;
///
/// let running = false;
/// let render = view::stack([
///     view::text("web-1"),
///     if running { view::badge("running") } else { view::nothing() },
/// ]);
/// assert_eq!(render.into_nodes().unwrap().len(), 2);
/// assert!(view::nothing().into_nodes().unwrap().is_empty());
/// ```
pub fn nothing() -> Element {
    Element {
        id: None,
        kind: None,
        children: Vec::new(),
        misused: None,
        graphic: None,
    }
}

/// Children top to bottom.
pub fn stack(children: impl IntoIterator<Item = Element>) -> Element {
    Element::container(Kind::Stack, children)
}

/// Children side by side.
pub fn row(children: impl IntoIterator<Item = Element>) -> Element {
    Element::container(Kind::Row, children)
}

/// Two panes side by side, stacked when the view is narrower than 480 px,
/// with a divider the user drags, which Wisp keeps by `id`.
///
/// ```
/// use wisp_sdk::view;
///
/// let details = view::split(
///     "main",
///     view::table("list", "containers"),
///     view::markdown("# web-1\nUp 3 hours"),
/// );
/// assert_eq!(details.into_nodes().unwrap().len(), 3);
/// ```
pub fn split(id: impl Into<String>, first: Element, second: Element) -> Element {
    Element::with_id(id, Kind::Split).children([first, second])
}

/// A line between what's before and after it, in a layout or a toolbar.
pub fn separator() -> Element {
    Element::new(Kind::Separator)
}

/// A bar of [`button`]s, [`toggle`]s, [`text_field`]s and [`separator`]s.
pub fn toolbar(children: impl IntoIterator<Item = Element>) -> Element {
    Element::container(Kind::Toolbar, children)
}

/// A button titled `title`, in a toolbar or a callout. Clicking it sends
/// [`ViewEvent::Clicked`] with `id`. Set its icon, tooltip, tone and
/// whether it's enabled with the setters.
///
/// ```
/// use wisp_sdk::view::{self, Tone};
///
/// let remove = view::button("remove", "Remove…")
///     .icon("trash")
///     .tooltip("Remove the selected container")
///     .tone(Tone::Danger)
///     .enabled(false);
/// # remove.into_nodes().unwrap();
/// ```
pub fn button(id: impl Into<String>, title: impl Into<String>) -> Element {
    Element::with_id(
        id,
        Kind::Button(Button {
            title: title.into(),
            icon: None,
            tooltip: None,
            tone: Tone::Default,
            enabled: true,
        }),
    )
}

/// A button that stays on or off, in a toolbar. Clicking it sends
/// [`ViewEvent::Toggled`] with `id` and the new state, and the next render
/// says which it is.
pub fn toggle(id: impl Into<String>, title: impl Into<String>, on: bool) -> Element {
    Element::with_id(
        id,
        Kind::Toggle(Toggle {
            title: title.into(),
            icon: None,
            on,
        }),
    )
}

/// A one-line field in a toolbar, named by `placeholder`. Typing sends
/// [`ViewEvent::Changed`], at most one per 150 ms, and Enter sends
/// [`ViewEvent::Submitted`]. Set its text with [`Element::value`].
pub fn text_field(id: impl Into<String>, placeholder: impl Into<String>) -> Element {
    Element::with_id(
        id,
        Kind::TextField(TextField {
            placeholder: placeholder.into(),
            value: String::new(),
        }),
    )
}

fn rows_node(id: impl Into<String>, source: impl Into<String>, form: Form) -> Element {
    Element::with_id(
        id,
        Kind::Rows(Rows {
            form,
            source: source.into(),
            columns: Vec::new(),
            selection: SelectionMode::One,
            actions: Vec::new(),
            empty: None,
        }),
    )
}

/// Rows of `source`, one line each, without headings. Wisp asks
/// [`Plugin::rows`](crate::Plugin::rows) for them a page at a time. Set
/// columns, selection, actions and the empty text with the setters.
pub fn list(id: impl Into<String>, source: impl Into<String>) -> Element {
    rows_node(id, source, Form::List)
}

/// Rows of `source` under column headings.
///
/// ```
/// use wisp_sdk::view::{self, Column, RowAction};
///
/// let containers = view::table("list", "containers")
///     .columns([Column::new("Name").width(200), Column::new("CPU").end()])
///     .actions([RowAction::new("stop", "Stop").icon("square").inline()])
///     .empty("No containers.");
/// # containers.into_nodes().unwrap();
/// ```
pub fn table(id: impl Into<String>, source: impl Into<String>) -> Element {
    rows_node(id, source, Form::Table)
}

/// Rows of `source` with children the user opens and closes, under column
/// headings when it has columns. Wisp asks for a row's children with its
/// id as the request's `parent`.
pub fn tree(id: impl Into<String>, source: impl Into<String>) -> Element {
    rows_node(id, source, Form::Tree)
}

/// A line or paragraph, in the text color. Set its tone, or the monospace
/// font with [`Element::mono`].
pub fn text(text: impl Into<String>) -> Element {
    Element::new(Kind::Text(Text {
        text: text.into(),
        tone: Tone::Default,
        mono: false,
    }))
}

/// Markdown, at most 256 KiB. Links to a file in the project open it, and
/// `http` and `https` links open in the browser when clicked.
pub fn markdown(markdown: impl Into<String>) -> Element {
    Element::new(Kind::Markdown(markdown.into()))
}

/// Short text, at most 32 characters, in its tone's color: a state such as
/// "running".
pub fn badge(text: impl Into<String>) -> Element {
    Element::new(Kind::Badge(Badge {
        text: text.into(),
        tone: Tone::Default,
    }))
}

/// A box with a title and text, whose children are buttons: an empty state
/// or an error in place. A `Danger` one is announced as an alert.
///
/// ```
/// use wisp_sdk::view::{self, Tone};
///
/// let down = view::callout("Docker isn't running.", "Start it, then retry.")
///     .tone(Tone::Danger)
///     .children([view::button("retry", "Retry")]);
/// assert_eq!(down.into_nodes().unwrap().len(), 2);
/// ```
pub fn callout(title: impl Into<String>, text: impl Into<String>) -> Element {
    Element::new(Kind::Callout(Callout {
        tone: Tone::Default,
        title: title.into(),
        text: text.into(),
    }))
}

/// Shows a [`Log`] stream, with Wisp's Follow, Find and Clear strip.
pub fn log(id: impl Into<String>, log: &Log) -> Element {
    Element::with_id(id, Kind::Log(log.id))
}

/// A trend line 48 px high with `label` beside it, which also names it for
/// screen readers: at most 240 finite values, oldest first, scaled to the
/// largest unless [`Element::max`] says otherwise.
pub fn sparkline(values: impl IntoIterator<Item = f64>, label: impl Into<String>) -> Element {
    Element::new(Kind::Sparkline(Sparkline::new(values, label)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(start: u32, count: u32) -> RowsRequest {
        RowsRequest {
            view: View::single("v"),
            source: "s".into(),
            parent: None,
            start,
            count,
        }
    }

    /// One line per node: its index, parent and kind.
    fn shape(element: Element) -> Vec<String> {
        element
            .into_nodes()
            .unwrap()
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let parent = node.parent.map_or("-".to_owned(), |p| p.to_string());
                let id = node
                    .id
                    .as_deref()
                    .map_or(String::new(), |id| format!(" #{id}"));
                format!("{i}<{parent} {}{id}", kind_name(&node.kind))
            })
            .collect()
    }

    #[test]
    fn visuals_follow_flattened_text_indexes_and_propagate_errors() {
        let picture = || {
            visual(
                "red",
                Graphic::Image(Raster {
                    width: 1,
                    height: 1,
                    rgba: vec![255, 0, 0, 255],
                }),
            )
        };
        assert!(picture().tone(Tone::Muted).into_nodes().is_err());
        assert!(
            picture()
                .mono()
                .into_nodes()
                .unwrap_err()
                .contains("`visual`")
        );
        let mut attached = Vec::new();
        let nodes = stack([text("intro"), nothing(), stack([picture(), picture()])])
            .flatten(|index, _| {
                attached.push(index);
                Ok(())
            })
            .unwrap();
        assert_eq!(attached, [3, 4]);
        assert!(matches!(&nodes[3].kind,Kind::Text(t) if t.text=="red"));
        assert_eq!(
            picture()
                .flatten(|_, _| Err("too large".into()))
                .unwrap_err(),
            "too large"
        );
    }

    #[test]
    fn trees_flatten_in_pre_order_with_parent_indexes() {
        let render = stack([
            toolbar([
                button("refresh", "Refresh").icon("refresh-cw"),
                separator(),
                toggle("all", "All", true),
                text_field("filter", "Filter").value("web"),
            ]),
            split(
                "main",
                tree("list", "containers").columns([Column::new("Name")]),
                stack([text("web-1").mono(), badge("running").tone(Tone::Success)]),
            ),
            callout("Docker isn't running.", "Start it.").children([button("retry", "Retry")]),
        ]);
        assert_eq!(
            shape(render),
            [
                "0<- stack",
                "1<0 toolbar",
                "2<1 button #refresh",
                "3<1 separator",
                "4<1 toggle #all",
                "5<1 text-field #filter",
                "6<0 split #main",
                "7<6 tree #list",
                "8<6 stack",
                "9<8 text",
                "10<8 badge",
                "11<0 callout",
                "12<11 button #retry",
            ]
        );
    }

    #[test]
    fn constructors_fill_every_field_and_setters_change_them() {
        let nodes = stack([
            button("b", "B")
                .icon("x")
                .tooltip("t")
                .tone(Tone::Danger)
                .enabled(false),
            list("l", "src")
                .selection(SelectionMode::None)
                .actions([RowAction::new("a", "A").icon("x").inline()])
                .empty("None."),
            sparkline([1.0, 2.0], "CPU").max(100.0).tone(Tone::Info),
            markdown("# Hi"),
            log("log", &Log { id: 7 }),
            row([separator()]).id("r"),
        ])
        .into_nodes()
        .unwrap();
        assert_eq!(
            nodes[1].kind,
            Kind::Button(Button {
                title: "B".into(),
                icon: Some("x".into()),
                tooltip: Some("t".into()),
                tone: Tone::Danger,
                enabled: false,
            })
        );
        let Kind::Rows(rows) = &nodes[2].kind else {
            panic!("a rows node: {:?}", nodes[2]);
        };
        assert_eq!(
            (rows.form, rows.selection, rows.empty.as_deref()),
            (Form::List, SelectionMode::None, Some("None."))
        );
        assert_eq!(rows.actions.len(), 1);
        assert_eq!(
            nodes[3].kind,
            Kind::Sparkline(Sparkline {
                values: vec![1.0, 2.0],
                max: Some(100.0),
                tone: Tone::Info,
                label: "CPU".into(),
            })
        );
        assert_eq!(nodes[5].kind, Kind::Log(7));
        assert_eq!(nodes[6].id.as_deref(), Some("r"));
        // Rows nodes select one row unless told otherwise.
        let Kind::Rows(rows) = &table("t", "s").into_nodes().unwrap()[0].kind else {
            unreachable!()
        };
        assert_eq!(rows.selection, SelectionMode::One);
    }

    #[test]
    fn a_setter_the_kind_doesnt_take_fails_the_render_naming_the_node() {
        let cases = [
            (
                stack([badge("x").max(3.0)]),
                "node 1 (`badge`) was given `max`, which only sparklines take",
            ),
            (
                stack([text("a"), stack([tree("t", "s").value("v")])]),
                "node 3 (`tree`) was given `value`, which only text fields take",
            ),
            (
                separator().tone(Tone::Muted).icon("x"),
                "node 0 (`separator`) was given `tone`, which only buttons, texts, badges, \
                 callouts and sparklines take",
            ),
            (
                stack([text("a").columns([])]),
                "node 1 (`text`) was given `columns`, which only lists, tables and trees take",
            ),
        ];
        for (element, error) in cases {
            assert_eq!(element.into_nodes().unwrap_err(), error);
        }
    }

    #[test]
    fn nothing_leaves_no_node_anywhere() {
        assert!(nothing().into_nodes().unwrap().is_empty());
        assert_eq!(
            shape(stack([nothing(), text("a"), row([nothing(), badge("b")])])),
            ["0<- stack", "1<0 text", "2<0 row", "3<2 badge"]
        );
    }

    #[test]
    fn pages_cut_from_a_slice_stay_inside_it() {
        let rows: Vec<Row> = (0..7).map(|i| Row::new(format!("r{i}"), ["x"])).collect();
        let ids = |page: Page| page.rows.into_iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(
            ids(Page::from_slice(&rows, &request(0, 3))),
            ["r0", "r1", "r2"]
        );
        assert_eq!(ids(Page::from_slice(&rows, &request(5, 50))), ["r5", "r6"]);
        assert!(ids(Page::from_slice(&rows, &request(9, 50))).is_empty());
        assert!(ids(Page::from_slice(&rows, &request(3, u32::MAX))).len() == 4);
        assert_eq!(Page::from_slice(&rows, &request(9, 1)).total, 7);
        assert_eq!(Page::empty(), Page::new(0, Vec::new()));
    }

    #[test]
    fn rows_and_cells_build_the_records_the_host_takes() {
        let row = Row::new(
            "web-1",
            [
                Cell::text("web-1")
                    .icon("container")
                    .tone(Tone::Muted)
                    .tooltip("wisp-kit-web-1"),
                Cell::badge("running")
                    .tone(Tone::Success)
                    .icon("ignored")
                    .tooltip("ignored"),
                Sparkline::new([0.5], "CPU 0.5%").max(100.0).into(),
                "plain".into(),
            ],
        )
        .item_kind("container")
        .expanded()
        .busy(true)
        .actions(["stop"]);
        assert_eq!(
            row,
            Row {
                id: "web-1".into(),
                cells: vec![
                    Cell::Text(TextCell {
                        text: "web-1".into(),
                        tone: Tone::Muted,
                        icon: Some("container".into()),
                        tooltip: Some("wisp-kit-web-1".into()),
                    }),
                    Cell::Badge(Badge {
                        text: "running".into(),
                        tone: Tone::Success,
                    }),
                    Cell::Sparkline(Sparkline {
                        values: vec![0.5],
                        max: Some(100.0),
                        tone: Tone::Default,
                        label: "CPU 0.5%".into(),
                    }),
                    Cell::text("plain"),
                ],
                item_kind: Some("container".into()),
                children: true,
                expanded: true,
                busy: true,
                actions: vec!["stop".into()],
            }
        );
        assert!(Row::new("g", ["G"]).expandable().children);
        assert_eq!(Cell::text("a").tooltip(""), Cell::text("a"));
    }
}
