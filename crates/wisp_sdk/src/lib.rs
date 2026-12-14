//! The SDK for Wisp's code plugins: wasm components built for
//! `wasm32-wasip2` that add commands, feed the Testing tool, run programs,
//! draw their own views and talk to the user.
//!
//! # A plugin
//!
//! A plugin is a `cdylib` crate with a `wisp-plugin.toml` beside it. Its
//! state is a type that implements [`Plugin`], exported with [`export!`]:
//!
//! ```no_run
//! use wisp_sdk::{
//!     Activation, Plugin, Result,
//!     commands::Invocation,
//!     process::{Command, Process},
//!     ui,
//! };
//!
//! struct Hello;
//!
//! impl Plugin for Hello {
//!     fn activate(_activation: Activation) -> Result<Self> {
//!         wisp_sdk::info!("hello is up");
//!         Ok(Hello)
//!     }
//!
//!     fn command(&mut self, command: &str, _invocation: Invocation) -> Result<()> {
//!         match command {
//!             "hello.greet" => {
//!                 ui::info("Hello from a plugin");
//!             }
//!             "hello.versions" => {
//!                 // Needs `process = ["node"]` under `[capabilities]`.
//!                 let node = Process::spawn(Command::new("node").arg("--version"))?;
//!                 wisp_sdk::spawn(async move {
//!                     let mut output = node.output();
//!                     while let Some(line) = output.next_line().await {
//!                         wisp_sdk::info!("node says {}", line.text);
//!                     }
//!                     let status = node.wait().await;
//!                     ui::info(format!("node ended with {status}"));
//!                     Ok(())
//!                 });
//!             }
//!             _ => return Err(format!("unknown command `{command}`").into()),
//!         }
//!         Ok(())
//!     }
//! }
//!
//! wisp_sdk::export!(Hello);
//! ```
//!
//! # How it runs
//!
//! Wisp calls the plugin one event at a time: [`Plugin::activate`] first,
//! then the handlers as things happen, then [`Plugin::deactivate`]. Each
//! call must return soon; one that runs about 5 s of wasm is stopped and
//! counts as a crash. So work that takes time is a process, a timer or a
//! question to the user, and those return a handle at once:
//!
//! - [`process::Process`]: output as it arrives and the exit status.
//! - [`runtime::sleep`] and [`runtime::every`]: timers.
//! - [`ui::quick_pick`], [`ui::input`], [`ui::confirm`],
//!   [`ui::Notice::action`]: answers.
//! - [`terminal::Terminal`]: a terminal's end, and the user closing it.
//! - [`debug::Session`], [`workspace::Watch`]: a session's end, file
//!   changes.
//!
//! Each handle is awaited in a task started with [`spawn`]. Tasks run on
//! one thread, between events, and the SDK wakes a task when the event it
//! waits on arrives. [`with_plugin`] reaches the plugin's state from a
//! task. Events for ids no handle holds go to the [`Plugin`] handlers.
//!
//! A panic or a broken limit is a crash: the SDK logs the panic's message
//! and place, and Wisp restarts the plugin as a fresh instance, after 1 s
//! and then 10 s, and stops it after the third crash in 3 minutes.
//!
//! # Packages
//!
//! Each module wraps one `wisp:*` package of the WIT in `wit/`:
//!
//! | Module | Covers | Capability |
//! |---|---|---|
//! | [`runtime`] | log, timers, facts | none |
//! | [`workspace`] | find, watch, active editor, syntax queries | `workspace = ["read"]` |
//! | [`process`] | programs with pipes | `process = ["<program>", ...]` |
//! | [`debug`](mod@debug) | debug sessions | `debug = true` |
//! | [`testing`] | the Testing tool | none |
//! | [`commands`] | context values, invocations | none |
//! | [`settings`] | typed settings | none |
//! | [`storage`] | key-value store, scratch folder | none |
//! | [`ui`] | notices, status, picks, input, confirm, open | none |
//! | [`view`] | the plugin's views, rows, log streams | none |
//! | [`terminal`] | terminals the user types into | `terminal = true` and `process` |
//! | [`language`] | language server hooks and semantic test discovery | `workspace` read for discovery |
//! | [`fs`] | files, through WASI | `workspace` for the project |
//!
//! The packages first shipped at 1.0.0. This crate's version follows
//! their changes. [`API`] lists the version of each package. What Wisp sends leaves room for later kinds: an
//! activation reason, an operating system, a file change, a test profile,
//! a server's source or hook step, a view event and a host error each have
//! an `Other` case for a kind a later Wisp added. Match the kinds the
//! plugin knows and let the rest fall through.
//!
//! # Errors
//!
//! Every fallible call returns [`Result`], whose [`Error`] reads as it is:
//! the call, what went wrong, and for a missing capability what to add to
//! `wisp-plugin.toml` ("process.spawn `jest`: missing capability
//! `process:jest`: add \"jest\" to `process` under `[capabilities]` in
//! wisp-plugin.toml").
//! Handlers return `Result<()>`, and their errors are logged.
//!
//! # Testing
//!
//! The crate builds natively too. There, host calls panic with "only
//! available inside Wisp", logging prints to stderr, and the builders and
//! parsers work, so a plugin's pure logic (parsing a tool's output into
//! [`testing::Item`]s, say) takes plain `cargo test`. Host calls take
//! `wisp-plugin test`, which runs the component with a scripted Wisp.

extern crate self as wisp_sdk;

#[doc(hidden)]
mod api;
pub mod bindings;
pub mod commands;
pub mod debug;
mod error;
mod executor;
pub mod fs;
mod host;
pub mod interop;
mod json;
pub mod language;
pub mod network;
mod plugin;
pub mod process;
pub mod run;
pub mod runtime;
pub mod settings;
pub mod shared;
pub mod storage;
pub mod terminal;
pub mod testing;
mod types;
pub mod ui;
pub mod view;
pub mod virtual_fs;
pub mod workspace;

pub use api::API;
pub use bindings::exports::wisp::plugin::lifecycle::{Activation, ActivationReason};
pub use error::{Context, Error, ErrorKind, Result};
pub use executor::spawn;
pub use plugin::{Plugin, with_plugin};
pub use types::{Location, Position, Range};

/// Exports a [`Plugin`] as the component's implementation of Wisp's
/// `plugin` world. Call it once, at the top level of the plugin's crate.
///
/// ```no_run
/// use wisp_sdk::{Activation, Plugin, Result};
///
/// struct Jest;
///
/// impl Plugin for Jest {
///     fn activate(_activation: Activation) -> Result<Self> {
///         Ok(Jest)
///     }
/// }
///
/// wisp_sdk::export!(Jest);
/// ```
#[macro_export]
macro_rules! export {
    ($plugin:ty) => {
        const _: () = {
            type __WispSdkShim = $crate::__private::Shim<$plugin>;
    $crate::__export_plugin_impl!(__WispSdkShim with_types_in $crate::__private::bindings);
        };
    };
}

#[doc(hidden)]
pub mod __private {
    pub use crate::{bindings, plugin::Shim};
    pub use wit_bindgen;
}
