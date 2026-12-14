//! The plugin's settings (`wisp:settings`), declared under
//! `[settings.<key>]` in `wisp-plugin.toml`. Needs no capability.
//!
//! Wisp layers each setting: the declared default, then the user's value,
//! then the project's. [`get`] reads the effective values into a struct of
//! the plugin's, through serde, with a field per declared key:
//!
//! ```no_run
//! use serde::Deserialize;
//!
//! #[derive(Deserialize)]
//! struct Settings {
//!     jest_command_line: String,
//!     run_mode: RunMode,
//! }
//!
//! #[derive(Deserialize)]
//! #[serde(rename_all = "kebab-case")]
//! enum RunMode {
//!     OnDemand,
//!     Watch,
//! }
//!
//! # fn read() -> wisp_sdk::Result<()> {
//! let settings: Settings = wisp_sdk::settings::get()?;
//! # Ok(())
//! # }
//! ```
//!
//! When a value changes, [`Plugin::settings_changed`](crate::Plugin::settings_changed)
//! gets the keys; read them again with [`get`].

use serde::{Serialize, de::DeserializeOwned};

use crate::{Error, ErrorKind, Result, bindings::wisp::settings::host, host::inside_wisp, json};

pub use host::Scope;

/// The effective value of every declared setting, as `T`. Fails with
/// [`ErrorKind::Parse`] naming the key when `T` doesn't fit what
/// `wisp-plugin.toml` declares. Wisp checks values against their declared
/// types, so that error means the struct and the manifest disagree.
pub fn get<T: DeserializeOwned>() -> Result<T> {
    inside_wisp("settings.get");
    parse(&host::get())
}

/// The effective settings as one JSON object keyed by setting name, such as
/// `{"jest_command_line": "", "run_mode": "on-demand"}`.
pub fn get_json() -> Result<serde_json::Value> {
    inside_wisp("settings.get");
    Ok(serde_json::from_str(&host::get())?)
}

/// Writes setting `key` at `scope`, as the Settings tab would. `value`
/// must serialize to the declared type: a string, a bool, a number.
/// Fails with [`ErrorKind::InvalidArgument`] naming the key and the
/// expected type, for an undeclared key, and for [`Scope::Project`] on a
/// setting declared with `scope = "user"`; with [`ErrorKind::Unavailable`]
/// for [`Scope::Project`] where Wisp has no folder for project settings;
/// and with [`ErrorKind::Io`] when the file can't be written. The value
/// takes effect at once, and `settings_changed` follows with the keys
/// whose effective values changed, if any did.
///
/// ```no_run
/// use wisp_sdk::settings::{self, Scope};
///
/// # fn write() -> wisp_sdk::Result<()> {
/// settings::set("run_mode", "watch", Scope::Project)?;
/// # Ok(())
/// # }
/// ```
pub fn set(key: &str, value: impl Serialize, scope: Scope) -> Result<()> {
    let value = serde_json::to_string(&value)
        .map_err(|e| Error::new(ErrorKind::InvalidArgument, e.to_string()))
        .map_err(|e| e.context(format!("settings.set `{key}`")))?;
    inside_wisp("settings.set");
    host::set(key, &value, scope).map_err(|e| Error::host("settings.set", e))
}

/// Settings JSON as `T`.
fn parse<T: DeserializeOwned>(text: &str) -> Result<T> {
    json::parse(text).map_err(|message| {
        Error::new(
            ErrorKind::Parse,
            format!(
                "{message} (the settings don't fit `{}`: check its fields against \
                 `[settings]` in wisp-plugin.toml)",
                std::any::type_name::<T>()
            ),
        )
        .context("settings.get")
    })
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, Deserialize, PartialEq)]
    struct Settings {
        jest_command_line: String,
        run_mode: RunMode,
        #[serde(default)]
        coverage: bool,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(rename_all = "kebab-case")]
    enum RunMode {
        OnDemand,
        Watch,
    }

    #[test]
    fn settings_read_into_the_plugins_struct() {
        let settings: Settings =
            parse(r#"{"jest_command_line": "npx jest", "run_mode": "watch", "extra": 1}"#).unwrap();
        assert_eq!(
            settings,
            Settings {
                jest_command_line: "npx jest".into(),
                run_mode: RunMode::Watch,
                coverage: false,
            }
        );
    }

    #[test]
    fn a_struct_that_disagrees_with_the_manifest_names_the_key() {
        let error =
            parse::<Settings>(r#"{"jest_command_line": "", "run_mode": "on-save"}"#).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Parse);
        assert_eq!(
            error.to_string(),
            "settings.get: `run_mode`: unknown variant `on-save`, expected `on-demand` or \
             `watch` (the settings don't fit `wisp_sdk::settings::tests::Settings`: check its \
             fields against `[settings]` in wisp-plugin.toml)"
        );
    }
}
