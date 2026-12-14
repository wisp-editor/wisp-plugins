//! Data the plugin keeps between runs (`wisp:storage`): a small key-value
//! store per plugin and project, and a scratch folder for files. Needs no
//! capability.
//!
//! ```no_run
//! use wisp_sdk::storage;
//!
//! # fn remember() -> wisp_sdk::Result<()> {
//! storage::set("last-run", "watch")?;
//! let mode = storage::get("last-run")?.unwrap_or_default();
//! storage::set_json("recent", &vec!["src/a.test.ts"])?;
//! let report = storage::scratch_dir().join("jest.json");
//! # Ok(())
//! # }
//! ```

use std::path::PathBuf;

use serde::{Serialize, de::DeserializeOwned};

use crate::{Error, ErrorKind, Result, bindings::wisp::storage::host, host::inside_wisp, json};

/// The value stored under `key` for this plugin and project, or `None`.
pub fn get(key: &str) -> Result<Option<String>> {
    inside_wisp("storage.get");
    host::get(key).map_err(|e| Error::host("storage.get", e))
}

/// Stores `value` under `key` for this plugin and project. Meant for small
/// state such as a chosen mode; files go to [`scratch_dir`].
pub fn set(key: &str, value: &str) -> Result<()> {
    inside_wisp("storage.set");
    host::set(key, value).map_err(|e| Error::host("storage.set", e))
}

/// Removes `key`. Removing a key that isn't there does nothing.
pub fn delete(key: &str) -> Result<()> {
    inside_wisp("storage.delete");
    host::delete(key).map_err(|e| Error::host("storage.delete", e))
}

/// The value under `key` as `T`, stored with [`set_json`], or `None`.
/// Fails with [`ErrorKind::Parse`] naming the key path when it doesn't
/// fit `T`, as after the plugin changed the type.
pub fn get_json<T: DeserializeOwned>(key: &str) -> Result<Option<T>> {
    get(key)?.map(|text| parse(key, &text)).transpose()
}

/// Stores `value` under `key` as JSON.
pub fn set_json<T: Serialize + ?Sized>(key: &str, value: &T) -> Result<()> {
    let text = serde_json::to_string(value)
        .map_err(|e| Error::new(ErrorKind::InvalidArgument, e.to_string()))
        .map_err(|e| e.context(format!("storage.set `{key}`")))?;
    set(key, &text)
}

/// The absolute path of a folder this plugin may read and write through
/// `std::fs` in this project, whatever its capabilities, such as a place
/// for `jest --outputFile`. It exists and outlives restarts, and programs
/// the plugin runs reach it at the same path.
pub fn scratch_dir() -> PathBuf {
    inside_wisp("storage.scratch-dir");
    PathBuf::from(host::scratch_dir())
}

fn parse<T: DeserializeOwned>(key: &str, text: &str) -> Result<T> {
    json::parse(text).map_err(|message| {
        Error::new(ErrorKind::Parse, message).context(format!("storage.get `{key}`"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_json_that_no_longer_fits_names_the_key() {
        assert_eq!(parse::<Vec<u32>>("k", "[1, 2]").unwrap(), [1, 2]);
        assert_eq!(
            parse::<Vec<u32>>("recent", r#"[1, "x"]"#)
                .unwrap_err()
                .to_string(),
            "storage.get `recent`: `[1]`: invalid type: string \"x\", expected u32"
        );
    }
}
