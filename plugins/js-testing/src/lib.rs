//! Testing lifecycle shared by independently approved JavaScript runners.
pub mod browser;
pub mod native;
mod scratch;
pub use scratch::Scratch;
mod task;
mod tree;

use serde_json::Value;
use std::{
    collections::BTreeMap,
    marker::PhantomData,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};
pub use task::{Job, Output};
use tree::Tree;
pub use tree::{Case, failure, literal_pattern, local_path, packages};
use wisp_sdk::{
    Activation, Plugin, Result,
    commands::Invocation,
    debug, runtime,
    testing::{FileCoverage, Message, Profile, Run, RunId, RunRequest},
    ui, workspace,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Run,
    Coverage,
    Snapshot,
}

pub enum Outcome {
    Passed,
    Skipped,
    Failed(Message),
}

pub struct Report {
    pub outcome: Outcome,
    pub coverage: Vec<FileCoverage>,
    pub output: String,
}

pub struct Launch {
    pub adapter: &'static str,
    pub config: Value,
}

pub trait Runner: 'static {
    const NAME: &'static str;
    const DEBUG: bool = true;
    const ARTIFACTS: bool = false;
    fn discover(root: &Path, job: &Job) -> impl Future<Output = Result<Vec<Case>>>;
    fn run(case: &Case, mode: Mode, job: &Job) -> impl Future<Output = Result<Report>>;
    fn debug(_case: &Case) -> Result<Launch> {
        Err("This provider has no Debug profile.".into())
    }
}

pub struct Provider<R> {
    root: PathBuf,
    tree: Tree,
    discovery: Option<Rc<Job>>,
    runs: BTreeMap<RunId, Rc<Job>>,
    artifacts: BTreeMap<String, browser::Slot>,
    watch: bool,
    _runner: PhantomData<R>,
}

impl<R: Runner> Plugin for Provider<R> {
    fn activate(_: Activation) -> Result<Self> {
        let mut provider = Self {
            root: runtime::project_root().ok_or("Open a project folder first.")?,
            tree: Tree::default(),
            discovery: None,
            runs: BTreeMap::new(),
            artifacts: BTreeMap::new(),
            watch: false,
            _runner: PhantomData,
        };
        workspace::watch(["**/*.{ts,tsx,js,jsx,cjs,mjs,mts,cts}", "**/package.json"])?.detach();
        provider.refresh(false);
        Ok(provider)
    }

    fn deactivate(&mut self) {
        for job in self.discovery.iter().chain(self.runs.values()) {
            job.cancel();
        }
    }

    fn files_changed(
        &mut self,
        _: workspace::WatchId,
        changes: Vec<workspace::FileChange>,
    ) -> Result<()> {
        if changes.iter().any(|c| {
            Path::new(&c.path)
                .strip_prefix(&self.root)
                .is_ok_and(|rel| !tree::generated(rel))
        }) {
            self.refresh(true);
        }
        Ok(())
    }

    fn command(&mut self, id: &str, invocation: Invocation) -> Result<()> {
        match id {
            "refresh" => self.refresh(false),
            "artifacts" => {
                let Some(artifacts) = invocation
                    .test_item
                    .and_then(|id| self.artifacts.get(&id))
                    .and_then(|slot| slot.media.as_ref())
                else {
                    ui::info("No screenshots, traces or recordings for this result.");
                    return Ok(());
                };
                artifacts.choose();
            }
            "watch" => {
                self.watch = !self.watch;
                ui::info(format!(
                    "{} watch {}",
                    R::NAME,
                    if self.watch { "on" } else { "off" }
                ));
            }
            "update-snapshot" => {
                let case = invocation
                    .test_item
                    .as_ref()
                    .and_then(|id| self.tree.get(id))
                    .ok_or("Select an existing test before updating its snapshot.")?
                    .clone();
                self.start(
                    Run::begin(None, "Update snapshot")?,
                    vec![case],
                    Mode::Snapshot,
                );
            }
            _ => (),
        }
        Ok(())
    }

    fn run_requested(&mut self, request: RunRequest) -> Result<()> {
        let run = Run::answer(&request, R::NAME)?;
        let selected = self.tree.select(&request.include, &request.exclude);
        match request.profile {
            Profile::Debug if R::DEBUG => {
                let [case] = selected.as_slice() else {
                    ui::warning("Choose one test to debug.");
                    return run.end();
                };
                let launch = R::debug(case)?;
                let session = debug::start_test(&run, &case.name, launch.adapter, &launch.config)?;
                wisp_sdk::spawn(async move {
                    session.ended().await;
                    run.end()
                });
            }
            Profile::Run => self.start(run, selected, Mode::Run),
            Profile::Coverage => self.start(run, selected, Mode::Coverage),
            _ => return run.end(),
        }
        Ok(())
    }

    fn settings_changed(&mut self, _keys: Vec<String>) -> Result<()> {
        self.refresh(true);
        Ok(())
    }

    fn run_cancelled(&mut self, id: RunId) -> Result<()> {
        if let Some(job) = self.runs.get(&id) {
            job.cancel();
        }
        Ok(())
    }
}

impl<R: Runner> Provider<R> {
    fn refresh(&mut self, changed: bool) {
        let job = Rc::new(Job::new());
        if let Some(old) = self.discovery.replace(job.clone()) {
            old.cancel();
        }
        if changed {
            for run in self.runs.values() {
                run.cancel();
            }
        }
        let root = self.root.clone();
        wisp_sdk::spawn(async move {
            if changed {
                runtime::sleep(Duration::from_millis(250)).await;
            }
            if job.stopped() {
                return Ok(());
            }
            let result = R::discover(&root, &job)
                .await
                .and_then(|cases| Tree::build(&root, cases));
            if job.stopped() {
                return Ok(());
            }
            wisp_sdk::with_plugin(|provider: &mut Self| -> Result<()> {
                provider.discovery = None;
                let next = result.unwrap_or_else(|err| {
                    ui::error(format!("{} discovery failed: {err}", R::NAME));
                    Tree::default()
                });
                next.publish(&provider.tree)?;
                provider.artifacts.retain(|id, _| next.get(id).is_some());
                provider.tree = next;
                if changed && provider.watch && !provider.tree.is_empty() {
                    let run = Run::begin(None, &format!("{} watch", R::NAME))?;
                    provider.start(run, provider.tree.select(&[], &[]), Mode::Run);
                }
                Ok(())
            })
            .transpose()?;
            Ok(())
        });
    }

    fn start(&mut self, run: Run, selected: Vec<Case>, mode: Mode) {
        let job = Rc::new(Job::new());
        if R::ARTIFACTS {
            for case in &selected {
                self.artifacts
                    .insert(case.id.clone(), browser::Slot::new(&job));
            }
        }
        self.runs.insert(run.id(), job.clone());
        wisp_sdk::spawn(async move {
            let result = execute::<R>(&run, &job, selected, mode).await;
            wisp_sdk::with_plugin(|provider: &mut Self| provider.runs.remove(&run.id()));
            run.end()?;
            result
        });
    }
}

async fn execute<R: Runner>(run: &Run, job: &Job, selected: Vec<Case>, mode: Mode) -> Result<()> {
    let mut coverage = BTreeMap::new();
    for case in selected {
        if job.stopped() {
            break;
        }
        let id = &case.id;
        run.started(id)?;
        let result = R::run(&case, mode, job).await;
        if job.stopped() {
            break;
        }
        match result {
            Err(error) => run.errored(id, &[Message::new(error.to_string())])?,
            Ok(report) => {
                if !report.output.is_empty() {
                    run.append_output(&report.output)?;
                }
                match report.outcome {
                    Outcome::Passed => run.passed(id, None)?,
                    Outcome::Skipped => run.skipped(id)?,
                    Outcome::Failed(message) => run.failed(id, None, &[message])?,
                }
                for file in report.coverage {
                    let rows = coverage.entry(file.path).or_insert_with(BTreeMap::new);
                    for line in file.lines {
                        let hits = rows.entry(line.line).or_insert(0u32);
                        *hits = hits.saturating_add(line.hits);
                    }
                }
            }
        }
    }
    if !job.stopped() && !coverage.is_empty() {
        run.set_coverage(
            &coverage
                .into_iter()
                .map(|(path, lines)| {
                    lines
                        .into_iter()
                        .fold(FileCoverage::new(path), |file, (line, hits)| {
                            file.line(line, hits)
                        })
                })
                .collect::<Vec<_>>(),
        )?;
    }
    Ok(())
}

pub fn line_coverage(dir: &Path, map: &Value) -> Result<Vec<FileCoverage>> {
    let mut files = Vec::new();
    for (path, data) in map
        .as_object()
        .ok_or("No Istanbul coverage map. Check the coverage provider.")?
    {
        let Ok(path) = local_path(dir, Path::new(path)) else {
            continue;
        };
        let mut file = FileCoverage::new(path);
        for (line, hits) in js_istanbul::coverage(data).lines {
            file = file.line(line, hits);
        }
        files.push(file);
    }
    Ok(files)
}
