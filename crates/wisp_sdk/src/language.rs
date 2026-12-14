//! Hooks into the language servers the plugin's `wisp-plugin.toml`
//! declares (`wisp:language`). A server lists the steps the plugin answers
//! in `hooks`, and the plugin implements the matching [`Plugin`] methods:
//!
//! | `hooks` entry | Method | Declared value |
//! |---|---|---|
//! | `root` | [`Plugin::server_root`] | the folder from `root_markers` |
//! | `command` | [`Plugin::server_command`] | the program found, `args` |
//! | `initialization-options` | [`Plugin::initialization_options`] | `initialization_options` |
//! | `workspace-configuration` | [`Plugin::workspace_configuration`] | `settings` |
//!
//! Each method gets a [`HookContext`] with the server, the file or root,
//! what Wisp found, and the value Wisp uses without the hook. It answers
//! `Ok(None)` to keep that value, which is what the defaults do. It may
//! read files or run a declared process first, but must answer within 5 s:
//! after that, or on an error, Wisp logs the failure and uses the declared
//! value, except for `command`, where the server then doesn't start. The
//! user's own `language_servers.<id>` settings apply after the hook.
//!
//! A hook's first request starts a plugin that isn't running, with
//! [`ActivationReason::Language`](crate::ActivationReason::Language). The
//! methods take no `self`: reach the plugin's state with
//! [`with_plugin`](crate::with_plugin).
//!
//! ```no_run
//! use wisp_sdk::{
//!     Activation, Plugin, Result,
//!     language::{HookContext, ServerCommand},
//! };
//!
//! struct Angular;
//!
//! impl Plugin for Angular {
//!     fn activate(_activation: Activation) -> Result<Self> {
//!         Ok(Angular)
//!     }
//!
//!     // `hooks = ["command"]` under `[language_servers.angular]`, and
//!     // `workspace = ["read"]` to read the project's `node_modules`.
//!     async fn server_command(
//!         hook: HookContext<ServerCommand>,
//!     ) -> Result<Option<ServerCommand>> {
//!         let package = format!("{}/node_modules/@angular/core/package.json", hook.path);
//!         let Ok(text) = std::fs::read_to_string(&package) else {
//!             return Ok(None);
//!         };
//!         let manifest: serde_json::Value = serde_json::from_str(&text)?;
//!         let Some(version) = manifest["version"].as_str() else {
//!             return Ok(None);
//!         };
//!         Ok(Some(hook.declared.args(["--angularCoreVersion", version])))
//!     }
//! }
//!
//! wisp_sdk::export!(Angular);
//! ```

use crate::{
    bindings::wisp::language::{host, types::HookAnswer},
    host::INSIDE_WISP,
};

#[cfg(doc)]
use crate::Plugin;

pub use crate::bindings::wisp::language::types::{
    CargoTarget, ChildQuery, DiscoveredTests, DiscoveryCursor, DiscoveryQuery, DiscoveryScope,
    Found, RequestId, ScopeState, SemanticTest, ServerCommand, Source, TestKind, TestUpdate,
};

/// Requests a semantic preview from the running rust-analyzer serving
/// `source`. The future yields to other plugin work while waiting. Dropping
/// it cancels the request. A failed refresh preserves earlier inventory.
///
/// Use `Roots` for immediate discovery or `Watch(None)` to wait for
/// readiness. After a successful response, `Watch(Some(cursor))` waits for
/// the next scoped update. A stale cursor needs a new roots request.
pub async fn discover_tests(
    source: Option<&str>,
    query: DiscoveryQuery,
) -> crate::Result<DiscoveredTests> {
    use crate::executor::{self, Route, Shared};

    crate::host::inside_wisp("language.discover-tests");
    let request = host::discover_tests(source, &query)
        .map_err(|error| crate::Error::host("language.discover-tests", error))?;
    let answer = Shared::new(None::<crate::Result<DiscoveredTests>>);
    let mut guard = executor::register(Route::Discovery(request), &answer)
        .on_drop(move || host::cancel_discovery(request));
    let result = answer.wait(Option::take).await;
    guard.detach();
    result
}

/// What a hook request says: the server, where, what Wisp found, and the
/// value it uses without the hook, as `declared`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookContext<T> {
    /// The server's id under `[language_servers]`.
    pub server: String,
    /// The Wisp language id of the file the server is for, such as
    /// `typescript`.
    pub language: String,
    /// For [`Plugin::server_root`], the absolute path of the file being
    /// opened. For the other hooks, the server's root folder.
    pub path: String,
    /// The program Wisp found, if any. None for
    /// [`Plugin::server_root`], which Wisp asks before it looks.
    pub found: Option<Found>,
    /// The folder of the package the program belongs to, when Wisp knows
    /// it: its own install of the server, or the npm package owning the
    /// program. It is outside the project, so the plugin can't read it,
    /// but can pass it on in `args`.
    pub install_dir: Option<String>,
    /// The value Wisp uses without the hook.
    pub declared: T,
}

impl<T> HookContext<T> {
    /// The same request with another value.
    pub fn with<U>(self, declared: U) -> HookContext<U> {
        HookContext {
            server: self.server,
            language: self.language,
            path: self.path,
            found: self.found,
            install_dir: self.install_dir,
            declared,
        }
    }
}

impl ServerCommand {
    /// Runs `program`, an absolute path or a bare name Wisp looks up on the
    /// login shell's `PATH`, with no arguments.
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
        }
    }

    /// Adds an argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds arguments.
    ///
    /// ```
    /// use wisp_sdk::language::ServerCommand;
    ///
    /// let command = ServerCommand::new("ngserver")
    ///     .arg("--stdio")
    ///     .args(["--angularCoreVersion", "21.1.0"]);
    /// assert_eq!(command.args, ["--stdio", "--angularCoreVersion", "21.1.0"]);
    /// ```
    pub fn args<I>(mut self, args: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Adds a variable to the login shell's environment, which the server
    /// gets as well.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }
}

/// Answers hook request `request`. A refusal, such as an answer after its
/// 5 s ran out, is logged.
pub(crate) fn answer(request: RequestId, answer: Result<HookAnswer, String>) {
    if INSIDE_WISP {
        if let Err(error) = host::answer(request, answer.as_ref().map_err(String::as_str)) {
            let error = crate::Error::host("language.answer", error);
            crate::runtime::log(crate::runtime::Level::Warn, error.to_string());
        }
    } else {
        #[cfg(test)]
        ANSWERED.with_borrow_mut(|answers| answers.push((request, answer)));
        #[cfg(not(test))]
        crate::host::inside_wisp("language.answer");
    }
}

#[cfg(test)]
thread_local! {
    /// Answers given natively on this thread, for the SDK's own tests.
    static ANSWERED: std::cell::RefCell<Vec<(RequestId, Result<HookAnswer, String>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Takes the answers given natively on this thread so far.
#[cfg(test)]
pub(crate) fn take_answered() -> Vec<(RequestId, Result<HookAnswer, String>)> {
    ANSWERED.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_context_carries_another_value() {
        let context = HookContext {
            server: "angular".into(),
            language: "angular".into(),
            path: "/p/app".into(),
            found: None,
            install_dir: None,
            declared: ServerCommand::new("ngserver").arg("--stdio"),
        };
        let root = context.clone().with("/p".to_owned());
        assert_eq!(root.declared, "/p");
        assert_eq!(root.server, "angular");
        let command = context
            .declared
            .env("NODE_OPTIONS", "--max-old-space-size=4096");
        assert_eq!(
            command.env,
            [(
                "NODE_OPTIONS".to_owned(),
                "--max-old-space-size=4096".to_owned()
            )]
        );
    }
}
