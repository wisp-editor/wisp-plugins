//! The SDK's one error type, for host calls, files and JSON alike.

use std::fmt;

use crate::bindings::wisp::types::types as wit;

/// A `Result` whose error is the SDK's [`Error`], what every fallible call
/// here returns and what [`Plugin`](crate::Plugin) handlers return, so `?`
/// works throughout a plugin.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong, for code that reacts to some failures and passes the
/// rest on.
///
/// ```
/// use wisp_sdk::{Error, ErrorKind};
///
/// let error = Error::new(ErrorKind::NotFound, "no file /p/jest.config.js");
/// assert_eq!(error.kind(), ErrorKind::NotFound);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The plugin didn't declare a capability the call needs.
    /// [`Error::capability`] names it and [`Error::hint`] says what to add
    /// to `wisp-plugin.toml`.
    MissingCapability,
    /// An argument was out of range, malformed or not allowed, such as a
    /// relative path that leaves the project or a tag that isn't declared.
    InvalidArgument,
    /// What the call names doesn't exist: a file, a test item, a process
    /// that already exited.
    NotFound,
    /// The operating system refused a file or process operation.
    Io,
    /// Wisp can't do it now, such as asking for the active editor in a
    /// window without one.
    Unavailable,
    /// The operation was cancelled before it finished.
    Cancelled,
    /// Text didn't parse as the type the plugin asked for: settings,
    /// stored JSON or a command's arguments.
    Parse,
    /// The plugin's own error, from [`Error::msg`] or a string, or a kind
    /// of host failure a later Wisp added.
    Other,
}

/// Why a call failed, with text meant to be read as it is, by a person or
/// an agent: log it or show it, don't parse it.
///
/// Its `Display` names the call that failed, then what went wrong. A
/// missing capability reads with its fix:
///
/// ```
/// use wisp_sdk::Error;
///
/// let error = Error::missing_capability(
///     "process:yarn",
///     "add \"yarn\" to `process` under `[capabilities]` in wisp-plugin.toml",
/// )
/// .context("process.spawn");
/// assert_eq!(
///     error.to_string(),
///     "process.spawn: missing capability `process:yarn`: \
///      add \"yarn\" to `process` under `[capabilities]` in wisp-plugin.toml",
/// );
/// ```
///
/// A plugin makes its own with [`Error::msg`], or from a `String` or
/// `&str` through `?` and `into()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    context: Option<String>,
    message: String,
    hint: Option<String>,
}

impl Error {
    /// An error of `kind` with `message`.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            context: None,
            message: message.into(),
            hint: None,
        }
    }

    /// The plugin's own error, of kind [`ErrorKind::Other`].
    ///
    /// ```
    /// let error = wisp_sdk::Error::msg(format!("no tests in {}", "/p/src"));
    /// assert_eq!(error.to_string(), "no tests in /p/src");
    /// ```
    pub fn msg(message: impl fmt::Display) -> Self {
        Self::new(ErrorKind::Other, message.to_string())
    }

    /// A refusal for `capability` (such as `workspace:read`), with the
    /// `hint` that says what to add to `wisp-plugin.toml`.
    pub fn missing_capability(capability: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            hint: Some(hint.into()),
            ..Self::new(ErrorKind::MissingCapability, capability)
        }
    }

    /// Puts `context` in front of the error, such as the call that failed
    /// (`process.spawn`) or what the plugin was doing (`reading jest.config.js`).
    /// Contexts stack, the outermost first.
    pub fn context(mut self, context: impl Into<String>) -> Self {
        let context = context.into();
        self.context = Some(match self.context.take() {
            Some(inner) => format!("{context}: {inner}"),
            None => context,
        });
        self
    }

    /// What went wrong.
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The text the error carries, without its context: for a missing
    /// capability, the capability.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The capability a refused call needed, such as `process:jest`.
    pub fn capability(&self) -> Option<&str> {
        (self.kind == ErrorKind::MissingCapability).then_some(self.message.as_str())
    }

    /// For a missing capability, what to add to `wisp-plugin.toml`.
    pub fn hint(&self) -> Option<&str> {
        self.hint.as_deref()
    }

    /// The error of the host call `call`.
    pub(crate) fn host(call: &str, error: wit::Error) -> Self {
        Self::from(error).context(call)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(context) = &self.context {
            write!(f, "{context}: ")?;
        }
        let message = &self.message;
        match self.kind {
            ErrorKind::MissingCapability => {
                write!(f, "missing capability `{message}`")?;
                match &self.hint {
                    Some(hint) => write!(f, ": {hint}"),
                    None => Ok(()),
                }
            }
            ErrorKind::InvalidArgument => write!(f, "invalid argument: {message}"),
            ErrorKind::NotFound => write!(f, "not found: {message}"),
            ErrorKind::Io => write!(f, "I/O error: {message}"),
            ErrorKind::Unavailable => write!(f, "unavailable: {message}"),
            ErrorKind::Cancelled => write!(f, "cancelled: {message}"),
            ErrorKind::Parse | ErrorKind::Other => f.write_str(message),
        }
    }
}

impl std::error::Error for Error {}

impl From<wit::Error> for Error {
    fn from(error: wit::Error) -> Self {
        match error {
            wit::Error::MissingCapability(missing) => {
                Self::missing_capability(missing.capability, missing.hint)
            }
            wit::Error::InvalidArgument(message) => Self::new(ErrorKind::InvalidArgument, message),
            wit::Error::NotFound(message) => Self::new(ErrorKind::NotFound, message),
            wit::Error::Io(message) => Self::new(ErrorKind::Io, message),
            wit::Error::Unavailable(message) => Self::new(ErrorKind::Unavailable, message),
            wit::Error::Cancelled(message) => Self::new(ErrorKind::Cancelled, message),
            wit::Error::Other(message) => Self::new(ErrorKind::Other, message),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        let kind = match error.kind() {
            std::io::ErrorKind::NotFound => ErrorKind::NotFound,
            _ => ErrorKind::Io,
        };
        Self::new(kind, error.to_string())
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new(ErrorKind::Parse, error.to_string())
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}

impl From<&str> for Error {
    fn from(message: &str) -> Self {
        Self::new(ErrorKind::Other, message)
    }
}

/// Adds context to a failed `Result`, as [`Error::context`] does.
///
/// ```
/// use wisp_sdk::{Context as _, Result};
///
/// fn mode(text: &str) -> Result<u32> {
///     text.parse::<u32>()
///         .map_err(|e| e.to_string())
///         .context("reading the run mode")
/// }
/// assert_eq!(
///     mode("x").unwrap_err().to_string(),
///     "reading the run mode: invalid digit found in string",
/// );
/// ```
pub trait Context<T> {
    /// Puts `context` in front of the error.
    fn context(self, context: impl Into<String>) -> Result<T>;
}

impl<T, E: Into<Error>> Context<T> for std::result::Result<T, E> {
    fn context(self, context: impl Into<String>) -> Result<T> {
        self.map_err(|error| error.into().context(context))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_errors_name_the_call_and_the_fix() {
        let error = Error::host(
            "process.spawn",
            wit::Error::MissingCapability(wit::MissingCapability {
                capability: "process:jest".into(),
                hint: "add \"jest\" to `process` under `[capabilities]` in wisp-plugin.toml".into(),
            }),
        );
        assert_eq!(error.kind(), ErrorKind::MissingCapability);
        assert_eq!(error.capability(), Some("process:jest"));
        assert_eq!(
            error.to_string(),
            "process.spawn: missing capability `process:jest`: \
             add \"jest\" to `process` under `[capabilities]` in wisp-plugin.toml"
        );
        let error = Error::host("process.kill", wit::Error::NotFound("no process 7".into()));
        assert_eq!(error.to_string(), "process.kill: not found: no process 7");
        assert_eq!(error.capability(), None);
    }

    #[test]
    fn every_kind_reads_plainly() {
        let cases = [
            (
                wit::Error::InvalidArgument("bad tag `x`".into()),
                "invalid argument: bad tag `x`",
            ),
            (wit::Error::Io("denied".into()), "I/O error: denied"),
            (
                wit::Error::Unavailable("no editor".into()),
                "unavailable: no editor",
            ),
            (
                wit::Error::Cancelled("stopped".into()),
                "cancelled: stopped",
            ),
            (wit::Error::Other("timed out".into()), "timed out"),
        ];
        for (error, text) in cases {
            assert_eq!(Error::from(error).to_string(), text);
        }
        assert_eq!(Error::from("plain").to_string(), "plain");
    }

    #[test]
    fn contexts_stack_outermost_first() {
        let error = Error::from(std::io::Error::from(std::io::ErrorKind::NotFound))
            .context("fs.read /p/a")
            .context("loading the config");
        assert_eq!(error.kind(), ErrorKind::NotFound);
        assert!(
            error
                .to_string()
                .starts_with("loading the config: fs.read /p/a: not found: "),
            "{error}"
        );
    }
}
