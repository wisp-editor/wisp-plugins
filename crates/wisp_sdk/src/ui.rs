//! Talking to the user (`wisp:ui`): notices, status items, quick picks, text
//! input, confirmations, and opening places. Needs no capability.
//!
//! Calls that ask the user return at once with a handle; the answer comes
//! later, so await it in a task:
//!
//! ```no_run
//! use wisp_sdk::ui::{self, PickItem, PickOptions};
//!
//! wisp_sdk::spawn(async {
//!     let modes = [PickItem::new("On demand"), PickItem::new("Watch")];
//!     let chosen = ui::quick_pick(&modes, &PickOptions::new().title("Run mode")).await;
//!     if let Some(&[index]) = chosen.as_deref() {
//!         ui::info(format!("Running {}", modes[index].label));
//!     }
//!     Ok(())
//! });
//! ```

use std::{
    collections::VecDeque,
    future::Future,
    path::Path,
    pin::Pin,
    task::{Context, Poll},
};

use crate::{
    Error, Location, Result,
    bindings::wisp::ui::host,
    executor::{self, Guard, Route, Shared},
    host::inside_wisp,
};

pub use host::{
    ConfirmId, ConfirmOptions, InputId, InputOptions, Level, NotificationId, PickId, PickItem,
    PickOptions, StatusItem,
};

/// Shows a notice with `message` and a button for each of `actions`, such
/// as `&["Open Log", "Retry"]`. Await clicks with [`Notice::action`]. Keep
/// notices for what the user must know; routine progress belongs in the log
/// or a status item.
///
/// ```no_run
/// use wisp_sdk::ui::{self, Level};
///
/// wisp_sdk::spawn(async {
///     let mut notice = ui::notify(Level::Error, "Jest couldn't start", &["Open Log"]);
///     if notice.action().await == "Open Log" {
///         // ...
///     }
///     Ok(())
/// });
/// ```
pub fn notify(level: Level, message: impl AsRef<str>, actions: &[&str]) -> Notice {
    inside_wisp("ui.notify");
    let actions: Vec<String> = actions.iter().map(|&a| a.to_owned()).collect();
    let id = host::notify(level, message.as_ref(), &actions);
    Notice::attached(id, !actions.is_empty())
}

/// Shows an information notice without buttons.
///
/// ```no_run
/// wisp_sdk::ui::info("Hello from the plugin");
/// ```
pub fn info(message: impl AsRef<str>) -> Notice {
    notify(Level::Info, message, &[])
}

/// Shows a warning notice without buttons.
pub fn warning(message: impl AsRef<str>) -> Notice {
    notify(Level::Warning, message, &[])
}

/// Shows an error notice without buttons.
pub fn error(message: impl AsRef<str>) -> Notice {
    notify(Level::Error, message, &[])
}

/// A notice from [`notify`]. While it lives it takes its button clicks;
/// once dropped or detached they go to
/// [`Plugin::notification_action`](crate::Plugin::notification_action).
/// Dropping it doesn't hide the notice.
pub struct Notice {
    id: NotificationId,
    clicks: Shared<VecDeque<String>>,
    guard: Option<Guard>,
}

impl Notice {
    pub(crate) fn attached(id: NotificationId, has_actions: bool) -> Self {
        let clicks = Shared::new(VecDeque::new());
        // A notice without buttons gets no clicks to route.
        let guard = has_actions.then(|| executor::register(Route::Notice(id), &clicks));
        Self { id, clicks, guard }
    }

    /// The notice's id.
    pub fn id(&self) -> NotificationId {
        self.id
    }

    /// Waits for the next click and returns the button's text. Never ends
    /// for a notice without buttons, or one the user closes.
    pub async fn action(&mut self) -> String {
        self.clicks.wait(|clicks| clicks.pop_front()).await
    }

    /// Lets go of the notice: its clicks go to
    /// [`Plugin::notification_action`](crate::Plugin::notification_action).
    /// Returns its id.
    pub fn detach(mut self) -> NotificationId {
        if let Some(guard) = &mut self.guard {
            guard.detach();
        }
        self.id
    }
}

impl StatusItem {
    /// A status item showing `text`, without a tooltip or a command.
    ///
    /// ```
    /// use wisp_sdk::ui::StatusItem;
    ///
    /// let item = StatusItem::new("Jest: 12 passed")
    ///     .tooltip("Last run 2 s ago")
    ///     .command("jest.show-output");
    /// assert_eq!(item.command.as_deref(), Some("jest.show-output"));
    /// ```
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tooltip: None,
            command: None,
        }
    }

    /// Text shown on hover.
    pub fn tooltip(mut self, tooltip: impl Into<String>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    /// A command from `[[commands]]` that a click runs.
    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }
}

/// Write plain text (up to 64 KiB) to the clipboard during a user gesture.
pub fn write_clipboard(text: &str) -> Result<()> {
    inside_wisp("ui.write-clipboard");
    host::write_clipboard(text).map_err(|e| Error::host("ui.write-clipboard", e))
}

/// Open an HTTP(S) URL without embedded credentials during a user gesture.
pub fn open_browser(url: &str) -> Result<()> {
    inside_wisp("ui.open-browser");
    host::open_browser(url).map_err(|e| Error::host("ui.open-browser", e))
}

/// Ask for one existing file. The returned path grants no additional
/// access to a guest. A dismissal or non-UTF-8 path resolves to `None`.
pub fn pick_file() -> Result<InputBox> {
    pick_path(false)
}

/// Ask for one directory. Wisp returns only the path, as for [`pick_file`].
pub fn pick_folder() -> Result<InputBox> {
    pick_path(true)
}

fn pick_path(directory: bool) -> Result<InputBox> {
    inside_wisp("ui.pick-path");
    host::pick_path(directory)
        .map(InputBox::attached)
        .map_err(|e| Error::host("ui.pick-path", e))
}

/// Window-scoped progress with a declared cancellation command. Keep
/// the handle until work ends. Use a distinct ID per live operation.
#[must_use = "dropping the handle removes the status item"]
pub struct Progress {
    id: String,
    cancel: String,
}

impl Progress {
    /// Show progress in the status line. Clicking runs `cancel`.
    pub fn start(id: &str, text: &str, cancel: &str) -> Result<Self> {
        Self::show(id, text, cancel)?;
        Ok(Self {
            id: id.into(),
            cancel: cancel.into(),
        })
    }

    /// Replace the progress text, keeping its cancellation command.
    pub fn update(&self, text: &str) -> Result<()> {
        Self::show(&self.id, text, &self.cancel)
    }

    fn show(id: &str, text: &str, cancel: &str) -> Result<()> {
        set_status(
            id,
            &StatusItem::new(text)
                .command(cancel)
                .tooltip("Click to cancel"),
        )
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        clear_status(&self.id);
    }
}

/// Shows or replaces the status item the plugin calls `id` in the
/// window's status line. Fails with
/// [`ErrorKind::InvalidArgument`](crate::ErrorKind) for a command the
/// plugin didn't declare.
pub fn set_status(id: &str, item: &StatusItem) -> Result<()> {
    inside_wisp("ui.set-status");
    host::set_status(id, item).map_err(|e| Error::host("ui.set-status", e))
}

/// Removes the status item `id`. Removing one that isn't shown does
/// nothing.
pub fn clear_status(id: &str) {
    inside_wisp("ui.clear-status");
    host::clear_status(id);
}

impl PickItem {
    /// A choice showing `label`, without a description, not chosen.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            description: None,
            picked: false,
        }
    }

    /// Dimmed text beside the label.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Starts chosen, when the pick allows many. In a pick of one, the
    /// first item picked is the one selected when the pick opens, as the
    /// current setting, so Enter alone keeps it.
    pub fn picked(mut self, picked: bool) -> Self {
        self.picked = picked;
        self
    }
}

impl PickOptions {
    /// A pick of one item, without a title or placeholder.
    ///
    /// ```
    /// use wisp_sdk::ui::PickOptions;
    ///
    /// let options = PickOptions::new().title("Projects").placeholder("Filter").many();
    /// assert!(options.many);
    /// ```
    pub fn new() -> Self {
        Self {
            title: None,
            placeholder: None,
            many: false,
        }
    }

    /// Shown above the list.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Shown in the empty filter field.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// Lets the user choose several items.
    pub fn many(mut self) -> Self {
        self.many = true;
        self
    }
}

impl Default for PickOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Shows a filterable list of `items` and answers with the positions in
/// `items` of what the user chose, or `None` if they dismissed it.
pub fn quick_pick(items: &[PickItem], options: &PickOptions) -> Pick {
    inside_wisp("ui.quick-pick");
    Pick::attached(host::quick_pick(items, options))
}

/// The answer to a [`quick_pick`]: positions in its items, starting at 0,
/// or `None` if dismissed. If dropped unanswered, the answer goes to
/// [`Plugin::quick_pick_answered`](crate::Plugin::quick_pick_answered).
#[must_use = "a Pick's answer arrives only when awaited"]
pub struct Pick {
    id: PickId,
    answer: Shared<Option<Option<Vec<u32>>>>,
    _guard: Guard,
}

impl Pick {
    pub(crate) fn attached(id: PickId) -> Self {
        let answer = Shared::new(None);
        let guard = executor::register(Route::Pick(id), &answer);
        Self {
            id,
            answer,
            _guard: guard,
        }
    }

    /// The pick's id.
    pub fn id(&self) -> PickId {
        self.id
    }
}

impl Future for Pick {
    type Output = Option<Vec<usize>>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.answer.poll(cx, |answer| {
            answer
                .take()
                .map(|chosen| chosen.map(|c| c.into_iter().map(|i| i as usize).collect()))
        })
    }
}

impl InputOptions {
    /// An empty input box without a title or placeholder.
    ///
    /// ```
    /// use wisp_sdk::ui::InputOptions;
    ///
    /// let options = InputOptions::new().title("Test name pattern").value("adds");
    /// assert_eq!(options.value, "adds");
    /// ```
    pub fn new() -> Self {
        Self {
            title: None,
            placeholder: None,
            value: String::new(),
        }
    }

    /// Shown above the field.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Shown in the empty field.
    pub fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    /// The text the field starts with.
    pub fn value(mut self, value: impl Into<String>) -> Self {
        self.value = value.into();
        self
    }
}

impl Default for InputOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Asks the user for a line of text, and answers with it, or `None` if
/// they dismissed the box.
///
/// ```no_run
/// use wisp_sdk::ui::{self, InputOptions};
///
/// wisp_sdk::spawn(async {
///     if let Some(pattern) = ui::input(&InputOptions::new().title("Test name pattern")).await {
///         wisp_sdk::info!("filtering by {pattern}");
///     }
///     Ok(())
/// });
/// ```
pub fn input(options: &InputOptions) -> InputBox {
    inside_wisp("ui.input");
    InputBox::attached(host::input(options))
}

/// The answer to an [`input`]. If dropped unanswered, the answer goes to
/// [`Plugin::input_answered`](crate::Plugin::input_answered).
#[must_use = "an InputBox's answer arrives only when awaited"]
pub struct InputBox {
    id: InputId,
    answer: Shared<Option<Option<String>>>,
    _guard: Guard,
}

impl InputBox {
    pub(crate) fn attached(id: InputId) -> Self {
        let answer = Shared::new(None);
        let guard = executor::register(Route::Input(id), &answer);
        Self {
            id,
            answer,
            _guard: guard,
        }
    }

    /// The input box's id.
    pub fn id(&self) -> InputId {
        self.id
    }
}

impl Future for InputBox {
    type Output = Option<String>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        self.answer.poll(cx, Option::take)
    }
}

impl ConfirmOptions {
    /// A confirmation titled `title`, such as "Remove web-1?", saying what
    /// happens in `message`, with a button reading `confirm`, such as
    /// "Remove", beside Cancel. All three are plain text, not Markdown.
    ///
    /// ```
    /// use wisp_sdk::ui::ConfirmOptions;
    ///
    /// let options = ConfirmOptions::new(
    ///     "Remove web-1?",
    ///     "The container and its writable layer are deleted.",
    ///     "Remove",
    /// )
    /// .destructive();
    /// assert!(options.destructive);
    /// ```
    pub fn new(
        title: impl Into<String>,
        message: impl Into<String>,
        confirm: impl Into<String>,
    ) -> Self {
        Self {
            title: title.into(),
            message: message.into(),
            confirm: confirm.into(),
            destructive: false,
        }
    }

    /// Marks what can't be undone: the button reads as dangerous, and
    /// Cancel has the keyboard.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }
}

/// Asks the user to confirm something in a dialog over the window, and
/// answers true when they press the confirming button. Escape, Cancel and
/// closing the window answer false. Fails with
/// [`ErrorKind::InvalidArgument`](crate::ErrorKind) while another of the
/// plugin's confirmations is open.
///
/// ```no_run
/// use wisp_sdk::ui::{self, ConfirmOptions};
///
/// # fn remove() -> wisp_sdk::Result<()> {
/// let asked = ui::confirm(
///     &ConfirmOptions::new("Remove web-1?", "It can't be undone.", "Remove").destructive(),
/// )?;
/// wisp_sdk::spawn(async move {
///     if asked.await {
///         wisp_sdk::info!("removing web-1");
///     }
///     Ok(())
/// });
/// # Ok(())
/// # }
/// ```
pub fn confirm(options: &ConfirmOptions) -> Result<Confirm> {
    inside_wisp("ui.confirm");
    let id = host::confirm(options).map_err(|e| Error::host("ui.confirm", e))?;
    Ok(Confirm::attached(id))
}

/// The answer to a [`confirm`]: true when the user confirmed. If dropped
/// unanswered, the answer goes to
/// [`Plugin::confirm_answered`](crate::Plugin::confirm_answered).
#[must_use = "a Confirm's answer arrives only when awaited"]
pub struct Confirm {
    id: ConfirmId,
    answer: Shared<Option<bool>>,
    _guard: Guard,
}

impl Confirm {
    pub(crate) fn attached(id: ConfirmId) -> Self {
        let answer = Shared::new(None);
        let guard = executor::register(Route::Confirm(id), &answer);
        Self {
            id,
            answer,
            _guard: guard,
        }
    }

    /// The confirmation's id.
    pub fn id(&self) -> ConfirmId {
        self.id
    }
}

impl Future for Confirm {
    type Output = bool;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<bool> {
        self.answer.poll(cx, Option::take)
    }
}

/// Opens a file in an editor, at the range if the location has one. Fails
/// with [`ErrorKind::NotFound`](crate::ErrorKind) when the file doesn't
/// exist.
pub fn open(location: &Location) -> Result<()> {
    inside_wisp("ui.open");
    host::open(location).map_err(|e| Error::host("ui.open", e))
}

/// Opens the file at `path` in an editor.
pub fn open_file(path: impl AsRef<Path>) -> Result<()> {
    open(&Location::file(path))
}

/// Opens the Testing tool and selects the item with this id. Fails with
/// [`ErrorKind::NotFound`](crate::ErrorKind) for an item the plugin hasn't
/// sent.
pub fn reveal_test(item: &str) -> Result<()> {
    inside_wisp("ui.reveal-test");
    host::reveal_test(item).map_err(|e| Error::host("ui.reveal-test", e))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::executor::{deliver, run_until_stalled, spawn};

    #[test]
    fn a_pick_resolves_with_positions() {
        let answer = Rc::new(RefCell::new(None));
        let slot = answer.clone();
        let pick = Pick::attached(6);
        spawn(async move {
            *slot.borrow_mut() = Some(pick.await);
            Ok(())
        });
        run_until_stalled();
        assert!(answer.borrow().is_none());
        assert!(deliver::<Option<Option<Vec<u32>>>>(Route::Pick(6), |a| {
            *a = Some(Some(vec![0, 2]))
        }));
        run_until_stalled();
        assert_eq!(*answer.borrow(), Some(Some(vec![0, 2])));
    }

    #[test]
    fn a_dismissed_input_resolves_with_none() {
        let answer = Rc::new(RefCell::new(Some(Some(String::new()))));
        let slot = answer.clone();
        let input = InputBox::attached(1);
        spawn(async move {
            *slot.borrow_mut() = Some(input.await);
            Ok(())
        });
        run_until_stalled();
        deliver::<Option<Option<String>>>(Route::Input(1), |a| *a = Some(None));
        run_until_stalled();
        assert_eq!(*answer.borrow(), Some(None));
    }

    #[test]
    fn notices_take_clicks_only_with_buttons() {
        let mut notice = Notice::attached(3, true);
        let clicks = Rc::new(RefCell::new(Vec::new()));
        let out = clicks.clone();
        spawn(async move {
            loop {
                let action = notice.action().await;
                out.borrow_mut().push(action);
            }
        });
        run_until_stalled();
        deliver::<VecDeque<String>>(Route::Notice(3), |c| c.push_back("Retry".into()));
        run_until_stalled();
        assert_eq!(*clicks.borrow(), ["Retry"]);
        let _plain = Notice::attached(4, false);
        assert!(!deliver::<VecDeque<String>>(Route::Notice(4), |_| {}));
    }

    #[test]
    fn a_confirm_resolves_with_the_answer() {
        let answer = Rc::new(RefCell::new(None));
        let slot = answer.clone();
        let asked = Confirm::attached(9);
        assert_eq!(asked.id(), 9);
        spawn(async move {
            *slot.borrow_mut() = Some(asked.await);
            Ok(())
        });
        run_until_stalled();
        assert!(answer.borrow().is_none());
        // Another confirmation's answer isn't this one's.
        assert!(!deliver::<Option<bool>>(Route::Confirm(8), |a| *a = Some(true)));
        assert!(deliver::<Option<bool>>(Route::Confirm(9), |a| *a = Some(true)));
        run_until_stalled();
        assert_eq!(*answer.borrow(), Some(true));
        assert!(!deliver::<Option<bool>>(Route::Confirm(9), |_| {}));
    }
}
