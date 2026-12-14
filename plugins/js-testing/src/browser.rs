//! Browser projects contribute one Testing item per runnable spec and target.
use super::{
    Case, Job, Mode, Outcome, Provider, Report, Runner, Scratch, failure, literal_pattern,
    local_path, packages,
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    io::Read,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
};
use wisp_sdk::{
    Result,
    process::{self, Command},
    runtime, settings, ui, workspace,
};

pub struct Playwright;
pub struct Cypress;
const CLI: &str = "node_modules/@playwright/test/cli.js";
const SUPPORT: &str = "support/runner.mjs";

fn reporter() -> Result<String> {
    Ok(process::support_file(SUPPORT)?.display().to_string())
}
fn playwright(dir: &Path) -> Result<Command> {
    Ok(Command::new("node")
        .cwd(dir)
        .args([CLI, "test"])
        .arg(format!("--reporter={}", reporter()?)))
}

impl Runner for Playwright {
    const DEBUG: bool = false;
    const ARTIFACTS: bool = true;
    const NAME: &'static str = "Playwright";

    async fn discover(root: &Path, job: &Job) -> Result<Vec<Case>> {
        let mut cases = Vec::new();
        let mut seen = BTreeSet::new();
        for dir in packages(root, "@playwright/test")? {
            let scratch = Scratch::create()?;
            let result = invoke(job, playwright(&dir)?.arg("--list"), &scratch).await?;
            if !result.success {
                return Err(format!("Playwright discovery failed: {}", result.output).into());
            }
            for test in result.tests {
                let file = Path::new(field(&test, "file")?);
                let project = field(&test, "project")?;
                let browser = field(&test, "browser")?;
                if !seen.insert((file.to_owned(), project.to_owned())) {
                    continue;
                }
                let label = if project.is_empty() {
                    browser.to_owned()
                } else {
                    format!("{project} · {browser}")
                };
                let line = test["line"].as_u64().unwrap_or(1).saturating_sub(1);
                let mut case = Case::new(&dir, file, &label, line.try_into().unwrap_or_default())?;
                case.selector = project.to_owned();
                cases.push(case);
            }
        }
        Ok(cases)
    }
    async fn run(case: &Case, _: Mode, job: &Job) -> Result<Report> {
        let scratch = Scratch::create()?;
        let command = playwright(&case.dir)?
            .arg("--no-deps")
            .arg("--workers=1")
            .arg(format!(
                "--output={}",
                scratch.path().join("output").display()
            ));
        if case.selector.contains('*') {
            return Err("Choose a Playwright project without wildcard characters.".into());
        }
        // Even an empty name must be filtered when named projects coexist.
        let command = command.arg(format!("--project={}", case.selector));
        let filter = literal_pattern(&case.file.display().to_string());
        finish::<Self>(job, case, command.arg(filter), scratch).await
    }
}
impl Runner for Cypress {
    const DEBUG: bool = false;
    const ARTIFACTS: bool = true;
    const NAME: &'static str = "Cypress";
    async fn discover(root: &Path, _: &Job) -> Result<Vec<Case>> {
        let settings = settings::get_json()?;
        let browser = field(&settings, "browser")?;
        let dirs = packages(root, "cypress")?;
        let mut cases = vec![];
        let files = workspace::find_files(["**/cypress/e2e/**/*.cy.{js,ts,jsx,tsx}"], 4097)?;
        if files.len() > 4096 {
            return Err("Too many Cypress specs. Open a smaller workspace.".into());
        }
        for file in files {
            if let Some(dir) = dirs
                .iter()
                .find(|d| file.starts_with(d.join("cypress/e2e")))
            {
                cases.push(Case::new(dir, &file, browser, 0)?);
            }
        }
        Ok(cases)
    }
    async fn run(case: &Case, _: Mode, job: &Job) -> Result<Report> {
        let scratch = Scratch::create()?;
        let path = case.file.display().to_string();
        if path.contains(['*', '?', '[', ']', '{', '}', ',']) {
            return Err("Cypress cannot select that spec literally.".into());
        }
        let command = Command::new("node")
            .cwd(&case.dir)
            .arg(reporter()?)
            .arg(path)
            .arg(&case.selector)
            .arg(scratch.path().display().to_string());
        finish::<Self>(job, case, command, scratch).await
    }
}

fn field<'a>(object: &'a Value, key: &str) -> Result<&'a str> {
    object[key]
        .as_str()
        .ok_or_else(|| format!("Missing browser report field {key}.").into())
}
struct Results {
    tests: Vec<Value>,
    success: bool,
    output: String,
}
async fn invoke(job: &Job, command: Command, scratch: &Scratch) -> Result<Results> {
    let file = scratch.path().join("result.json");
    let output = job
        .capture(
            command
                .env("NO_COLOR", "1")
                .env("WISP_TEST_REPORT", file.display().to_string()),
        )
        .await?;
    let mut text = format!("{}{}", output.stdout, output.stderr);
    let mut data = String::new();
    std::fs::File::open(file)
        .and_then(|f| f.take(16 * 1024 * 1024 + 1).read_to_string(&mut data))
        .map_err(|e| format!("Browser report unavailable: {e}\n{text}"))?;
    if data.len() > 16 * 1024 * 1024 {
        return Err("Browser report exceeded 16 MiB.".into());
    }
    let mut value: Value = serde_json::from_str(&data)?;
    if let Some(errors) = value["errors"].as_array() {
        for error in errors {
            text.push_str(error["message"].as_str().unwrap_or("Browser error"));
        }
    }
    let success = output.success && value["status"] == "passed";
    Ok(Results {
        tests: serde_json::from_value(value["tests"].take())?,
        success,
        output: text,
    })
}

async fn finish<R: Runner>(
    job: &Job,
    case: &Case,
    command: Command,
    scratch: Scratch,
) -> Result<Report> {
    let result = invoke(job, command, &scratch).await?;
    if result.tests.is_empty()
        || result.tests.iter().any(|test| {
            test["project"] != case.selector
                || test["file"].as_str().map(Path::new) != Some(&case.file)
        })
    {
        return Err(format!(
            "Expected only the selected spec and project.\n{}",
            result.output
        )
        .into());
    }
    let mut files = BTreeSet::new();
    for test in &result.tests {
        for attachment in test["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let path = Path::new(attachment);
            if valid(scratch.path(), path) {
                files.insert(path.to_owned());
            }
        }
    }
    if !files.is_empty() && !job.stopped() {
        let artifacts = Rc::new(Artifacts {
            scratch: Rc::new(scratch),
            files: files.into_iter().collect(),
            dir: case.dir.clone(),
        });
        wisp_sdk::with_plugin(|provider: &mut Provider<R>| {
            if let Some(slot) = provider.artifacts.get_mut(&case.id)
                && std::ptr::eq(slot.owner.as_ptr(), job)
            {
                slot.media = Some(artifacts);
            }
        });
    }
    let failed = result
        .tests
        .iter()
        .find(|test| test["passed"] != true && test["skipped"] != true);
    let outcome = if !result.success || failed.is_some() {
        let error = failed
            .and_then(|test| test["error"].as_str())
            .unwrap_or(&result.output);
        Outcome::Failed(failure(case, error))
    } else if result.tests.iter().all(|test| test["skipped"] == true) {
        Outcome::Skipped
    } else {
        Outcome::Passed
    };
    Ok(Report {
        outcome,
        coverage: Vec::new(),
        output: result.output,
    })
}

// Overlapping runs can finish out of order. Only the most recently
// requested run for each item may publish attachments.
pub(crate) struct Slot {
    owner: Weak<Job>,
    pub(crate) media: Option<Rc<Artifacts>>,
}
impl Slot {
    pub(crate) fn new(job: &Rc<Job>) -> Self {
        Self {
            owner: Rc::downgrade(job),
            media: None,
        }
    }
}

pub(crate) struct Artifacts {
    scratch: Rc<Scratch>,
    files: Vec<PathBuf>,
    dir: PathBuf,
}
fn valid(root: &Path, path: &Path) -> bool {
    path.is_absolute()
        && local_path(root, path).is_ok()
        && root.symlink_metadata().is_ok_and(|m| m.is_dir())
        && matches!(
            path.extension().and_then(|s| s.to_str()),
            Some("png" | "jpg" | "webm" | "mp4" | "zip")
        )
        && path
            .ancestors()
            .take_while(|p| *p != root)
            .all(|p| p.symlink_metadata().is_ok_and(|m| !m.is_symlink()))
        && path.is_file()
}
impl Artifacts {
    pub(crate) fn choose(self: &Rc<Self>) {
        let selected = Rc::downgrade(self);
        let trust = workspace::trust();
        let items = self
            .files
            .iter()
            .map(|path| {
                ui::PickItem::new(
                    path.strip_prefix(self.scratch.path())
                        .unwrap()
                        .display()
                        .to_string(),
                )
            })
            .collect::<Vec<_>>();
        wisp_sdk::spawn(async move {
            let Some(answer) = ui::quick_pick(
                &items,
                &ui::PickOptions::new().title("Open result artifact"),
            )
            .await
            else {
                return Ok(());
            };
            let media = selected.upgrade().ok_or("This result was replaced.")?;
            let Some(file) = answer.first().and_then(|i| media.files.get(*i)) else {
                return Ok(());
            };
            if !trust.is_current() || !trust.is_trusted() || !valid(media.scratch.path(), file) {
                return Err("The selected artifact is no longer available.".into());
            }
            let command = match file.extension().and_then(|s| s.to_str()) {
                Some("png" | "jpg") => return ui::open_file(file),
                Some("zip") => Command::new("node").args([CLI, "show-trace"]),
                Some("mp4" | "webm") => Command::new(match runtime::about().os {
                    runtime::Os::Macos => "open",
                    runtime::Os::Linux => "xdg-open",
                    _ => return Err("Video preview requires macOS or Linux.".into()),
                }),
                _ => return Err("Unknown browser artifact.".into()),
            };
            let viewer = command
                .cwd(&media.dir)
                .arg(file.display().to_string())
                .spawn()?;
            // A viewer pins its files, never the validity of another picker.
            let _scratch = media.scratch.clone();
            drop(media);
            let status = viewer.wait().await;
            if !status.success() {
                ui::error(format!("Viewer exited with {status}."));
            }
            Ok(())
        });
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn artifacts_must_be_regular_media_inside_the_run_directory() {
        let root = std::env::temp_dir().join(format!("wisp-media-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.join("run");
        fs::create_dir(&dir).unwrap();
        let photo = dir.join("shot.png");
        fs::write(&photo, []).unwrap();
        assert!(valid(&dir, &photo));
        let script = dir.join("script.js");
        fs::write(&script, []).unwrap();
        assert!(!valid(&dir, &script));
        assert!(!valid(&dir, &dir.join("../run/shot.png")));
        assert!(!valid(&dir, &dir.join("missing.png")));
        symlink(&photo, dir.join("link.png")).unwrap();
        symlink(&root, dir.join("external")).unwrap();
        assert!(!valid(&dir, &dir.join("link.png")));
        assert!(!valid(&dir, &dir.join("external/run/shot.png")));
        fs::remove_dir_all(root).unwrap();
    }
}
