//! The plugin's commands and the context values its `when` conditions read
//! (`wisp:commands`). Needs no capability.
//!
//! Commands are declared under `[[commands]]` in `wisp-plugin.toml`, and
//! each run arrives at [`Plugin::command`](crate::Plugin::command) with an
//! [`Invocation`]. Context values are declared under `[context.<name>]`
//! and set with [`set_context`]:
//!
//! ```no_run
//! use wisp_sdk::commands;
//!
//! # fn modes() -> wisp_sdk::Result<()> {
//! commands::set_context("watching", true)?;
//! commands::set_context("run-mode", "watch")?;
//! # Ok(())
//! # }
//! ```

use serde::de::DeserializeOwned;

use crate::{
    Error, ErrorKind, Position, Result,
    bindings::{exports::wisp::commands::events, wisp::commands::host},
    host::inside_wisp,
    json,
};

pub use events::{Invocation, ViewRow};
pub use host::ContextValue;

/// Sets a context value declared under `[context.<name>]`, which menu and
/// key conditions read from then on in this window. A `bool` sets a
/// `type = "bool"` value, a string a `type = "string"` one. Fails with
/// [`ErrorKind::InvalidArgument`] for an undeclared name, a value of the
/// wrong type, or a string not among the declared `values`.
pub fn set_context(name: &str, value: impl Into<ContextValue>) -> Result<()> {
    inside_wisp("commands.set-context");
    host::set_context(name, &value.into())
        .map_err(|e| Error::from(e).context(format!("commands.set-context `{name}`")))
}

impl From<bool> for ContextValue {
    fn from(value: bool) -> Self {
        Self::Flag(value)
    }
}

impl From<&str> for ContextValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

impl From<String> for ContextValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl Invocation {
    /// An invocation with nothing in it, as the palette sends without an
    /// editor. For tests of a plugin's command handling.
    pub fn empty() -> Self {
        Self {
            location: None,
            test_item: None,
            args: None,
            view_row: None,
        }
    }

    /// The file the command acted on, if Wisp knows one.
    pub fn path(&self) -> Option<&str> {
        self.location
            .as_ref()
            .map(|location| location.path.as_str())
    }

    /// The caret or line the command acted on: the editor's caret, or a
    /// test's line from the gutter. Lines and columns start at 0.
    pub fn position(&self) -> Option<Position> {
        self.location.as_ref()?.range.map(|range| range.start)
    }

    /// The arguments a key binding gave the command, as `T`, or `None`
    /// without any. Fails with [`ErrorKind::Parse`] naming the key path
    /// when they don't fit `T`.
    ///
    /// ```
    /// use wisp_sdk::commands::Invocation;
    ///
    /// let invocation = Invocation {
    ///     args: Some(r#"{"watch": true}"#.into()),
    ///     ..Invocation::empty()
    /// };
    /// #[derive(serde::Deserialize)]
    /// struct Args {
    ///     watch: bool,
    /// }
    /// let args: Args = invocation.args().unwrap().unwrap();
    /// assert!(args.watch);
    /// ```
    pub fn args<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        self.args
            .as_deref()
            .map(|text| {
                json::parse(text).map_err(|message| {
                    Error::new(ErrorKind::Parse, message).context("the command's arguments")
                })
            })
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Location, Range};

    #[test]
    fn invocations_expose_their_place_and_arguments() {
        let caret = Position { line: 9, column: 2 };
        let invocation = Invocation {
            location: Some(Location {
                path: "/p/a.test.ts".into(),
                range: Some(Range {
                    start: caret,
                    end: caret,
                }),
            }),
            test_item: None,
            args: Some("[1, 2]".into()),
            view_row: None,
        };
        assert_eq!(invocation.path(), Some("/p/a.test.ts"));
        assert_eq!(invocation.position(), Some(caret));
        assert_eq!(invocation.args::<Vec<u8>>().unwrap(), Some(vec![1, 2]));
        assert_eq!(
            invocation.args::<String>().unwrap_err().to_string(),
            "the command's arguments: invalid type: sequence, expected a string"
        );
        assert_eq!(Invocation::empty().args::<u8>().unwrap(), None);
    }

    #[test]
    fn context_values_come_from_bools_and_strings() {
        assert_eq!(ContextValue::from(true), ContextValue::Flag(true));
        assert_eq!(
            ContextValue::from("watch"),
            ContextValue::Text("watch".into())
        );
    }
}
