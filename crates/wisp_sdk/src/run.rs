//! Named, user-owned configurations for a `[[menus.run]]` provider.
//! Implement `Configuration` for your form model. Keep repository defaults
//! separate, validate them before use, and explicitly save a local copy.
//! Never put credentials into fields, commands or logs. Store only their IDs.
//!
//! For a debugger-backed launch pass the validated configuration to
//! [`crate::debug::start`] and await [`crate::debug::Session::ended`].
//! For a trusted project process use [`Session`] and show its native log.
use crate::{
    Result,
    process::{Command, ExitStatus, Process, Signal},
    storage,
    view::Log,
    workspace::Trust,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;

/// A provider's serializable settings. Prefer a tagged enum for several types.
pub trait Configuration: Serialize + DeserializeOwned {
    /// Versioned storage key, unique within the plugin.
    const KEY: &'static str;
    /// Reject missing fields, unsafe arguments and unsupported combinations.
    fn validate(&self) -> Result<()>;
}

/// An opaque identifier in the provider's credential store. Holds no value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct CredentialRef(String);

impl TryFrom<String> for CredentialRef {
    type Error = &'static str;
    fn try_from(value: String) -> std::result::Result<Self, Self::Error> {
        if value.is_empty()
            || value.len() > 128
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        {
            return Err("invalid credential reference");
        }
        Ok(Self(value))
    }
}

impl CredentialRef {
    /// Local lookup key. The provider and project supply its namespace.
    pub fn id(&self) -> &str {
        &self.0
    }
}

fn check<T: Configuration>(items: &BTreeMap<String, T>) -> Result<()> {
    if items.len() > 128 {
        return Err("Keep at most 128 configurations.".into());
    }
    for (name, item) in items {
        if name.is_empty()
            || name.trim() != name
            || name.len() > 96
            || name.chars().any(char::is_control)
        {
            return Err(
                "Use a name of 1–96 bytes without outer whitespace or control characters.".into(),
            );
        }
        item.validate()?;
    }
    Ok(())
}

/// Reload validated user configurations for this project, sorted by name.
pub fn saved<T: Configuration>() -> Result<BTreeMap<String, T>> {
    let items = storage::get_json(T::KEY)?.unwrap_or_default();
    check::<T>(&items)?;
    Ok(items)
}

/// Insert or replace one named entry. Reload first to preserve other saved entries.
/// Like storage itself, concurrent writes from two windows are last writer wins.
pub fn save<T: Configuration>(name: &str, item: T) -> Result<()> {
    let mut items = saved::<T>()?;
    items.insert(name.to_owned(), item);
    check(&items)?;
    storage::set_json(T::KEY, &items)
}

/// Remove a configuration. This never affects a running process.
pub fn remove<T: Configuration>(name: &str) -> Result<()> {
    let mut items = saved::<T>()?;
    items.remove(name);
    storage::set_json(T::KEY, &items)
}

/// The project process attached to a run. Keep a handle until [`Session::finish`]
/// completes and while displaying the output. Dropping the session releases
/// the log and stops only its process group. A daemon may
/// own detached resources that outlive both process and window.
pub struct Session {
    process: Process,
    log: Log,
}

impl Session {
    /// Start with the trust snapshot captured before prompting. A rerun
    /// requires fresh validation, confirmation and a new session.
    pub fn start(trust: Trust, command: Command) -> Result<Self> {
        let log = Log::create()?;
        match trust.spawn(command) {
            Ok(process) => Ok(Self { process, log }),
            Err(error) => {
                let _ = log.end();
                Err(error)
            }
        }
    }

    /// Stream to display with [`crate::view::log`].
    pub fn log(&self) -> Log {
        self.log
    }

    /// Stop this client's process group. Keep draining its output until exit.
    pub fn stop(&self) -> Result<()> {
        if self.process.try_status().is_none() {
            self.process.kill(Signal::Kill)?;
        }
        Ok(())
    }

    /// Drive exactly once. Forward both pipes until EOF and return the exit
    /// status even if a closing view has already released its log.
    pub async fn finish(&self) -> ExitStatus {
        let mut output = self.process.output();
        while let Some(chunk) = output.next().await {
            let _ = self.log.append(chunk.bytes);
        }
        self.process.wait().await
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.process.try_status().is_none() {
            let _ = self.stop();
        }
        let _ = self.log.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Serialize, Deserialize)]
    struct Config(u8);
    impl Configuration for Config {
        const KEY: &'static str = "build.v1";
        fn validate(&self) -> Result<()> {
            if self.0 == 0 {
                return Err("missing port".into());
            }
            Ok(())
        }
    }
    #[test]
    fn validation_applies_to_whole_saved_catalog() {
        for name in ["", "x ", "x\ny", &"x".repeat(97)] {
            assert!(check(&BTreeMap::from([(name.into(), Config(1))])).is_err());
        }
        assert!(check(&BTreeMap::from([("test".into(), Config(0))])).is_err());
        assert!(check(&BTreeMap::from([("test".into(), Config(1))])).is_ok());
    }
    #[test]
    fn references_are_ids() {
        assert!(serde_json::from_str::<CredentialRef>(r#""https://user:pass@host""#).is_err());
        let id: CredentialRef = serde_json::from_str(r#""registry-1""#).unwrap();
        assert_eq!(id.id(), "registry-1");
    }
}
