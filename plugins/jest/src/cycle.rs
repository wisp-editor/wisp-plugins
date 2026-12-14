//! Watch cycles: `jest --watch` and `--watchAll` print nothing when a cycle
//! starts (their output is a pipe), so the plugin adds a reporter of its own
//! that announces each cycle, as vscode-jest's does. A cycle is a run from
//! the reporter's start line until Jest writes its results; a cycle in which
//! Jest finds no tests, such as an idle `--watch` in a clean git tree, is no
//! run. The reporter also names each test file as Jest starts it, so a run
//! whose files Jest picks (a watch cycle, `--findRelatedTests`) can mark the
//! file's tests running.

/// The reporter's file name in the plugin's scratch folder. `.cjs` loads as
/// CommonJS in an ES module project too.
pub const REPORTER_FILE: &str = "wisp-jest-reporter.cjs";

/// The reporter: one line on stderr when a run starts, one as each test file
/// starts and one when the run completes, with vscode-jest's texts for the
/// first and the last.
pub const REPORTER: &str = r#"// Written by Wisp's Jest plugin: tells the plugin when a run starts and ends, and which test files it starts.
class WispJestReporter {
  onRunStart(results) {
    process.stderr.write(`onRunStart: numTotalTestSuites: ${results.numTotalTestSuites}\n`);
  }
  onTestFileStart(test) {
    process.stderr.write(`onTestFileStart: ${test.path}\n`);
  }
  onRunComplete(_contexts, results) {
    const error = results.runExecError;
    process.stderr.write(error ? `onRunComplete: execError: ${error.message}\n` : "onRunComplete\n");
  }
  getLastError() {
    return undefined;
  }
}
module.exports = WispJestReporter;
"#;

const START: &str = "onRunStart: numTotalTestSuites:";
const COMPLETE: &str = "onRunComplete";
const EXEC_ERROR: &str = "onRunComplete: execError:";
const FILE_START: &str = "onTestFileStart: ";
const RESULTS: &str = "Test results written to";

/// What one line of the watcher's output means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// A cycle with tests to run starts: a run opens. A run still open
    /// ends first.
    Begin,
    /// A test file of the open cycle starts: `started_file` reads which.
    Started,
    /// Output of the open cycle.
    Output,
    /// The open cycle wrote its results: read them and end the run.
    End,
    /// Jest's own text outside a cycle, such as "No tests found related to
    /// files changed since last commit.", for the log.
    Idle,
    /// The reporter's own line, or a blank line outside a cycle.
    Quiet,
}

/// Follows the watcher's output line by line.
#[derive(Debug, Default)]
pub struct Cycles {
    open: bool,
}

impl Cycles {
    pub fn step(&mut self, line: &str) -> Step {
        let line = line.trim_end_matches('\r');
        if started_file(line).is_some() {
            return if self.open {
                Step::Started
            } else {
                Step::Quiet
            };
        }
        if let Some(count) = line.strip_prefix(START) {
            // An unreadable count counts as tests, so a run still opens.
            if !matches!(count.trim().parse::<u64>(), Ok(0)) {
                self.open = true;
                return Step::Begin;
            }
            return Step::Quiet;
        }
        if line.starts_with(EXEC_ERROR) {
            return if self.open { Step::Output } else { Step::Idle };
        }
        if line.starts_with(COMPLETE) {
            return Step::Quiet;
        }
        if line.starts_with(RESULTS) && self.open {
            self.open = false;
            return Step::End;
        }
        match (
            self.open,
            line.trim().is_empty() || line.starts_with(RESULTS),
        ) {
            (true, _) => Step::Output,
            (false, true) => Step::Quiet,
            (false, false) => Step::Idle,
        }
    }
}

/// The test file the reporter's line says Jest started, by absolute path.
pub fn started_file(line: &str) -> Option<&str> {
    line.trim_end_matches('\r')
        .strip_prefix(FILE_START)
        .filter(|path| !path.is_empty())
}

/// What one line of a run with the plugin's reporter means, outside watch
/// mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunLine<'a> {
    /// Jest started this test file.
    Started(&'a str),
    /// The reporter's start or end line, which the run's output leaves out.
    Quiet,
    /// The run's output, an exec error included.
    Output,
}

pub fn run_line(line: &str) -> RunLine<'_> {
    if let Some(path) = started_file(line) {
        return RunLine::Started(path);
    }
    let line = line.trim_end_matches('\r');
    if line.starts_with(EXEC_ERROR) {
        return RunLine::Output;
    }
    if line.starts_with(START) || line == COMPLETE {
        return RunLine::Quiet;
    }
    RunLine::Output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(lines: &[&str]) -> Vec<Step> {
        let mut cycles = Cycles::default();
        lines.iter().map(|l| cycles.step(l)).collect()
    }

    #[test]
    fn a_cycle_that_finds_no_tests_is_no_run() {
        // What Jest 30.5.2 prints with `--watch` in a clean git tree.
        let idle = [
            "No tests found related to files changed since last commit.",
            "onRunStart: numTotalTestSuites: 0",
            "onRunComplete",
            "Test results written to: ../scratch/jest-watch-2.json",
            "",
        ];
        assert_eq!(
            steps(&idle),
            [
                Step::Idle,
                Step::Quiet,
                Step::Quiet,
                Step::Quiet,
                Step::Quiet
            ]
        );
    }

    #[test]
    fn a_cycle_with_tests_is_a_run_until_its_results() {
        let cycle = [
            "onRunStart: numTotalTestSuites: 3",
            "PASS src/snap.test.js",
            "",
            "onRunComplete",
            "Ran all test suites related to changed files.",
            "Test results written to: ../scratch/jest-watch-2.json",
            "",
            "onRunStart: numTotalTestSuites: 1\r",
        ];
        assert_eq!(
            steps(&cycle),
            [
                Step::Begin,
                Step::Output,
                Step::Output,
                Step::Quiet,
                Step::Output,
                Step::End,
                Step::Quiet,
                Step::Begin
            ]
        );
    }

    #[test]
    fn an_exec_error_is_output_of_its_cycle() {
        let cycle = [
            "onRunStart: numTotalTestSuites: 2",
            "onRunComplete: execError: boom",
            "Test results written to: r.json",
        ];
        assert_eq!(steps(&cycle), [Step::Begin, Step::Output, Step::End]);
        assert_eq!(steps(&["onRunComplete: execError: boom"]), [Step::Idle]);
    }

    #[test]
    fn a_start_without_a_count_still_opens_a_run() {
        assert_eq!(steps(&["onRunStart: numTotalTestSuites: ?"]), [Step::Begin]);
    }

    #[test]
    fn a_started_file_marks_only_inside_a_cycle() {
        let cycle = [
            "onTestFileStart: /p/src/sum.test.js",
            "onRunStart: numTotalTestSuites: 2",
            "onTestFileStart: /p/src/sum.test.js\r",
            "PASS src/sum.test.js",
            "onTestFileStart: /p/src/mul.test.js",
        ];
        assert_eq!(
            steps(&cycle),
            [
                Step::Quiet,
                Step::Begin,
                Step::Started,
                Step::Output,
                Step::Started
            ]
        );
        assert_eq!(
            started_file("onTestFileStart: /p/src/sum.test.js\r"),
            Some("/p/src/sum.test.js")
        );
        assert_eq!(started_file("onTestFileStart: "), None);
        assert_eq!(started_file("PASS src/sum.test.js"), None);
    }

    #[test]
    fn a_runs_reporter_lines() {
        // What Jest 30.5.2 prints with `--findRelatedTests` and the reporter.
        let run = [
            "onRunStart: numTotalTestSuites: 1",
            "onTestFileStart: /p/src/sum.test.js",
            "FAIL src/sum.test.js",
            "onRunComplete",
            "onRunComplete: execError: boom",
            "Ran all test suites related to files matching /p/src/sum.js.",
        ];
        let lines: Vec<RunLine> = run.iter().map(|l| run_line(l)).collect();
        assert_eq!(
            lines,
            [
                RunLine::Quiet,
                RunLine::Started("/p/src/sum.test.js"),
                RunLine::Output,
                RunLine::Quiet,
                RunLine::Output,
                RunLine::Output,
            ]
        );
    }
}
