//! The [`Plugin`] trait, and the shim that implements the world's exports
//! on top of it.

use std::{any::Any, cell::RefCell, collections::VecDeque, future::Future, marker::PhantomData};

use serde_json::Value;

use crate::{
    Activation, ActivationReason, Error, Result,
    bindings::{
        exports::wisp::{
            commands::events as commands, debug::events as debug, language::hooks,
            plugin::lifecycle, process::events as process, runtime::events as runtime,
            settings::events as settings, terminal::events as terminal, testing::events as testing,
            ui::events as ui, view::events as view, workspace::events as workspace,
        },
        wisp::language::types::{Declared, HookAnswer, HookRequest},
    },
    commands::Invocation,
    debug::SessionId,
    executor::{self, Route},
    language::{HookContext, RequestId, ServerCommand},
    process::{ExitStatus, Pipe, ProcessEvent, ProcessId, ProcessState},
    runtime::{Level, TimerId},
    terminal::{TerminalEvent, TerminalId, TerminalState},
    testing::{ItemId, RunId, RunRequest},
    ui::{ConfirmId, InputId, NotificationId, PickId},
    view::{Element, Node, Page, RowsRequest, View, ViewEvent},
    workspace::{Editor, FileChange, WatchId},
};

/// A Wisp plugin: its state, built by [`Plugin::activate`], and a handler
/// for each event, all but `activate` optional.
///
/// Wisp calls handlers one at a time, in order, and each must return soon:
/// a call that runs about 5 s of wasm is stopped. Long work goes in a task
/// ([`spawn`](crate::spawn)) that waits on processes, timers or the user.
/// A handler's error is logged with the handler's name, and the plugin
/// goes on.
///
/// Events for an id a handle holds go to the handle instead: a
/// [`Process`](crate::process::Process) takes its output and exit, a
/// [`Sleep`](crate::runtime::Sleep) its timer, a
/// [`Pick`](crate::ui::Pick) its answer. The handlers here get events for
/// ids nobody holds, such as a detached process.
///
/// ```no_run
/// use wisp_sdk::{Activation, Plugin, Result, commands::Invocation, ui};
///
/// struct Hello {
///     greeted: u32,
/// }
///
/// impl Plugin for Hello {
///     fn activate(_activation: Activation) -> Result<Self> {
///         Ok(Hello { greeted: 0 })
///     }
///
///     fn command(&mut self, command: &str, _invocation: Invocation) -> Result<()> {
///         match command {
///             "hello.greet" => {
///                 self.greeted += 1;
///                 ui::info(format!("Hello, {} times", self.greeted));
///                 Ok(())
///             }
///             _ => Err(format!("unknown command `{command}`").into()),
///         }
///     }
/// }
///
/// wisp_sdk::export!(Hello);
/// ```
///
/// The language server hooks ([`Plugin::server_root`] and the three after
/// it) are `async` and take no `self`, since a hook may wait on a process
/// or a file while other events reach the plugin: they reach its state
/// with [`with_plugin`]. See [`language`](crate::language).
#[allow(unused_variables)]
// Plugins run on one thread, so no hook's future needs to be `Send`.
#[allow(async_fn_in_trait)]
pub trait Plugin: Sized + 'static {
    /// Starts the plugin and builds its state: read settings, publish the
    /// Testing tree, start watches. An error says the plugin can't work in
    /// this window: Wisp logs it and stops the plugin there without
    /// restarting it. After a crash Wisp starts a fresh instance and calls
    /// this again, with [`Activation::restarts`] counting.
    fn activate(activation: Activation) -> Result<Self>;

    /// Stops the plugin, with about 1 s of wasm to do it. Its processes
    /// stop after this returns, and its tasks and state drop.
    fn deactivate(&mut self) {}

    /// Answer a versioned data query from another approved plugin.
    /// Return a JSON snapshot promptly, without executing caller input.
    fn service_query(&self, _query: crate::interop::Query) -> Result<String> {
        Err("This plugin does not implement that service.".into())
    }

    /// The user ran `command`, an `id` from `[[commands]]`. A command that
    /// starts the plugin arrives right after [`Plugin::activate`]. Without
    /// this handler every command fails with an error naming it.
    fn command(&mut self, command: &str, invocation: Invocation) -> Result<()> {
        Err(Error::msg(format!(
            "no handler for command `{command}`: implement `Plugin::command`"
        )))
    }

    /// Answer from cached state. On the first request, schedule background
    /// work and call `workspace::invalidate_hints` when new data arrives.
    fn inlay_hints(
        &mut self,
        document: &crate::workspace::Snapshot,
    ) -> Result<Vec<crate::workspace::Hint>> {
        Ok(Vec::new())
    }

    /// Called with the same snapshot after `inlay_hints`. Commands must be
    /// declared by this plugin. Keep the targets until this revision expires.
    fn decorations(
        &mut self,
        document: &crate::workspace::Snapshot,
    ) -> Result<Vec<crate::workspace::Decoration>> {
        Ok(Vec::new())
    }

    /// A lens or gutter command from this instance. Recheck external state
    /// before acting on the opaque item.
    fn editor_action(&mut self, action: crate::workspace::EditorAction) -> Result<()> {
        Ok(())
    }

    /// Finish once with the committed revision or an error. Only applies
    /// to writable files this instance opened.
    fn virtual_save(&mut self, request: crate::virtual_fs::SaveRequest) -> Result<()> {
        request.finish(Err("This provider is read-only.".into()))
    }

    /// Stop watching when this editor no longer needs annotations.
    fn hints_closed(&mut self, id: u64) -> Result<()> {
        Ok(())
    }

    /// The window's trust changed. Limited plugins should invalidate
    /// pending work and refresh project controls.
    fn trust_changed(&mut self, trust: crate::workspace::Trust) -> Result<()> {
        Ok(())
    }

    /// Effective settings changed; read them again with
    /// [`settings::get`](crate::settings::get).
    fn settings_changed(&mut self, keys: Vec<String>) -> Result<()> {
        Ok(())
    }

    /// The user saved the file at `path` (absolute, in the project).
    fn document_saved(&mut self, path: String) -> Result<()> {
        Ok(())
    }

    /// An editor's unsaved text for the file at `path` (absolute, in the
    /// project) changed, so [`workspace::query`](crate::workspace::query)
    /// now reads that text instead of the file. Wisp sends it 300 ms after
    /// the last edit, and when an editor closes with its edits discarded,
    /// only to a plugin that has started; it never starts one. A save sends
    /// only [`Plugin::document_saved`].
    fn document_changed(&mut self, path: String) -> Result<()> {
        Ok(())
    }

    /// The keyboard moved to another code editor, or the last one closed.
    fn active_editor_changed(&mut self, editor: Option<Editor>) -> Result<()> {
        Ok(())
    }

    /// Files matching a detached [`Watch`](crate::workspace::Watch)
    /// changed.
    fn files_changed(&mut self, watch: WatchId, changes: Vec<FileChange>) -> Result<()> {
        Ok(())
    }

    /// Collect the covered inventory on directed use. Implement this when the
    /// manifest declares `[testing] collection = true`.
    fn collection_requested(&mut self, collection: u64) -> Result<()> {
        Err("this provider does not implement collection".into())
    }

    /// Cancel the processes and tasks belonging to this collection.
    fn collection_cancelled(&mut self, collection: u64) -> Result<()> {
        Ok(())
    }

    /// The user asked for a test run; answer with
    /// [`Run::answer`](crate::testing::Run::answer).
    fn run_requested(&mut self, request: RunRequest) -> Result<()> {
        Ok(())
    }

    /// The user pressed Stop on a run: stop its processes and end it.
    fn run_cancelled(&mut self, run: RunId) -> Result<()> {
        Ok(())
    }

    /// The user expanded an item with lazy children; answer with
    /// [`testing::set_children`](crate::testing::set_children).
    fn resolve_children(&mut self, item: ItemId) -> Result<()> {
        Ok(())
    }

    /// A raw timer from [`runtime::set_timer`](crate::runtime::set_timer)
    /// fired.
    fn timer_fired(&mut self, timer: TimerId) -> Result<()> {
        Ok(())
    }

    /// A detached process wrote `bytes` to `pipe`.
    fn process_output(&mut self, process: ProcessId, pipe: Pipe, bytes: Vec<u8>) -> Result<()> {
        Ok(())
    }

    /// A detached process ended.
    fn process_exited(&mut self, process: ProcessId, status: ExitStatus) -> Result<()> {
        Ok(())
    }

    /// A detached debug session ended.
    fn debug_ended(&mut self, session: SessionId) -> Result<()> {
        Ok(())
    }

    /// The user clicked `action` on a detached or dropped notice.
    fn notification_action(&mut self, notification: NotificationId, action: String) -> Result<()> {
        Ok(())
    }

    /// The user answered a quick pick whose [`Pick`](crate::ui::Pick) was
    /// dropped: positions in its items, or `None` if dismissed.
    fn quick_pick_answered(&mut self, pick: PickId, chosen: Option<Vec<usize>>) -> Result<()> {
        Ok(())
    }

    /// The user answered an input box whose
    /// [`InputBox`](crate::ui::InputBox) was dropped, or dismissed it.
    fn input_answered(&mut self, input: InputId, value: Option<String>) -> Result<()> {
        Ok(())
    }

    /// The user answered a confirmation whose
    /// [`Confirm`](crate::ui::Confirm) was dropped: true when they
    /// confirmed.
    fn confirm_answered(&mut self, confirm: ConfirmId, confirmed: bool) -> Result<()> {
        Ok(())
    }

    /// The content of `view`, an open view in sight, built with
    /// [`view`](crate::view)'s functions. Wisp calls it when the view first
    /// comes into sight, after [`view::invalidate`](crate::view::invalidate),
    /// and after a restart. Read the state and return at once: a render that
    /// needs something fetched renders what it has, starts the fetch, and
    /// invalidates when it's done. An error, like a node that breaks a
    /// limit, keeps the last good render under a strip saying why. Without
    /// this handler a view draws nothing.
    ///
    /// ```no_run
    /// use wisp_sdk::{
    ///     Activation, Plugin, Result,
    ///     view::{self, Element, Tone, View},
    /// };
    ///
    /// struct Docker {
    ///     running: Option<bool>,
    /// }
    ///
    /// impl Plugin for Docker {
    ///     fn activate(_activation: Activation) -> Result<Self> {
    ///         Ok(Docker { running: None })
    ///     }
    ///
    ///     fn render(&mut self, view: &View) -> Result<Element> {
    ///         Ok(match (view.id.as_str(), self.running) {
    ///             ("containers", Some(false)) => view::callout(
    ///                 "Docker isn't running.",
    ///                 "Start Docker, then retry.",
    ///             )
    ///             .tone(Tone::Danger)
    ///             .children([view::button("retry", "Retry")]),
    ///             ("containers", _) => view::table("list", "containers"),
    ///             _ => view::nothing(),
    ///         })
    ///     }
    /// }
    /// # wisp_sdk::export!(Docker);
    /// ```
    fn render(&mut self, view: &View) -> Result<Element> {
        Ok(crate::view::nothing())
    }

    /// Rows of a rows node's source, which Wisp asks for a page at a time
    /// for the range in sight, and for a tree row's children when the user
    /// opens it (with the row's id as `request.parent`). Answer at most
    /// `request.count` rows from `request.start`, with the source's total
    /// under that parent; [`Page::from_slice`](crate::view::Page::from_slice)
    /// cuts a page from a `Vec`. Without this handler every source is
    /// empty.
    fn rows(&mut self, request: RowsRequest) -> Result<Page> {
        Ok(Page::empty())
    }

    /// The user did something in `view`: clicked a button, flipped a
    /// toggle, typed in a field, or activated, selected or acted on rows.
    /// The event carries the ids the render gave.
    fn view_event(&mut self, view: View, event: ViewEvent) -> Result<()> {
        Ok(())
    }

    /// A view opened: by the user, by the plugin, or still open when this
    /// instance started after a restart. A render follows when it's in
    /// sight.
    fn view_opened(&mut self, view: View) -> Result<()> {
        Ok(())
    }

    /// A view closed, and Wisp dropped its state.
    fn view_closed(&mut self, view: View) -> Result<()> {
        Ok(())
    }

    /// A view came into sight (its tab in front of an open area) or went
    /// out of it, so work such as polling runs only while someone looks.
    fn view_visibility(&mut self, view: View, visible: bool) -> Result<()> {
        Ok(())
    }

    /// The program of a terminal whose
    /// [`Terminal`](crate::terminal::Terminal) was dropped ended, with its
    /// exit code, or `None` when a signal ended it.
    fn terminal_exited(&mut self, terminal: TerminalId, code: Option<i32>) -> Result<()> {
        Ok(())
    }

    /// The user closed the tab of a terminal whose
    /// [`Terminal`](crate::terminal::Terminal) was dropped.
    fn terminal_closed(&mut self, terminal: TerminalId) -> Result<()> {
        Ok(())
    }

    /// The `root` hook: the folder a server of the plugin's starts in, for
    /// the file at `hook.path`. `hook.declared` is the folder its
    /// `root_markers` found, or the project folder. Answer an absolute path
    /// to an existing folder, or `None` to keep the declared one.
    async fn server_root(hook: HookContext<String>) -> Result<Option<String>> {
        Ok(None)
    }

    /// The `command` hook: how a server of the plugin's starts in the root
    /// `hook.path`. `hook.declared` is the program Wisp found with the
    /// declared `args`. Answer a whole command, or `None` to keep the
    /// declared one. On an error the server doesn't start, and its row in
    /// Wisp says why.
    ///
    /// ```no_run
    /// use wisp_sdk::{
    ///     Activation, Plugin, Result,
    ///     language::{HookContext, ServerCommand},
    /// };
    ///
    /// struct Probes;
    ///
    /// impl Plugin for Probes {
    ///     fn activate(_activation: Activation) -> Result<Self> {
    ///         Ok(Probes)
    ///     }
    ///
    ///     async fn server_command(
    ///         hook: HookContext<ServerCommand>,
    ///     ) -> Result<Option<ServerCommand>> {
    ///         let probe = match &hook.install_dir {
    ///             Some(dir) => format!("{},{dir}", hook.path),
    ///             None => hook.path.clone(),
    ///         };
    ///         Ok(Some(hook.declared.args(["--tsProbeLocations", &probe])))
    ///     }
    /// }
    /// # wisp_sdk::export!(Probes);
    /// ```
    async fn server_command(hook: HookContext<ServerCommand>) -> Result<Option<ServerCommand>> {
        Ok(None)
    }

    /// The `initialization-options` hook: what a server of the plugin's
    /// gets in `initialize`. `hook.declared` is the declared
    /// `initialization_options`, if any. Answer any JSON value, or `None`
    /// to keep the declared one.
    async fn initialization_options(hook: HookContext<Option<Value>>) -> Result<Option<Value>> {
        Ok(None)
    }

    /// The `workspace-configuration` hook: the settings Wisp answers a
    /// server's `workspace/configuration` requests from. `hook.declared` is
    /// the declared `settings`, a JSON object. Answer a JSON object, or
    /// `None` to keep the declared one.
    async fn workspace_configuration(hook: HookContext<Value>) -> Result<Option<Value>> {
        Ok(None)
    }
}

impl std::fmt::Display for ActivationReason {
    /// What started the plugin, as a log line reads it: "startup",
    /// "workspace contains `**/jest.config.js`", "language `typescript`",
    /// "command `jest.run`", "view `containers`", and a reason a later Wisp
    /// added as "`<name>`".
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ActivationReason::Startup => f.write_str("startup"),
            ActivationReason::WorkspaceContains(glob) => write!(f, "workspace contains `{glob}`"),
            ActivationReason::Language(language) => write!(f, "language `{language}`"),
            ActivationReason::Command(command) => write!(f, "command `{command}`"),
            ActivationReason::View(view) => write!(f, "view `{view}`"),
            ActivationReason::Other(reason) => write!(f, "`{reason}`"),
        }
    }
}

thread_local! {
    /// The plugin's state, between `activate` and `deactivate`.
    static PLUGIN: RefCell<Option<Box<dyn Any>>> = const { RefCell::new(None) };
}

/// Runs `f` with the plugin's state, from a spawned task, which can't
/// borrow `self`. Returns `None` before `activate` and after `deactivate`.
///
/// Panics when called from a handler, which holds the state already as
/// `self`, or with a type other than the exported plugin's.
///
/// ```no_run
/// use wisp_sdk::{Activation, Plugin, Result, process::Command};
///
/// struct Jest {
///     runs: u32,
/// }
///
/// impl Plugin for Jest {
///     fn activate(_activation: Activation) -> Result<Self> {
///         wisp_sdk::spawn(async {
///             Command::new("jest").arg("--version").spawn()?.wait().await;
///             wisp_sdk::with_plugin(|jest: &mut Jest| jest.runs += 1);
///             Ok(())
///         });
///         Ok(Jest { runs: 0 })
///     }
/// }
/// # wisp_sdk::export!(Jest);
/// ```
pub fn with_plugin<P: Plugin, R>(f: impl FnOnce(&mut P) -> R) -> Option<R> {
    PLUGIN.with(|slot| {
        let mut slot = slot.try_borrow_mut().unwrap_or_else(|_| {
            panic!(
                "wisp_sdk::with_plugin was called while a handler holds the plugin: use `self` \
                 there, and call with_plugin from spawned tasks"
            )
        });
        let plugin = slot.as_mut()?;
        let plugin = plugin.downcast_mut::<P>().unwrap_or_else(|| {
            panic!(
                "wisp_sdk::with_plugin asked for `{}`, which isn't the exported plugin",
                std::any::type_name::<P>()
            )
        });
        Some(f(plugin))
    })
}

/// Implements every export of the `plugin` world for `P`. The
/// [`export!`](crate::export) macro names it; plugins don't.
#[doc(hidden)]
pub struct Shim<P>(PhantomData<P>);

/// Logs the panic's message and place before the trap that follows, so
/// the log says why the plugin crashed.
fn install_panic_hook() {
    if crate::host::INSIDE_WISP {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            std::panic::set_hook(Box::new(|info| {
                let message = info.payload_as_str().unwrap_or("Box<dyn Any>");
                let text = match info.location() {
                    Some(at) => format!(
                        "panicked at {}:{}:{}: {message}",
                        at.file(),
                        at.line(),
                        at.column()
                    ),
                    None => format!("panicked: {message}"),
                };
                crate::runtime::log(Level::Error, text);
            }));
        });
    }
}

impl<P: Plugin> Shim<P> {
    /// Runs a handler with the state, logs its error, then runs the tasks
    /// the event woke.
    fn handle(what: impl FnOnce() -> String, handler: impl FnOnce(&mut P) -> Result<()>) {
        let outcome = PLUGIN.with_borrow_mut(|slot| {
            let plugin = slot.as_mut()?.downcast_mut::<P>()?;
            Some(handler(plugin))
        });
        match outcome {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                crate::runtime::log(Level::Error, format!("{} failed: {error}", what()));
            }
            None => crate::runtime::log(
                Level::Warn,
                format!("{} arrived while the plugin wasn't active", what()),
            ),
        }
        executor::run_until_stalled();
    }

    /// Runs a handler that answers Wisp, such as `render`, with the state,
    /// then runs the tasks it woke. Its error is the answer, which Wisp
    /// logs and shows, so it isn't logged here.
    fn answer<T>(
        what: impl FnOnce() -> String,
        handler: impl FnOnce(&mut P) -> Result<T>,
    ) -> std::result::Result<T, String> {
        let outcome = PLUGIN.with_borrow_mut(|slot| {
            let plugin = slot.as_mut()?.downcast_mut::<P>()?;
            Some(handler(plugin))
        });
        executor::run_until_stalled();
        match outcome {
            Some(answer) => answer.map_err(|error| error.to_string()),
            None => Err(format!("{} arrived while the plugin wasn't active", what())),
        }
    }

    /// Hands an event's `payload` to the handle holding `route`, or else to
    /// a handler.
    fn route<S: 'static, T>(
        route: Route,
        payload: T,
        change: impl FnOnce(&mut S, T),
        what: impl FnOnce() -> String,
        handler: impl FnOnce(&mut P, T) -> Result<()>,
    ) {
        if executor::is_routed(route) {
            executor::deliver::<S>(route, |state| change(state, payload));
            executor::run_until_stalled();
        } else {
            Self::handle(what, |plugin| handler(plugin, payload));
        }
    }
}

impl<P: Plugin> lifecycle::Guest for Shim<P> {
    fn activate(activation: Activation) -> std::result::Result<(), String> {
        install_panic_hook();
        let plugin = P::activate(activation).map_err(|error| error.to_string())?;
        PLUGIN.set(Some(Box::new(plugin)));
        executor::run_until_stalled();
        Ok(())
    }

    fn deactivate() {
        Self::handle(
            || "deactivate".into(),
            |plugin| {
                plugin.deactivate();
                Ok(())
            },
        );
        executor::clear();
        drop(PLUGIN.take());
    }
}

impl<P: Plugin> commands::Guest for Shim<P> {
    fn invoked(command: String, invocation: Invocation) {
        Self::handle(
            || format!("command `{command}`"),
            |plugin| plugin.command(&command, invocation),
        );
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::workspace::annotations::Guest for Shim<P> {
    fn hints(
        document: crate::workspace::Snapshot,
    ) -> std::result::Result<Vec<crate::workspace::Hint>, String> {
        Self::answer(
            || "inlay_hints".into(),
            |plugin| plugin.inlay_hints(&document),
        )
    }
    fn closed(id: u64) {
        Self::handle(|| "hints_closed".into(), |plugin| plugin.hints_closed(id));
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::workspace::editor_actions::Guest for Shim<P> {
    fn decorations(
        document: crate::workspace::Snapshot,
    ) -> std::result::Result<Vec<crate::workspace::Decoration>, String> {
        Self::answer(
            || "decorations".into(),
            |plugin| plugin.decorations(&document),
        )
    }
    fn invoked(action: crate::workspace::EditorAction) {
        Self::handle(
            || "editor_action".into(),
            |plugin| plugin.editor_action(action),
        );
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::workspace::virtual_files::Guest for Shim<P> {
    fn save(request: crate::virtual_fs::SaveRequest) {
        Self::handle(
            || "virtual_save".into(),
            |plugin| {
                let id = request.id;
                if let Err(error) = plugin.virtual_save(request) {
                    crate::virtual_fs::finish(id, Err(error.to_string()))?;
                }
                Ok(())
            },
        );
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::workspace::trust_events::Guest for Shim<P> {
    fn changed(trusted: bool, revision: u64) {
        Self::handle(
            || "trust_changed".into(),
            |plugin| plugin.trust_changed(crate::workspace::Trust { trusted, revision }),
        );
    }
}

impl<P: Plugin> settings::Guest for Shim<P> {
    fn changed(keys: Vec<String>) {
        Self::handle(
            || "settings_changed".into(),
            |plugin| plugin.settings_changed(keys),
        );
    }
}

impl<P: Plugin> workspace::Guest for Shim<P> {
    fn files_changed(watch: WatchId, changes: Vec<FileChange>) {
        Self::route::<VecDeque<Vec<FileChange>>, _>(
            Route::Watch(watch),
            changes,
            |batches, changes| batches.push_back(changes),
            || format!("files_changed for watch {watch}"),
            |plugin, changes| plugin.files_changed(watch, changes),
        );
    }

    fn document_saved(path: String) {
        Self::handle(
            || format!("document_saved for {path}"),
            |plugin| plugin.document_saved(path.clone()),
        );
    }

    fn document_changed(path: String) {
        Self::handle(
            || format!("document_changed for {path}"),
            |plugin| plugin.document_changed(path.clone()),
        );
    }

    fn active_editor_changed(editor: Option<Editor>) {
        Self::handle(
            || "active_editor_changed".into(),
            |plugin| plugin.active_editor_changed(editor),
        );
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::testing::collection_events::Guest for Shim<P> {
    fn requested(collection: u64) -> std::result::Result<(), String> {
        Self::answer(
            || format!("collection_requested for {collection}"),
            |plugin| plugin.collection_requested(collection),
        )
    }

    fn cancelled(collection: u64) {
        Self::handle(
            || format!("collection_cancelled for {collection}"),
            |plugin| plugin.collection_cancelled(collection),
        );
    }
}

impl<P: Plugin> testing::Guest for Shim<P> {
    fn run_requested(request: RunRequest) {
        let id = request.request;
        Self::handle(
            || format!("run_requested for request {id}"),
            |plugin| plugin.run_requested(request),
        );
    }

    fn run_cancelled(run: RunId) {
        Self::handle(
            || format!("run_cancelled for run {run}"),
            |plugin| plugin.run_cancelled(run),
        );
    }

    fn resolve_children(item: ItemId) {
        Self::handle(
            || format!("resolve_children for `{item}`"),
            |plugin| plugin.resolve_children(item.clone()),
        );
    }
}

impl<P: Plugin> runtime::Guest for Shim<P> {
    fn fired(timer: TimerId) {
        Self::route::<u64, _>(
            Route::Timer(timer),
            (),
            |fires, ()| *fires += 1,
            || format!("timer_fired for timer {timer}"),
            |plugin, ()| plugin.timer_fired(timer),
        );
    }
}

impl<P: Plugin> process::Guest for Shim<P> {
    fn output(id: ProcessId, pipe: Pipe, bytes: Vec<u8>) {
        Self::route::<ProcessState, _>(
            Route::Process(id),
            bytes,
            |state, bytes| state.apply(ProcessEvent::Output(pipe, bytes)),
            || format!("process_output for process {id}"),
            |plugin, bytes| plugin.process_output(id, pipe, bytes),
        );
    }

    fn exited(id: ProcessId, status: ExitStatus) {
        Self::route::<ProcessState, _>(
            Route::Process(id),
            status,
            |state, status| state.apply(ProcessEvent::Exited(status)),
            || format!("process_exited for process {id}"),
            |plugin, status| plugin.process_exited(id, status),
        );
    }
}

impl<P: Plugin> debug::Guest for Shim<P> {
    fn ended(session: SessionId) {
        Self::route::<bool, _>(
            Route::Session(session),
            (),
            |ended, ()| *ended = true,
            || format!("debug_ended for session {session}"),
            |plugin, ()| plugin.debug_ended(session),
        );
    }
}

impl<P: Plugin> ui::Guest for Shim<P> {
    fn notification_action(notification: NotificationId, action: String) {
        Self::route::<VecDeque<String>, _>(
            Route::Notice(notification),
            action,
            |clicks, action| clicks.push_back(action),
            || format!("notification_action for notice {notification}"),
            |plugin, action| plugin.notification_action(notification, action),
        );
    }

    fn quick_pick_answered(pick: PickId, chosen: Option<Vec<u32>>) {
        Self::route::<Option<Option<Vec<u32>>>, _>(
            Route::Pick(pick),
            chosen,
            |answer, chosen| *answer = Some(chosen),
            || format!("quick_pick_answered for pick {pick}"),
            |plugin, chosen| {
                let chosen = chosen.map(|c| c.into_iter().map(|i| i as usize).collect());
                plugin.quick_pick_answered(pick, chosen)
            },
        );
    }

    fn input_answered(input: InputId, value: Option<String>) {
        Self::route::<Option<Option<String>>, _>(
            Route::Input(input),
            value,
            |answer, value| *answer = Some(value),
            || format!("input_answered for input {input}"),
            |plugin, value| plugin.input_answered(input, value),
        );
    }

    fn confirm_answered(confirm: ConfirmId, confirmed: bool) {
        Self::route::<Option<bool>, _>(
            Route::Confirm(confirm),
            confirmed,
            |answer, confirmed| *answer = Some(confirmed),
            || format!("confirm_answered for confirm {confirm}"),
            |plugin, confirmed| plugin.confirm_answered(confirm, confirmed),
        );
    }
}

impl<P: Plugin> view::Guest for Shim<P> {
    fn render(view: View) -> std::result::Result<Vec<Node>, String> {
        let render = Self::answer(
            || format!("render of {view}"),
            |plugin| plugin.render(&view),
        );
        render.and_then(Element::into_render)
    }

    fn rows(
        view: View,
        source: String,
        parent: Option<String>,
        start: u32,
        count: u32,
    ) -> std::result::Result<Page, String> {
        let request = RowsRequest {
            view,
            source,
            parent,
            start,
            count,
        };
        let what = format!("rows of `{}` in {}", request.source, request.view);
        Self::answer(|| what, |plugin| plugin.rows(request))
    }

    fn event(view: View, event: ViewEvent) {
        Self::handle(
            || format!("view_event in {view}"),
            |plugin| plugin.view_event(view.clone(), event),
        );
    }

    fn opened(view: View) {
        Self::handle(
            || format!("view_opened for {view}"),
            |plugin| plugin.view_opened(view.clone()),
        );
    }

    fn closed(view: View) {
        Self::handle(
            || format!("view_closed for {view}"),
            |plugin| plugin.view_closed(view.clone()),
        );
    }

    fn visibility(view: View, visible: bool) {
        Self::handle(
            || format!("view_visibility for {view}"),
            |plugin| plugin.view_visibility(view.clone(), visible),
        );
    }
}

impl<P: Plugin> terminal::Guest for Shim<P> {
    fn exited(terminal: TerminalId, code: Option<i32>) {
        Self::route::<TerminalState, _>(
            Route::Terminal(terminal),
            code,
            |state, code| state.apply(TerminalEvent::Exited(code)),
            || format!("terminal_exited for terminal {terminal}"),
            |plugin, code| plugin.terminal_exited(terminal, code),
        );
    }

    fn closed(terminal: TerminalId) {
        Self::route::<TerminalState, _>(
            Route::Terminal(terminal),
            (),
            |state, ()| state.apply(TerminalEvent::Closed),
            || format!("terminal_closed for terminal {terminal}"),
            |plugin, ()| plugin.terminal_closed(terminal),
        );
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::interop::events::Guest for Shim<P> {
    fn query(
        caller: String,
        service: String,
        major: u16,
        minor: u16,
        json: String,
    ) -> std::result::Result<String, String> {
        Self::answer(
            || "service query".into(),
            |p| {
                p.service_query(crate::interop::Query {
                    caller,
                    service,
                    major,
                    minor,
                    json,
                })
            },
        )
    }
    fn finished(id: u64, response: std::result::Result<String, String>) {
        executor::deliver(Route::Service(id), |slot| *slot = Some(response));
        executor::run_until_stalled();
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::network::events::Guest for Shim<P> {
    fn finished(id: u64, response: std::result::Result<(u16, Vec<u8>), String>) {
        executor::deliver(Route::Network(id), |slot| *slot = Some(response));
        executor::run_until_stalled();
    }
}

impl<P: Plugin> crate::bindings::exports::wisp::language::discovery_events::Guest for Shim<P> {
    fn finished(
        request: RequestId,
        answer: Result<
            crate::language::DiscoveredTests,
            crate::bindings::wisp::types::types::Error,
        >,
    ) {
        executor::deliver(Route::Discovery(request), |slot| {
            *slot = Some(answer.map_err(|error| Error::host("language.discover-tests", error)));
        });
        executor::run_until_stalled();
    }
}

impl<P: Plugin> hooks::Guest for Shim<P> {
    fn requested(request: RequestId, hook: HookRequest) {
        let HookRequest {
            server,
            language,
            path,
            found,
            install_dir,
            declared,
        } = hook;
        let context = HookContext {
            server,
            language,
            path,
            found,
            install_dir,
            declared: (),
        };
        match declared {
            Declared::Root(root) => {
                answer_with(
                    request,
                    P::server_root(context.with(root)),
                    HookAnswer::Root,
                );
            }
            Declared::Command(command) => answer_with(
                request,
                P::server_command(context.with(command)),
                HookAnswer::Command,
            ),
            Declared::InitializationOptions(json) => match json.as_deref().map(parse).transpose() {
                Ok(options) => answer_with(
                    request,
                    P::initialization_options(context.with(options)),
                    |value| HookAnswer::InitializationOptions(value.to_string()),
                ),
                Err(error) => crate::language::answer(request, Err(error)),
            },
            Declared::WorkspaceConfiguration(json) => match parse(&json) {
                Ok(settings) => answer_with(
                    request,
                    P::workspace_configuration(context.with(settings)),
                    |value| HookAnswer::WorkspaceConfiguration(value.to_string()),
                ),
                Err(error) => crate::language::answer(request, Err(error)),
            },
            // A step a later Wisp added: keep its value.
            Declared::Other(_) => crate::language::answer(request, Ok(HookAnswer::None)),
        }
        executor::run_until_stalled();
    }
}

/// A declared JSON value, which Wisp sends as text.
fn parse(json: &str) -> std::result::Result<Value, String> {
    serde_json::from_str(json)
        .map_err(|e| format!("Wisp sent a declared value that isn't JSON: {e}"))
}

/// Runs a hook in a task and answers `request` with what it gives.
fn answer_with<T: 'static>(
    request: RequestId,
    hook: impl Future<Output = Result<Option<T>>> + 'static,
    wrap: fn(T) -> HookAnswer,
) {
    executor::spawn(async move {
        let answer = match hook.await {
            Ok(Some(value)) => Ok(wrap(value)),
            Ok(None) => Ok(HookAnswer::None),
            Err(error) => Err(error.to_string()),
        };
        crate::language::answer(request, answer);
        Ok(())
    });
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;
    use crate::{process::Process, runtime::take_logged};

    #[derive(Default)]
    struct Recorder {
        events: Vec<String>,
        deactivated: Option<Rc<Cell<bool>>>,
    }

    impl Plugin for Recorder {
        fn activate(activation: Activation) -> Result<Self> {
            match activation.reason {
                ActivationReason::Command(command) if command == "refuse" => {
                    Err(Error::msg("no package.json in this project"))
                }
                _ => Ok(Recorder::default()),
            }
        }

        fn deactivate(&mut self) {
            if let Some(flag) = &self.deactivated {
                flag.set(true);
            }
        }

        fn command(&mut self, command: &str, _invocation: Invocation) -> Result<()> {
            if command == "fail" {
                return Err(Error::msg("it failed"));
            }
            self.events.push(format!("command {command}"));
            Ok(())
        }

        fn process_output(&mut self, process: ProcessId, _: Pipe, bytes: Vec<u8>) -> Result<()> {
            let text = String::from_utf8_lossy(&bytes);
            self.events.push(format!("output {process} {text}"));
            Ok(())
        }
    }

    /// A plugin that overrides nothing but `activate`.
    struct Bare;

    impl Plugin for Bare {
        fn activate(_activation: Activation) -> Result<Self> {
            Ok(Bare)
        }
    }

    type Shimmed = Shim<Recorder>;

    fn activate(reason: ActivationReason) -> std::result::Result<(), String> {
        <Shimmed as lifecycle::Guest>::activate(Activation {
            reason,
            restarts: 0,
        })
    }

    fn events() -> Vec<String> {
        with_plugin(|plugin: &mut Recorder| plugin.events.clone()).unwrap_or_default()
    }

    #[test]
    fn activation_reasons_read_plainly() {
        assert_eq!(ActivationReason::Startup.to_string(), "startup");
        assert_eq!(
            ActivationReason::WorkspaceContains("**/jest.config.js".into()).to_string(),
            "workspace contains `**/jest.config.js`"
        );
        assert_eq!(
            ActivationReason::Command("jest.run".into()).to_string(),
            "command `jest.run`"
        );
        assert_eq!(
            ActivationReason::Other("file-dropped".into()).to_string(),
            "`file-dropped`"
        );
    }

    #[test]
    fn activate_builds_the_state_handlers_change() {
        activate(ActivationReason::Startup).unwrap();
        <Shimmed as commands::Guest>::invoked("hello".into(), Invocation::empty());
        assert_eq!(events(), ["command hello"]);
    }

    #[test]
    fn a_refused_activation_returns_its_reason() {
        let refused = activate(ActivationReason::Command("refuse".into()));
        assert_eq!(refused, Err("no package.json in this project".into()));
        assert!(with_plugin(|_: &mut Recorder| ()).is_none());
    }

    #[test]
    fn handler_errors_are_logged_with_the_handler() {
        activate(ActivationReason::Startup).unwrap();
        take_logged();
        <Shimmed as commands::Guest>::invoked("fail".into(), Invocation::empty());
        assert_eq!(take_logged(), ["[error] command `fail` failed: it failed"]);
    }

    #[test]
    fn default_handlers_ignore_events_but_name_unhandled_commands() {
        <Shim<Bare> as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Startup,
            restarts: 0,
        })
        .unwrap();
        take_logged();
        <Shim<Bare> as settings::Guest>::changed(vec!["run_mode".into()]);
        <Shim<Bare> as process::Guest>::output(1, Pipe::Stdout, b"x".to_vec());
        <Shim<Bare> as commands::Guest>::invoked("jest.run".into(), Invocation::empty());
        assert_eq!(
            take_logged(),
            [
                "[error] command `jest.run` failed: no handler for command `jest.run`: implement \
              `Plugin::command`"
            ]
        );
    }

    #[test]
    fn events_for_held_ids_go_to_the_handle_and_the_rest_to_handlers() {
        activate(ActivationReason::Startup).unwrap();
        let process = Process::attached(1);
        let seen = Rc::new(RefCell::new(String::new()));
        let out = seen.clone();
        crate::spawn(async move {
            let mut output = process.output();
            while let Some(line) = output.next_line().await {
                out.borrow_mut().push_str(&line.text);
            }
            Ok(())
        });
        executor::run_until_stalled();
        <Shimmed as process::Guest>::output(1, Pipe::Stdout, b"held\n".to_vec());
        <Shimmed as process::Guest>::output(2, Pipe::Stdout, b"loose".to_vec());
        <Shimmed as process::Guest>::exited(
            1,
            ExitStatus {
                code: Some(0),
                signal: None,
            },
        );
        assert_eq!(*seen.borrow(), "held");
        assert_eq!(events(), ["output 2 loose"]);
    }

    #[test]
    fn tasks_reach_the_state_through_with_plugin() {
        activate(ActivationReason::Startup).unwrap();
        crate::spawn(async {
            crate::runtime::Sleep::attached(1).await;
            with_plugin(|plugin: &mut Recorder| plugin.events.push("woke".into()));
            Ok(())
        });
        executor::run_until_stalled();
        assert!(events().is_empty());
        <Shimmed as runtime::Guest>::fired(1);
        assert_eq!(events(), ["woke"]);
        // A fire nobody holds goes to the default handler, which ignores it.
        <Shimmed as runtime::Guest>::fired(2);
        assert_eq!(events(), ["woke"]);
    }

    #[test]
    #[should_panic(expected = "while a handler holds the plugin")]
    fn with_plugin_from_a_handler_says_to_use_self() {
        struct Nested;
        impl Plugin for Nested {
            fn activate(_activation: Activation) -> Result<Self> {
                Ok(Nested)
            }
            fn command(&mut self, _command: &str, _invocation: Invocation) -> Result<()> {
                with_plugin(|_: &mut Nested| ());
                Ok(())
            }
        }
        <Shim<Nested> as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Startup,
            restarts: 0,
        })
        .unwrap();
        <Shim<Nested> as commands::Guest>::invoked("x".into(), Invocation::empty());
    }

    fn request(declared: Declared) -> HookRequest {
        HookRequest {
            server: "angular".into(),
            language: "angular".into(),
            path: "/p/app".into(),
            found: None,
            install_dir: Some("/g/lib/node_modules/@angular/language-server".into()),
            declared,
        }
    }

    /// Answers hooks from its own state, after a timer for `command`.
    struct Hooked {
        suffix: String,
    }

    impl Plugin for Hooked {
        fn activate(_activation: Activation) -> Result<Self> {
            Ok(Hooked {
                suffix: "--hooked".into(),
            })
        }

        async fn server_command(hook: HookContext<ServerCommand>) -> Result<Option<ServerCommand>> {
            crate::runtime::Sleep::attached(7).await;
            let suffix = with_plugin(|plugin: &mut Hooked| plugin.suffix.clone());
            let probe = format!("{},{}", hook.path, hook.install_dir.unwrap_or_default());
            Ok(Some(
                hook.declared
                    .args(["--tsProbeLocations", &probe])
                    .args(suffix),
            ))
        }

        async fn server_root(hook: HookContext<String>) -> Result<Option<String>> {
            Err(Error::msg(format!("no root for {}", hook.declared)))
        }

        async fn initialization_options(hook: HookContext<Option<Value>>) -> Result<Option<Value>> {
            let mut options = hook.declared.unwrap_or_default();
            options["hooked"] = true.into();
            Ok(Some(options))
        }
    }

    #[test]
    fn hooks_answer_from_tasks_with_the_plugin_state() {
        type Shimmed = Shim<Hooked>;
        <Shimmed as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Language("angular".into()),
            restarts: 0,
        })
        .unwrap();
        crate::language::take_answered();
        let declared = ServerCommand::new("/g/bin/ngserver").arg("--stdio");
        <Shimmed as hooks::Guest>::requested(4, request(Declared::Command(declared)));
        // The hook waits on its timer.
        assert!(crate::language::take_answered().is_empty());
        <Shimmed as runtime::Guest>::fired(7);
        let probe = "/p/app,/g/lib/node_modules/@angular/language-server";
        assert_eq!(
            crate::language::take_answered(),
            [(
                4,
                Ok(HookAnswer::Command(ServerCommand {
                    program: "/g/bin/ngserver".into(),
                    args: vec![
                        "--stdio".into(),
                        "--tsProbeLocations".into(),
                        probe.into(),
                        "--hooked".into()
                    ],
                    env: Vec::new(),
                }))
            )]
        );
        <Shimmed as hooks::Guest>::requested(5, request(Declared::Root("/p".into())));
        <Shimmed as hooks::Guest>::requested(
            6,
            request(Declared::InitializationOptions(Some(r#"{"a":1}"#.into()))),
        );
        <Shimmed as hooks::Guest>::requested(
            7,
            request(Declared::WorkspaceConfiguration("{}".into())),
        );
        assert_eq!(
            crate::language::take_answered(),
            [
                (5, Err("no root for /p".into())),
                (
                    6,
                    Ok(HookAnswer::InitializationOptions(
                        r#"{"a":1,"hooked":true}"#.into()
                    ))
                ),
                // Not implemented: the declared value stays.
                (7, Ok(HookAnswer::None)),
            ]
        );
    }

    #[test]
    fn default_hooks_keep_the_declared_values() {
        <Shim<Bare> as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Startup,
            restarts: 0,
        })
        .unwrap();
        crate::language::take_answered();
        let declared = [
            Declared::Root("/p".into()),
            Declared::Command(ServerCommand::new("lua-language-server")),
            Declared::InitializationOptions(None),
            Declared::WorkspaceConfiguration(r#"{"Lua":{}}"#.into()),
            // A step a later Wisp added.
            Declared::Other("server-env".into()),
        ];
        for (id, declared) in declared.into_iter().enumerate() {
            <Shim<Bare> as hooks::Guest>::requested(id as u64, request(declared));
        }
        let answers: Vec<_> = crate::language::take_answered();
        assert_eq!(answers.len(), 5);
        assert!(
            answers
                .iter()
                .all(|(_, answer)| *answer == Ok(HookAnswer::None))
        );
        <Shim<Bare> as hooks::Guest>::requested(
            9,
            request(Declared::WorkspaceConfiguration("{".into())),
        );
        let answered = crate::language::take_answered();
        let [(9, Err(error))] = answered.as_slice() else {
            panic!("a declared value that isn't JSON is an error: {answered:?}");
        };
        assert!(error.starts_with("Wisp sent a declared value that isn't JSON"));
    }

    /// Renders from its state and records the view events it gets.
    #[derive(Default)]
    struct Viewer {
        events: Vec<String>,
        broken: bool,
    }

    impl Plugin for Viewer {
        fn activate(_activation: Activation) -> Result<Self> {
            Ok(Viewer::default())
        }

        fn render(&mut self, view: &View) -> Result<Element> {
            use crate::view::{self, text, toolbar};
            match view.id.as_str() {
                "refuse" => Err(Error::msg("Docker isn't answering")),
                _ if self.broken => Ok(view::stack([text("a").max(1.0)])),
                _ => Ok(view::stack([
                    toolbar([view::button("refresh", "Refresh")]),
                    text(format!("{view}")),
                ])),
            }
        }

        fn rows(&mut self, request: RowsRequest) -> Result<Page> {
            let rows: Vec<_> = (0..120)
                .map(|i| crate::view::Row::new(format!("r{i}"), [format!("row {i}")]))
                .collect();
            match request.parent {
                Some(parent) => Err(Error::msg(format!("`{parent}` has no children"))),
                None => Ok(Page::from_slice(&rows, &request)),
            }
        }

        fn view_event(&mut self, view: View, event: ViewEvent) -> Result<()> {
            if event == ViewEvent::Clicked("break".into()) {
                self.broken = true;
            }
            self.events.push(format!("{view}: {event:?}"));
            Ok(())
        }

        fn view_opened(&mut self, view: View) -> Result<()> {
            self.events.push(format!("opened {view}"));
            Ok(())
        }

        fn view_closed(&mut self, view: View) -> Result<()> {
            self.events.push(format!("closed {view}"));
            Ok(())
        }

        fn view_visibility(&mut self, view: View, visible: bool) -> Result<()> {
            self.events.push(format!("{view} visible {visible}"));
            Ok(())
        }

        fn confirm_answered(&mut self, confirm: ConfirmId, confirmed: bool) -> Result<()> {
            self.events.push(format!("confirm {confirm} {confirmed}"));
            Ok(())
        }

        fn terminal_exited(&mut self, terminal: TerminalId, code: Option<i32>) -> Result<()> {
            self.events
                .push(format!("terminal {terminal} exited {code:?}"));
            Ok(())
        }

        fn terminal_closed(&mut self, terminal: TerminalId) -> Result<()> {
            self.events.push(format!("terminal {terminal} closed"));
            Ok(())
        }
    }

    fn viewer_events() -> Vec<String> {
        with_plugin(|plugin: &mut Viewer| std::mem::take(&mut plugin.events)).unwrap_or_default()
    }

    #[test]
    fn stateful_hints_use_the_active_instance_and_default_to_empty() {
        use crate::bindings::exports::wisp::workspace::annotations::Guest;
        type Shimmed = Shim<Viewer>;
        let document = crate::workspace::Snapshot {
            id: 7,
            revision: 11,
            path: "/p/compose.yaml".into(),
            language: "yaml".into(),
            text: "services: {}".into(),
        };
        <Shimmed as lifecycle::Guest>::deactivate();
        assert!(Shimmed::hints(document.clone()).is_err());
        <Shimmed as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Language("yaml".into()),
            restarts: 0,
        })
        .unwrap();
        assert!(Shimmed::hints(document).unwrap().is_empty());
        <Shimmed as Guest>::closed(7);
        <Shimmed as lifecycle::Guest>::deactivate();
    }

    #[test]
    fn renders_flatten_and_errors_answer_wisp() {
        type Shimmed = Shim<Viewer>;
        // Before `activate` there is no state to read.
        <Shimmed as lifecycle::Guest>::deactivate();
        assert_eq!(
            <Shimmed as view::Guest>::render(View::single("list")),
            Err("render of list arrived while the plugin wasn't active".into())
        );
        <Shimmed as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::View("list".into()),
            restarts: 0,
        })
        .unwrap();
        take_logged();
        let nodes = <Shimmed as view::Guest>::render(View::keyed("logs", "web-1")).unwrap();
        let parents: Vec<_> = nodes.iter().map(|node| node.parent).collect();
        assert_eq!(parents, [None, Some(0), Some(1), Some(0)]);
        assert_eq!(
            nodes[3].kind,
            crate::view::text("logs `web-1`").into_nodes().unwrap()[0].kind
        );
        assert_eq!(
            <Shimmed as view::Guest>::render(View::single("refuse")),
            Err("Docker isn't answering".into())
        );
        <Shimmed as view::Guest>::event(View::single("list"), ViewEvent::Clicked("break".into()));
        assert_eq!(
            <Shimmed as view::Guest>::render(View::single("list")),
            Err("node 1 (`text`) was given `max`, which only sparklines take".into())
        );
        // Wisp logs a failed render, so the SDK doesn't.
        assert!(take_logged().is_empty());
    }

    #[test]
    fn rows_answer_pages_and_view_events_reach_the_handlers() {
        type Shimmed = Shim<Viewer>;
        <Shimmed as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Startup,
            restarts: 0,
        })
        .unwrap();
        let page = <Shimmed as view::Guest>::rows(View::single("list"), "s".into(), None, 100, 50)
            .unwrap();
        assert_eq!((page.total, page.rows.len()), (120, 20));
        assert_eq!(
            <Shimmed as view::Guest>::rows(
                View::single("list"),
                "s".into(),
                Some("r1".into()),
                0,
                50
            ),
            Err("`r1` has no children".into())
        );
        let list = View::single("list");
        <Shimmed as view::Guest>::opened(list.clone());
        <Shimmed as view::Guest>::visibility(list.clone(), true);
        <Shimmed as view::Guest>::event(
            list.clone(),
            ViewEvent::Activated(crate::view::RowRef {
                source: "s".into(),
                row: "r3".into(),
            }),
        );
        <Shimmed as view::Guest>::closed(list);
        assert_eq!(
            viewer_events(),
            [
                "opened list",
                "list visible true",
                "list: ViewEvent::Activated(RowRef { source: \"s\", row: \"r3\" })",
                "closed list",
            ]
        );
    }

    #[test]
    fn confirms_and_terminals_go_to_their_handles_and_the_rest_to_handlers() {
        type Shimmed = Shim<Viewer>;
        <Shimmed as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::Startup,
            restarts: 0,
        })
        .unwrap();
        let asked = crate::ui::Confirm::attached(3);
        let shell = Rc::new(crate::terminal::Terminal::attached(4));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let (out, held) = (seen.clone(), shell.clone());
        crate::spawn(async move {
            let confirmed = asked.await;
            out.borrow_mut().push(format!("confirmed {confirmed}"));
            let code = held.exited().await;
            out.borrow_mut().push(format!("exited {code:?}"));
            Ok(())
        });
        executor::run_until_stalled();
        <Shimmed as ui::Guest>::confirm_answered(3, true);
        <Shimmed as ui::Guest>::confirm_answered(5, false);
        <Shimmed as terminal::Guest>::exited(4, Some(0));
        <Shimmed as terminal::Guest>::exited(6, None);
        <Shimmed as terminal::Guest>::closed(6);
        assert_eq!(*seen.borrow(), ["confirmed true", "exited Some(0)"]);
        assert_eq!(
            viewer_events(),
            [
                "confirm 5 false",
                "terminal 6 exited None",
                "terminal 6 closed"
            ]
        );
    }

    #[test]
    fn default_view_handlers_draw_nothing_and_have_no_rows() {
        <Shim<Bare> as lifecycle::Guest>::activate(Activation {
            reason: ActivationReason::View("list".into()),
            restarts: 0,
        })
        .unwrap();
        take_logged();
        assert_eq!(
            <Shim<Bare> as view::Guest>::render(View::single("list")),
            Ok(Vec::new())
        );
        assert_eq!(
            <Shim<Bare> as view::Guest>::rows(View::single("list"), "s".into(), None, 0, 50),
            Ok(Page::empty())
        );
        <Shim<Bare> as view::Guest>::event(View::single("list"), ViewEvent::Clicked("x".into()));
        <Shim<Bare> as terminal::Guest>::closed(1);
        <Shim<Bare> as ui::Guest>::confirm_answered(1, true);
        assert!(take_logged().is_empty());
        assert_eq!(
            ActivationReason::View("containers".into()).to_string(),
            "view `containers`"
        );
    }

    #[test]
    fn deactivate_runs_the_handler_then_drops_state_and_tasks() {
        activate(ActivationReason::Startup).unwrap();
        let flag = Rc::new(Cell::new(false));
        with_plugin(|plugin: &mut Recorder| plugin.deactivated = Some(flag.clone()));
        crate::spawn(async {
            std::future::pending::<()>().await;
            Ok(())
        });
        executor::run_until_stalled();
        assert_eq!(executor::pending(), 1);
        <Shimmed as lifecycle::Guest>::deactivate();
        assert!(flag.get());
        assert_eq!(executor::pending(), 0);
        assert!(with_plugin(|_: &mut Recorder| ()).is_none());
    }
}
