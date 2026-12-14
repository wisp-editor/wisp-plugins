use super::Kind;
use crate::{Case, Outcome, Output, Report, failure, local_path};
use serde_json::Value;
use std::path::Path;
use wisp_sdk::{Result, testing::FileCoverage};

pub(super) fn mocha(case: &Case, result: Output, data: &str) -> Result<Report> {
    let output = format!("{}{}", result.stdout, result.stderr);
    let report: Value = serde_json::from_str(data)?;
    if report["tests"][0]["fullTitle"] != case.selector || report["stats"]["tests"] != 1 {
        return Err(format!("Mocha did not select exactly one test.\n{output}").into());
    }
    let outcome = if !result.success || report["stats"]["failures"] != 0 {
        Outcome::Failed(failure(
            case,
            report["failures"][0]["err"]["stack"]
                .as_str()
                .unwrap_or(&output),
        ))
    } else if report["stats"]["pending"] == 1 {
        Outcome::Skipped
    } else if report["stats"]["passes"] == 1 {
        Outcome::Passed
    } else {
        return Err("Missing Mocha outcome.".into());
    };
    Ok(Report {
        outcome,
        output,
        coverage: vec![],
    })
}

pub(super) fn parse(kind: Kind, case: &Case, result: Output) -> Result<Report> {
    let output = format!("{}{}", result.stdout, result.stderr);
    let detail = match kind {
        Kind::Mocha => return Err("Missing Mocha JSON report.".into()),
        Kind::Node | Kind::Deno => {
            let selected = if kind == Kind::Deno {
                let mut rows = result
                    .stdout
                    .lines()
                    .filter_map(|s| s.strip_prefix("ok ").or_else(|| s.strip_prefix("not ok ")));
                let mut plans = result.stdout.lines().filter(|s| s.starts_with("1.."));
                rows.next().and_then(|s| s.strip_prefix("1 - ")) == Some(case.name.as_str())
                    && rows.next().is_none()
                    && plans.next() == Some("1..1")
                    && plans.next().is_none()
            } else {
                output.lines().any(|line| {
                    let row = line.trim_start();
                    let Some((_, name)) = row
                        .strip_prefix("ok ")
                        .or_else(|| row.strip_prefix("not ok "))
                        .and_then(|s| s.split_once(" - "))
                    else {
                        return false;
                    };
                    case.name == name || case.name.ends_with(&format!(" > {name}"))
                })
            };
            if !selected || (kind == Kind::Node && !output.lines().any(|l| l == "# tests 1")) {
                return Err(format!("Expected one matching TAP result.\n{output}").into());
            }
            output
                .lines()
                .find_map(|line| {
                    let data: Value = serde_json::from_str(line.trim()).ok()?;
                    Some(data["message"].as_str()?.to_owned())
                })
                .unwrap_or_else(|| output.clone())
        }
        Kind::Bun => {
            if !output
                .lines()
                .any(|line| line.starts_with("Ran 1 test across "))
                || !output.lines().any(|line| {
                    line.strip_prefix("(pass) ")
                        .or_else(|| line.strip_prefix("(fail) "))
                        .is_some_and(|s| {
                            s == case.name || s.starts_with(&format!("{} [", case.name))
                        })
                })
            {
                return Err(format!("Expected exactly one matching Bun test.\n{output}").into());
            }
            output.clone()
        }
    };
    let outcome = if result.success {
        Outcome::Passed
    } else {
        Outcome::Failed(failure(case, &detail))
    };
    Ok(Report {
        outcome,
        coverage: vec![],
        output,
    })
}

pub(super) fn lcov(dir: &Path, text: &str) -> Vec<FileCoverage> {
    let mut files = Vec::new();
    let mut current = None;
    for row in text.lines() {
        if let Some(path) = row.strip_prefix("SF:") {
            current = local_path(dir, Path::new(path)).ok().map(FileCoverage::new);
        } else if row == "end_of_record" {
            if let Some(file) = current.take() {
                files.push(file);
            }
        } else if let Some(fields) = row.strip_prefix("DA:") {
            let mut fields = fields.split(',');
            if let (Some(line), Some(hits)) = (
                fields
                    .next()
                    .and_then(|s| s.parse::<u32>().ok())
                    .and_then(|n| n.checked_sub(1)),
                fields.next().and_then(|s| s.parse().ok()),
            ) && let Some(file) = current.take()
            {
                current = Some(file.line(line, hits));
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;
    fn output(stdout: &str) -> Output {
        Output {
            stdout: stdout.to_owned(),
            stderr: String::new(),
            success: true,
        }
    }
    #[test]
    fn deno_rejects_multiple_or_wrong_results() {
        let case = Case::new(Path::new("/p"), Path::new("test.ts"), "a", 1).unwrap();
        for stdout in [
            "ok 1 - a\nok 2 - b\n1..2",
            "ok 1 - b\n1..1",
            "ok 1 - a\n1..2",
        ] {
            assert!(parse(Kind::Deno, &case, output(stdout)).is_err());
        }
    }
    #[test]
    fn mocha_pending_is_skipped_even_when_the_test_prints_output() {
        let case = Case::new(Path::new("/p"), Path::new("test.js"), "a", 0).unwrap();
        let report = mocha(
            &case,
            output("noise"),
            r#"{"stats":{"tests":1,"failures":0,"pending":1},"tests":[{"fullTitle":"a"}]}"#,
        )
        .unwrap();
        assert!(matches!(report.outcome, Outcome::Skipped));
        assert_eq!(report.output, "noise");
    }

    #[test]
    fn coverage_filters_outside_paths_and_converts_lines() {
        let files = lcov(
            Path::new("/app"),
            "SF:lib.js\nDA:2,7\nend_of_record\nSF:../other.js\nDA:1,0\nend_of_record",
        );
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].lines[0].line, 1);
        assert_eq!(files[0].lines[0].hits, 7);
    }
    #[test]
    fn a_zero_exit_with_no_tests_is_not_a_pass() {
        for kind in [Kind::Mocha, Kind::Node, Kind::Deno, Kind::Bun] {
            let case = Case::new(Path::new("/p"), Path::new("test.ts"), "x", 1).unwrap();
            let result = Output {
                stdout: "{}".into(),
                stderr: String::new(),
                success: true,
            };
            assert!(parse(kind, &case, result).is_err());
        }
    }
}
