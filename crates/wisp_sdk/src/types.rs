//! Places in files, which every package shares: [`Position`], [`Range`]
//! and [`Location`].

use std::path::Path;

pub use crate::bindings::wisp::types::types::{Location, Position, Range};

impl Position {
    /// A place at `line` and `column`, both starting at 0. `column` counts
    /// UTF-8 bytes. Jest and most tools print both starting at 1: subtract
    /// 1 from each.
    ///
    /// ```
    /// use wisp_sdk::Position;
    ///
    /// // Jest's "sum.test.ts:4:19".
    /// let at = Position::new(4 - 1, 19 - 1);
    /// assert_eq!((at.line, at.column), (3, 18));
    /// ```
    pub fn new(line: u32, column: u32) -> Self {
        Self { line, column }
    }
}

impl Range {
    /// The text from `start` up to, not including, `end`.
    pub fn new(start: Position, end: Position) -> Self {
        Self { start, end }
    }

    /// An empty range at `at`: a caret.
    pub fn point(at: Position) -> Self {
        Self { start: at, end: at }
    }

    /// Whole lines `first` through `last`, both starting at 0: from the
    /// start of `first` to the start of the line after `last`.
    ///
    /// ```
    /// use wisp_sdk::{Position, Range};
    ///
    /// let range = Range::lines(2, 4);
    /// assert_eq!(range.start, Position::new(2, 0));
    /// assert_eq!(range.end, Position::new(5, 0));
    /// ```
    pub fn lines(first: u32, last: u32) -> Self {
        Self {
            start: Position::new(first, 0),
            end: Position::new(last.saturating_add(1), 0),
        }
    }
}

impl Location {
    /// A whole file, at its absolute path.
    ///
    /// ```
    /// use wisp_sdk::Location;
    ///
    /// assert_eq!(Location::file("/p/src/sum.ts").range, None);
    /// ```
    pub fn file(path: impl AsRef<Path>) -> Self {
        Self {
            path: path.as_ref().to_string_lossy().into_owned(),
            range: None,
        }
    }

    /// A range in the file at `path`.
    pub fn at(path: impl AsRef<Path>, range: Range) -> Self {
        Self {
            range: Some(range),
            ..Self::file(path)
        }
    }
}
