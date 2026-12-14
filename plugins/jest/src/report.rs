//! Jest's `--json` report: results, failure messages and coverage.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;

#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    #[serde(default)]
    pub test_results: Vec<FileResult>,
    #[serde(default)]
    pub coverage_map: Option<BTreeMap<String, Value>>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FileResult {
    /// The test file's absolute path.
    pub name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub assertion_results: Vec<Assertion>,
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Assertion {
    #[serde(default)]
    pub ancestor_titles: Vec<String>,
    pub title: String,
    pub status: String,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub failure_messages: Vec<String>,
    #[serde(default)]
    pub failure_details: Vec<Value>,
    #[serde(default)]
    pub location: Option<Loc>,
}

/// Jest's place, 1-based line and column.
#[derive(Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loc {
    pub line: u32,
    pub column: u32,
}

impl Assertion {
    /// The name `--testNamePattern` matches: the describe titles and the
    /// test's, joined by spaces.
    pub fn full(&self) -> String {
        let mut parts = self.ancestor_titles.clone();
        parts.push(self.title.clone());
        parts.join(" ")
    }

    /// The location's 0-based line.
    pub fn line(&self) -> Option<u32> {
        self.location.map(|l| l.line.saturating_sub(1))
    }
}

pub fn parse(bytes: &[u8]) -> Result<Report, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("Jest's report can't be read: {e}"))
}

/// A test's outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    Skipped,
}

pub fn outcome(status: &str) -> Outcome {
    match status {
        "passed" => Outcome::Passed,
        "failed" => Outcome::Failed,
        _ => Outcome::Skipped,
    }
}

/// What runs have said about one test file, for the status item's count.
/// A newer result replaces an older one: each test keeps its latest state,
/// and the file its latest own result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileStates {
    /// Each test's latest outcome, by full name.
    tests: BTreeMap<String, Outcome>,
    /// The file's latest own result: `Some(true)` when Jest failed it
    /// outside its tests (it didn't run, or a hook failed), `Some(false)`
    /// when it ran without that, `None` before any run reported it.
    errored: Option<bool>,
}

impl FileStates {
    /// Takes a newer report of the file. `failed` is Jest's status for the
    /// file, `whole` whether the run ran all of its tests, and `tests` the
    /// outcomes of the tests it ran, by full name. A whole run replaces the
    /// tests' states when it reports tests; a partial one sets the states of
    /// those it ran, and the rest keep theirs.
    pub fn update(&mut self, failed: bool, whole: bool, tests: Vec<(String, Outcome)>) {
        if whole && !tests.is_empty() {
            self.tests.clear();
        }
        let failed_test = tests.iter().any(|(_, o)| *o == Outcome::Failed);
        self.tests.extend(tests);
        self.errored = Some(failed && !failed_test);
    }

    /// The file's count: failed when a test's latest state is failed or the
    /// file's latest own result is an error, passed when it has run and no
    /// known test failed (skipped tests don't count against it), and `None`
    /// while unknown.
    pub fn outcome(&self) -> Option<Outcome> {
        if self.errored == Some(true) || self.tests.values().any(|o| *o == Outcome::Failed) {
            Some(Outcome::Failed)
        } else {
            self.errored.map(|_| Outcome::Passed)
        }
    }
}

/// Removes ANSI escape sequences.
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// A message up to its stack trace, the first line that starts with
/// `at `, without the indentation Jest gives a file's message.
pub fn without_stack(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .take_while(|l| !l.trim_start().starts_with("at "))
        .collect();
    let indent = lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let lines: Vec<&str> = lines
        .iter()
        .map(|l| l.get(indent..).unwrap_or(l.trim_start()))
        .collect();
    lines.join("\n").trim().to_owned()
}

/// A stack frame: an absolute file and a 0-based place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub path: String,
    pub line: u32,
    pub column: u32,
}

/// The frames of a stack trace in the project, outside `node_modules`,
/// innermost first.
pub fn frames(message: &str, project_root: &str) -> Vec<Frame> {
    let mut out = Vec::new();
    for line in message.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("at ") else {
            continue;
        };
        let place = match (rest.rfind('('), rest.ends_with(')')) {
            (Some(open), true) => &rest[open + 1..rest.len() - 1],
            _ => rest,
        };
        let mut parts = place.rsplitn(3, ':');
        let (Some(column), Some(row), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let (Ok(column), Ok(row)) = (column.parse::<u32>(), row.parse::<u32>()) else {
            continue;
        };
        if !path.starts_with(project_root) || path.contains("/node_modules/") {
            continue;
        }
        out.push(Frame {
            path: path.to_owned(),
            line: row.saturating_sub(1),
            column: column.saturating_sub(1),
        });
    }
    out
}

/// What the details pane shows as a diff: a matcher's expected and actual
/// values, when it reports both.
pub fn diff(detail: Option<&Value>) -> Option<(String, String)> {
    let result = detail?.get("matcherResult")?;
    let expected = result.get("expected")?;
    let actual = result.get("actual")?;
    let show = |value: &Value| match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    Some((show(expected), show(actual)))
}

pub use js_istanbul::coverage;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_report() {
        let report = parse(br#"{"testResults":[{"name":"/p/a.test.js","status":"failed","message":"",
            "assertionResults":[{"ancestorTitles":["sum"],"title":"adds","status":"failed","duration":2,
            "failureMessages":["Error: boom\n    at Object.toBe (/p/a.test.js:9:23)\n    at x (/p/node_modules/j.js:1:1)"],
            "failureDetails":[{"matcherResult":{"expected":3,"actual":2}}],"location":{"line":8,"column":3}}]}]}"#).unwrap();
        let test = &report.test_results[0].assertion_results[0];
        assert_eq!(test.full(), "sum adds");
        assert_eq!(test.line(), Some(7));
        assert_eq!(outcome(&test.status), Outcome::Failed);
        assert_eq!(
            frames(&test.failure_messages[0], "/p"),
            vec![Frame {
                path: "/p/a.test.js".into(),
                line: 8,
                column: 22
            }]
        );
        assert_eq!(
            diff(test.failure_details.first()),
            Some(("3".into(), "2".into()))
        );
        assert!(parse(b"not json").is_err());
    }

    #[test]
    fn cuts_the_stack() {
        let text = "  ● Test suite failed to run\n\n    SyntaxError: bad\n\n      at parse (node_modules/p.js:1:1)\n      at x";
        assert_eq!(
            without_stack(text),
            "● Test suite failed to run\n\n  SyntaxError: bad"
        );
    }

    #[test]
    fn strips_colors() {
        assert_eq!(strip_ansi("\x1b[31mred\x1b[39m text"), "red text");
    }

    #[test]
    fn istanbul_lines_and_branches() {
        let file = json!({
            "statementMap": {"0": {"start": {"line": 2}}, "1": {"start": {"line": 5}}, "2": {"start": {"line": 5}}, "3": {"start": {"line": 6}}},
            "s": {"0": 4, "1": 2, "2": 0, "3": 0},
            "branchMap": {"0": {"line": 5, "locations": [{"start": {"line": 5}}, {"start": {}}]}},
            "b": {"0": [0, 2]}
        });
        let coverage = coverage(&file);
        assert_eq!(
            coverage.lines.into_iter().collect::<Vec<_>>(),
            vec![(1, 4), (4, 2), (5, 0)]
        );
        assert_eq!(coverage.branches, vec![(4, false), (4, true)]);
    }

    fn states(list: &[(&str, Outcome)]) -> Vec<(String, Outcome)> {
        list.iter()
            .map(|(name, o)| ((*name).to_owned(), *o))
            .collect()
    }

    #[test]
    fn a_file_count_follows_its_tests_latest_states() {
        use Outcome::{Failed, Passed, Skipped};
        let mut file = FileStates::default();
        assert_eq!(file.outcome(), None);
        // A file run: one test fails, the rest pass or are skipped.
        file.update(
            true,
            true,
            states(&[("a", Passed), ("b", Failed), ("c", Skipped)]),
        );
        assert_eq!(file.outcome(), Some(Failed));
        // Running the failed test alone, now passing, passes the file.
        file.update(false, false, states(&[("b", Passed)]));
        assert_eq!(file.outcome(), Some(Passed));
        // A partial run that fails a test fails the file again.
        file.update(true, false, states(&[("a", Failed)]));
        assert_eq!(file.outcome(), Some(Failed));
        // The file doesn't compile: an error, and the tests keep their states.
        file.update(true, true, Vec::new());
        assert_eq!(file.outcome(), Some(Failed));
        // A newer one-test run replaces the error; `a` still failed last.
        file.update(false, false, states(&[("b", Passed)]));
        assert_eq!(file.outcome(), Some(Failed));
        file.update(false, false, states(&[("a", Passed)]));
        assert_eq!(file.outcome(), Some(Passed));
        // A whole run drops tests it no longer reports.
        file.update(true, true, states(&[("gone", Failed)]));
        file.update(false, true, states(&[("a", Passed)]));
        assert_eq!(file.outcome(), Some(Passed));
    }

    #[test]
    fn a_file_errored_outside_its_tests_counts_failed() {
        let mut file = FileStates::default();
        // A one-test run of a file that doesn't compile.
        file.update(true, false, Vec::new());
        assert_eq!(file.outcome(), Some(Outcome::Failed));
        // A hook failed while every test it ran passed.
        let mut hook = FileStates::default();
        hook.update(true, true, states(&[("a", Outcome::Passed)]));
        assert_eq!(hook.outcome(), Some(Outcome::Failed));
        // Every test skipped: Jest passes the file, and so does the count.
        let mut skipped = FileStates::default();
        skipped.update(false, true, states(&[("a", Outcome::Skipped)]));
        assert_eq!(skipped.outcome(), Some(Outcome::Passed));
    }
}
