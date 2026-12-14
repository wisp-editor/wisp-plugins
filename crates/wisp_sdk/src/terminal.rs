//! Terminals the plugin opens for the user (`wisp:terminal`): a program on
//! a PTY, shown as a tab beside Wisp's own terminals, with the user's keys
//! reaching it.
//!
//! Needs `terminal = true` under `[capabilities]` in `wisp-plugin.toml`,
//! and the program's file name under `process` there, such as
//! `process = ["docker"]`. The program is checked as
//! [`process`](crate::process) checks it: a bare name on the `PATH` of the
//! user's login shell, or a path inside the project.
//!
//! A terminal differs from a [`Process`](crate::process::Process): its
//! output is for the user, and the plugin never reads it; the user types
//! into it; and it belongs to the window. A crash, a restart or turning the
//! plugin off leaves it running, and it ends when the user closes it or the
//! window closes. At most 10 are open per instance.
//!
//! ```no_run
//! use wisp_sdk::terminal::{self, Options};
//!
//! # fn shell() -> wisp_sdk::Result<()> {
//! let shell = terminal::open(
//!     &Options::new("docker", "Shell: web-1").args(["exec", "-it", "web-1", "sh"]),
//! )?;
//! wisp_sdk::spawn(async move {
//!     match shell.exited().await {
//!         Some(code) => wisp_sdk::info!("the shell exited with code {code}"),
//!         None => wisp_sdk::info!("a signal ended the shell"),
//!     }
//!     Ok(())
//! });
//! # Ok(())
//! # }
//! ```
//!
//! A [`Terminal`] takes its terminal's events while it lives. Once dropped,
//! or after [`Terminal::detach`], they go to
//! [`Plugin::terminal_exited`](crate::Plugin::terminal_exited) and
//! [`Plugin::terminal_closed`](crate::Plugin::terminal_closed). Dropping it
//! leaves the terminal open.

use std::path::Path;

use crate::{
    Error, Result,
    bindings::wisp::terminal::host,
    executor::{self, Guard, Route, Shared},
    host::inside_wisp,
    process::Signal,
};

pub use host::{Options, TerminalId};

impl Options {
    /// Runs `program`, a bare name such as `docker` or a path inside the
    /// project, with no arguments, in the project root, in a tab titled
    /// `title` that the user types into.
    ///
    /// ```
    /// use wisp_sdk::terminal::Options;
    ///
    /// let options = Options::new("docker", "Logs: web-1")
    ///     .args(["logs", "-f", "web-1"])
    ///     .env("DOCKER_CONTEXT", "default")
    ///     .read_only();
    /// assert_eq!(options.args, ["logs", "-f", "web-1"]);
    /// assert!(!options.input);
    /// ```
    pub fn new(program: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            title: title.into(),
            input: true,
        }
    }

    /// Adds an argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds arguments.
    pub fn args<I>(mut self, args: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Sets the working directory: absolute, or relative to the project
    /// root, and inside the project either way.
    pub fn cwd(mut self, dir: impl AsRef<Path>) -> Self {
        self.cwd = Some(dir.as_ref().to_string_lossy().into_owned());
        self
    }

    /// Adds a variable to the environment, which starts as the user's
    /// login shell's.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Makes a read-only terminal: what the user types doesn't reach the
    /// program. For a program whose colors need a PTY.
    pub fn read_only(mut self) -> Self {
        self.input = false;
        self
    }
}

/// Opens a terminal running the program and returns at once. The tab
/// doesn't take the keyboard unless the plugin opens it for something the
/// user did: a command, a click, a row action, Enter on a row or an answer
/// to its prompt. That lasts until the plugin opens one view or terminal
/// for it, 5 seconds pass, or the user presses a key or clicks again.
///
/// Fails with [`ErrorKind::MissingCapability`](crate::ErrorKind) without
/// `terminal = true` or when the program isn't under `process`,
/// [`ErrorKind::InvalidArgument`](crate::ErrorKind) for an empty program or
/// title, a path or working directory outside the project, or an 11th open
/// terminal, and [`ErrorKind::NotFound`](crate::ErrorKind) when the program
/// or the working directory doesn't exist.
pub fn open(options: &Options) -> Result<Terminal> {
    inside_wisp("terminal.open");
    let id = host::open(options)
        .map_err(|e| Error::from(e).context(format!("terminal.open `{}`", options.program)))?;
    Ok(Terminal::attached(id))
}

/// What happened to a terminal, as its events said.
#[derive(Default)]
pub(crate) struct TerminalState {
    /// The exit code once the program ended, `None` inside for a signal.
    pub(crate) exited: Option<Option<i32>>,
    /// Whether the user closed the tab.
    pub(crate) closed: bool,
}

/// An event for a terminal, as the route hands it on.
pub(crate) enum TerminalEvent {
    Exited(Option<i32>),
    Closed,
}

impl TerminalState {
    pub(crate) fn apply(&mut self, event: TerminalEvent) {
        match event {
            TerminalEvent::Exited(code) => self.exited = Some(code),
            TerminalEvent::Closed => self.closed = true,
        }
    }
}

/// A terminal from [`open`].
pub struct Terminal {
    id: TerminalId,
    state: Shared<TerminalState>,
    _guard: Guard,
}

impl Terminal {
    pub(crate) fn attached(id: TerminalId) -> Self {
        let state = Shared::new(TerminalState::default());
        let guard = executor::register(Route::Terminal(id), &state);
        Self {
            id,
            state,
            _guard: guard,
        }
    }

    /// The terminal's id, which the plugin's handlers see once it's
    /// detached.
    pub fn id(&self) -> TerminalId {
        self.id
    }

    /// Waits until the program ends, and gives its exit code, or `None`
    /// when a signal ended it. The tab stays, with its banner, until it's
    /// closed.
    pub async fn exited(&self) -> Option<i32> {
        self.state.wait(|state| state.exited).await
    }

    /// Waits until the user closes the tab. Never ends for a terminal the
    /// plugin closes with [`Terminal::close`].
    pub async fn closed(&self) {
        self.state.wait(|state| state.closed.then_some(())).await
    }

    /// How the program ended, or `None` while it runs.
    pub fn try_exited(&self) -> Option<Option<i32>> {
        self.state.with(|state| state.exited)
    }

    /// Sends `signal` to the terminal's program. [`Terminal::exited`]
    /// follows when it ends. Fails with
    /// [`ErrorKind::NotFound`](crate::ErrorKind) once it has exited.
    pub fn kill(&self, signal: Signal) -> Result<()> {
        inside_wisp("terminal.kill");
        host::kill(self.id, signal).map_err(|e| Error::host("terminal.kill", e))
    }

    /// Closes the tab, ending the program if it still runs. Fails with
    /// [`ErrorKind::NotFound`](crate::ErrorKind) once the tab is closed.
    pub fn close(&self) -> Result<()> {
        inside_wisp("terminal.close");
        host::close(self.id).map_err(|e| Error::host("terminal.close", e))
    }

    /// Lets go of the terminal: its events go to
    /// [`Plugin::terminal_exited`](crate::Plugin::terminal_exited) and
    /// [`Plugin::terminal_closed`](crate::Plugin::terminal_closed) from now
    /// on. Returns its id.
    pub fn detach(self) -> TerminalId {
        let id = self.id;
        drop(self);
        id
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
    use crate::executor::{deliver, run_until_stalled, spawn};

    fn send(id: TerminalId, event: TerminalEvent) -> bool {
        deliver::<TerminalState>(Route::Terminal(id), |state| state.apply(event))
    }

    #[test]
    fn options_build_the_record_the_host_takes() {
        let options = Options::new("sh", "Shell")
            .arg("-c")
            .arg("read x")
            .cwd("app")
            .env("A", "1");
        assert_eq!(
            options,
            Options {
                program: "sh".into(),
                args: vec!["-c".into(), "read x".into()],
                cwd: Some("app".into()),
                env: vec![("A".into(), "1".into())],
                title: "Shell".into(),
                input: true,
            }
        );
    }

    #[test]
    fn exited_and_closed_resolve_from_their_events() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let terminal = Rc::new(Terminal::attached(4));
        let (out, held) = (seen.clone(), terminal.clone());
        spawn(async move {
            let code = held.exited().await;
            out.borrow_mut().push(format!("exited {code:?}"));
            held.closed().await;
            out.borrow_mut().push("closed".to_owned());
            Ok(())
        });
        run_until_stalled();
        assert!(seen.borrow().is_empty());
        assert!(send(4, TerminalEvent::Exited(Some(130))));
        run_until_stalled();
        assert_eq!(*seen.borrow(), ["exited Some(130)"]);
        assert_eq!(terminal.try_exited(), Some(Some(130)));
        assert!(send(4, TerminalEvent::Closed));
        run_until_stalled();
        assert_eq!(*seen.borrow(), ["exited Some(130)", "closed"]);
    }

    #[test]
    fn a_detached_terminal_lets_its_events_go() {
        let terminal = Terminal::attached(6);
        assert!(send(6, TerminalEvent::Closed));
        assert_eq!(terminal.detach(), 6);
        assert!(!send(6, TerminalEvent::Exited(None)));
    }
}
