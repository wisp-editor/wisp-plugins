//! Each component binds one runner at build time. CLI arguments are passed
//! directly to the approved runtime in the test file's package.
mod discovery;
mod results;

use crate::{Case, Job, Launch, Mode, Report, Runner, Scratch, literal_pattern};
use serde_json::json;
use std::path::Path;
use wisp_sdk::{Result, process::Command};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mocha,
    Node,
    Bun,
    Deno,
}

macro_rules! provider {
    ($name:ident, $kind:ident, $label:literal) => {
        pub struct $name;
        impl Runner for $name {
            const NAME: &'static str = $label;
            async fn discover(root: &Path, _: &Job) -> Result<Vec<Case>> {
                discovery::collect(Kind::$kind, root)
            }
            async fn run(case: &Case, mode: Mode, job: &Job) -> Result<Report> {
                execute(Kind::$kind, case, mode, job).await
            }
            fn debug(case: &Case) -> Result<Launch> {
                Ok(launch(Kind::$kind, case))
            }
        }
    };
}
provider!(Mocha, Mocha, "Mocha");
provider!(NodeTest, Node, "Node Test Runner");
provider!(BunTest, Bun, "Bun Test");
provider!(DenoTest, Deno, "Deno Test");

const MOCHA: &str = "node_modules/mocha/bin/mocha.js";

impl Kind {
    fn runtime(self) -> &'static str {
        match self {
            Self::Mocha | Self::Node => "node",
            Self::Bun => "bun",
            Self::Deno => "deno",
        }
    }
    fn flags(self, case: &Case) -> Vec<String> {
        let name = literal_pattern(&case.selector);
        match self {
            Self::Mocha => vec!["--grep".into(), name, "--reporter=json".into()],
            Self::Node => vec![
                "--test".into(),
                "--test-isolation=none".into(),
                "--test-reporter=tap".into(),
                format!("--test-name-pattern={name}"),
            ],
            Self::Bun => vec![format!("--test-name-pattern={name}")],
            Self::Deno => vec!["--reporter=tap".into(), format!("--filter=/{name}/")],
        }
    }
}

fn launch(kind: Kind, case: &Case) -> Launch {
    let mut flags = kind.flags(case);
    // Deno suppresses the inspector address with a TAP reporter.
    if kind == Kind::Deno {
        flags.retain(|flag| flag != "--reporter=tap");
    }
    let mut config = json!({"request":"launch","cwd":case.dir,"program":case.file});
    let adapter = match kind {
        Kind::Mocha => {
            config["program"] = json!(case.dir.join(MOCHA));
            flags.push(case.file.display().to_string());
            config["args"] = json!(flags);
            "pwa-node"
        }
        Kind::Node => {
            config["runtimeArgs"] = json!(flags);
            "pwa-node"
        }
        Kind::Bun | Kind::Deno => {
            config["runtime"] = json!(kind.runtime());
            config["testMode"] = json!(true);
            config["runtimeArgs"] = json!(flags);
            "js-inspector"
        }
    };
    Launch { adapter, config }
}

async fn execute(kind: Kind, case: &Case, mode: Mode, job: &Job) -> Result<Report> {
    let mut command = Command::new(kind.runtime())
        .cwd(&case.dir)
        .env("NO_COLOR", "1");
    let scratch = (mode == Mode::Coverage || kind == Kind::Mocha)
        .then(Scratch::create)
        .transpose()?;
    let reports = scratch
        .as_ref()
        .filter(|_| mode == Mode::Coverage)
        .map(|s| s.path().join("reports"));
    if kind == Kind::Mocha {
        if let Some(dir) = &reports {
            command = command
                .args(["node_modules/c8/bin/c8.js", "--reporter=lcovonly"])
                .arg(format!("--reports-dir={}", dir.display()))
                .arg("node");
        }
        command = command.arg(MOCHA);
    } else if kind != Kind::Node {
        command = command.arg("test");
    }
    command = command.args(kind.flags(case));
    if let Some(dir) = &reports {
        command = match kind {
            Kind::Mocha => command,
            Kind::Node => command
                .args([
                    "--experimental-test-coverage",
                    "--test-reporter-destination=stdout",
                    "--test-reporter=lcov",
                ])
                .arg(format!("--test-reporter-destination={}", dir.display())),
            Kind::Bun => command
                .args(["--coverage", "--coverage-reporter=lcov"])
                .arg(format!("--coverage-dir={}", dir.display())),
            Kind::Deno => command
                .arg("--coverage-raw-data-only")
                .arg(format!("--coverage={}", dir.display())),
        };
    }
    let mocha_file = scratch
        .as_ref()
        .filter(|_| kind == Kind::Mocha)
        .map(|s| s.path().join("result.json"));
    if let Some(path) = &mocha_file {
        command = command
            .arg("--reporter-option")
            .arg(format!("output={}", path.display()));
    }
    let output = job
        .capture(command.arg(case.file.display().to_string()))
        .await?;
    let mut report = if let Some(path) = mocha_file {
        let data = std::fs::read_to_string(path)
            .map_err(|e| format!("Mocha report: {e}\n{}", output.stderr))?;
        results::mocha(case, output, &data)?
    } else {
        results::parse(kind, case, output)?
    };
    if let Some(dir) = reports {
        let data = match kind {
            Kind::Deno => {
                let result = job
                    .capture(
                        Command::new("deno")
                            .cwd(&case.dir)
                            .args(["coverage", "--lcov"])
                            .arg(dir.display().to_string()),
                    )
                    .await?;
                if !result.success {
                    return Err(result.stderr.into());
                }
                result.stdout
            }
            Kind::Mocha | Kind::Bun => std::fs::read_to_string(dir.join("lcov.info"))?,
            Kind::Node => std::fs::read_to_string(dir)?,
        };
        report.coverage = results::lcov(&case.dir, &data);
    }
    Ok(report)
}
