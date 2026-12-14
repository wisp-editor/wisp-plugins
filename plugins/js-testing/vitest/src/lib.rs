//! Use Vitest's own collection and reporter so parameterized cases and
//! configured include/exclude rules agree with the actual test run.
use js_testing::Scratch;
use js_testing::{
    Case, Job, Launch, Mode, Outcome, Provider, Report, Runner, failure, line_coverage,
    literal_pattern, packages,
};
use serde_json::{Value, json};
use std::path::Path;
use wisp_sdk::{
    Result,
    process::{self, Command},
};

struct Vitest;
const ENTRY: &str = "node_modules/vitest/vitest.mjs";

fn args(case: &Case) -> Vec<String> {
    vec![
        "run".into(),
        case.file.display().to_string(),
        "--testNamePattern".into(),
        literal_pattern(&case.selector),
        "--no-file-parallelism".into(),
    ]
}

impl Runner for Vitest {
    const NAME: &'static str = "Vitest";

    async fn discover(root: &Path, job: &Job) -> Result<Vec<Case>> {
        let dirs = packages(root, "vitest")?;
        let mut cases = Vec::new();
        let collector = process::support_file("support/collect.mjs")?;
        for dir in &dirs {
            let result = job
                .capture(
                    Command::new("node")
                        .cwd(dir)
                        .arg(collector.display().to_string()),
                )
                .await?;
            if !result.success {
                return Err(format!("{}: {}", dir.display(), result.stderr).into());
            }
            let rows: Vec<Value> = serde_json::from_str(&result.stdout)?;
            for row in rows {
                let file = Path::new(row["file"].as_str().ok_or("Missing Vitest file.")?);
                if dirs
                    .iter()
                    .any(|other| other != dir && other.starts_with(dir) && file.starts_with(other))
                {
                    continue;
                }
                let titles: Vec<String> = serde_json::from_value(row["titles"].clone())?;
                let line = row["location"]["line"]
                    .as_u64()
                    .unwrap_or(1)
                    .saturating_sub(1);
                let mut case = Case::new(
                    dir,
                    file,
                    &titles.join(" > "),
                    line.try_into().unwrap_or_default(),
                )?;
                case.selector = titles.join(" ");
                cases.push(case);
            }
        }
        Ok(cases)
    }

    async fn run(case: &Case, mode: Mode, job: &Job) -> Result<Report> {
        let mut command = Command::new("node")
            .cwd(&case.dir)
            .arg(ENTRY)
            .args(args(case))
            .arg("--reporter=json");
        let scratch;
        if mode == Mode::Coverage {
            // Keep the runner's cleanup away from the project's reports.
            scratch = Scratch::create()?;
            let reports = scratch.path().join("coverage");
            command = command
                .args([
                    "--coverage",
                    "--coverage.reporter=json",
                    "--coverage.reportOnFailure",
                ])
                .arg(format!("--coverage.reportsDirectory={}", reports.display()));
        } else if mode == Mode::Snapshot {
            command = command.arg("--update");
        }
        let result = job.capture(command).await?;
        let payload: Value = serde_json::from_str(&result.stdout)
            .map_err(|e| format!("Vitest report: {e}\n{}", result.stderr))?;
        let outcome = outcome(case, &payload, result.success)?;
        let coverage = if mode == Mode::Coverage {
            line_coverage(&case.dir, &payload["coverageMap"])?
        } else {
            Vec::new()
        };
        Ok(Report {
            outcome,
            coverage,
            output: result.stderr,
        })
    }

    fn debug(case: &Case) -> Result<Launch> {
        Ok(Launch {
            adapter: "pwa-node",
            config: json!({"request":"launch","cwd":case.dir,
            "program":case.dir.join(ENTRY),"args":args(case),"autoAttachChildProcesses":true,"sourceMaps":true}),
        })
    }
}

fn outcome(case: &Case, payload: &Value, success: bool) -> Result<Outcome> {
    let results = payload["testResults"]
        .as_array()
        .ok_or("Expected Vitest testResults.")?;
    let file = results
        .iter()
        .find(|f| f["name"].as_str().map(Path::new) == Some(&case.file))
        .ok_or("Vitest did not report the selected file.")?;
    let result = file["assertionResults"]
        .as_array()
        .and_then(|tests| tests.iter().find(|t| t["fullName"] == case.selector))
        .ok_or_else(|| {
            format!(
                "Vitest did not report {}. {}",
                case.name,
                file["message"].as_str().unwrap_or_default()
            )
        })?;
    match result["status"].as_str() {
        Some("passed") if success => Ok(Outcome::Passed),
        Some("pending" | "skipped" | "todo") if success => Ok(Outcome::Skipped),
        Some("failed") => {
            let text = result["failureMessages"][0]
                .as_str()
                .unwrap_or("Vitest failed");
            Ok(Outcome::Failed(failure(case, text)))
        }
        _ => Err(format!(
            "Vitest run incomplete. {}",
            file["message"].as_str().unwrap_or_default()
        )
        .into()),
    }
}

wisp_sdk::export!(Provider<Vitest>);

#[test]
fn failure_points_into_the_selected_file() {
    let case = Case::new(Path::new("/p"), Path::new("a.ts"), "nested test", 0).unwrap();
    let result = json!({"testResults":[{"name":"/p/a.ts","assertionResults":[
        {"fullName":"nested test","status":"failed","failureMessages":["expected 4\n at /p/a.ts:7:5"]}]}]});
    let Outcome::Failed(message) = outcome(&case, &result, false).unwrap() else {
        panic!()
    };
    assert_eq!(message.location.unwrap().range.unwrap().start.line, 6);
    assert!(outcome(&case, &json!({"testResults":[]}), true).is_err());
}
