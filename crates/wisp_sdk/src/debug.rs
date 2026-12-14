//! Debug sessions in Wisp's debugger (`wisp:debug`), started from a launch
//! configuration. Needs `debug = true` under `[capabilities]` in
//! `wisp-plugin.toml`.
//!
//! ```no_run
//! use serde_json::json;
//!
//! # fn debug_test() -> wisp_sdk::Result<()> {
//! let session = wisp_sdk::debug::start(
//!     "Debug sum.test.ts",
//!     "pwa-node",
//!     &json!({
//!         "request": "launch",
//!         "program": "${workspaceFolder}/node_modules/.bin/jest",
//!         "args": ["--runInBand", "src/sum.test.ts"],
//!     }),
//! )?;
//! wisp_sdk::spawn(async move {
//!     session.ended().await;
//!     wisp_sdk::info!("the debug session ended");
//!     Ok(())
//! });
//! # Ok(())
//! # }
//! ```

use serde::Serialize;

use crate::{
    Error, ErrorKind, Result,
    bindings::wisp::debug::host,
    executor::{self, Guard, Route, Shared},
    host::inside_wisp,
};

pub use host::SessionId;

/// Starts a debug session as if the user ran a launch configuration named
/// `name` of the adapter type `debug_type` (such as `pwa-node`), with
/// `configuration` as the rest of it: a JSON object, from `serde_json::json!`
/// or a struct of the plugin's. `"console": "integratedTerminal"` opens a
/// Wisp terminal.
///
/// Returns once the session starts. Fails with
/// [`ErrorKind::Unavailable`] when Wisp has no adapter for the type or it
/// isn't installed (the message says how to install it), and
/// [`ErrorKind::InvalidArgument`] when the configuration isn't an object.
pub fn start(name: &str, debug_type: &str, configuration: &impl Serialize) -> Result<Session> {
    let configuration = serde_json::to_string(configuration).map_err(|e| {
        Error::new(ErrorKind::InvalidArgument, e.to_string()).context("debug.start")
    })?;
    inside_wisp("debug.start");
    let id =
        host::start(name, debug_type, &configuration).map_err(|e| Error::host("debug.start", e))?;
    Ok(Session::attached(id))
}

/// Starts a launch configuration for a user-requested Debug test run. Testing
/// Stop cancels this launch or closes its connected session.
pub fn start_test(
    run: &crate::testing::Run,
    name: &str,
    debug_type: &str,
    configuration: &impl Serialize,
) -> Result<Session> {
    let configuration = serde_json::to_string(configuration).map_err(|e| {
        Error::new(ErrorKind::InvalidArgument, e.to_string()).context("debug.start-test")
    })?;
    inside_wisp("debug.start-test");
    let id = host::start_test(run.id(), name, debug_type, &configuration)
        .map_err(|e| Error::host("debug.start-test", e))?;
    Ok(Session::attached(id))
}

/// A debug session from [`start`]. While it lives it takes the session's
/// end; once dropped or detached, the end goes to
/// [`Plugin::debug_ended`](crate::Plugin::debug_ended).
pub struct Session {
    id: SessionId,
    ended: Shared<bool>,
    guard: Guard,
}

impl Session {
    pub(crate) fn attached(id: SessionId) -> Self {
        let ended = Shared::new(false);
        let guard = executor::register(Route::Session(id), &ended);
        Self { id, ended, guard }
    }

    /// The session's id.
    pub fn id(&self) -> SessionId {
        self.id
    }

    /// Waits until the session ends, however it ends.
    pub async fn ended(&self) {
        self.ended.wait(|ended| ended.then_some(())).await
    }

    /// Whether the session has ended.
    pub fn has_ended(&self) -> bool {
        self.ended.with(|ended| *ended)
    }

    /// Lets go of the session: its end goes to
    /// [`Plugin::debug_ended`](crate::Plugin::debug_ended). Returns its id.
    pub fn detach(mut self) -> SessionId {
        self.guard.detach();
        self.id
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;
    use crate::executor::{deliver, run_until_stalled, spawn};

    #[test]
    fn a_session_hears_its_end() {
        let ended = Rc::new(Cell::new(false));
        let flag = ended.clone();
        let session = Session::attached(2);
        spawn(async move {
            session.ended().await;
            flag.set(session.has_ended());
            Ok(())
        });
        run_until_stalled();
        assert!(deliver::<bool>(Route::Session(2), |e| *e = true));
        run_until_stalled();
        assert!(ended.get());
        assert_eq!(Session::attached(3).detach(), 3);
        assert!(!deliver::<bool>(Route::Session(3), |e| *e = true));
    }
}
