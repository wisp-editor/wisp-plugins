//! Jest for Wisp: vscode-jest's features in the Testing tool. Each Jest
//! workspace (the project, or each virtual folder) discovers its tests,
//! runs them on demand, on save or in watch mode, and reports states,
//! failures at the `expect`, output and coverage.

mod cli;
mod config;
mod cycle;
mod debugcfg;
mod discover;
mod model;
mod report;

use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use serde_json::Value;
use wisp_sdk::{
    Activation, Location, Plugin, Position, Range, Result,
    commands::{self, Invocation},
    debug, fs,
    process::{Command, Process},
    runtime,
    settings::{self, Scope as SettingScope},
    storage,
    testing::{self, FileCoverage, Item, Message, Profile, Run, RunId, RunRequest},
    ui::{self, Level, PickItem, PickOptions, StatusItem},
    workspace::{self, ChangeKind, Editor, FileChange},
};

use crate::{
    cli::{Cli, Target, Watch},
    config::{ModeKind, RunMode, Settings, WorkspaceConfig},
    cycle::{Cycles, RunLine, Step},
    model::{FileModel, Node, Scope, Tree},
    report::{FileStates, Outcome, Report},
};

/// Source files whose changes and saves matter.
const SOURCE_GLOBS: [&str; 1] = ["**/*.{js,jsx,ts,tsx,mjs,cjs,mts,cts}"];
const JEST_ENTRY: &str = "node_modules/jest/bin/jest.js";
const JEST30_HINT: &str = "was replaced by \"--testPathPatterns\"";

/// Where a workspace stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// `enable` is off.
    Disabled,
    /// Stopped with Stop Runner, or not started.
    Stopped,
    /// The deferred run mode: nothing runs until the user asks.
    Deferred,
    Ready,
}

/// One Jest workspace with its runner.
struct Ws {
    cfg: WorkspaceConfig,
    /// The run mode for this session, which Change RunMode sets.
    mode: RunMode,
    tree: Tree,
    published: HashMap<String, Vec<Item>>,
    cli: std::result::Result<Cli, String>,
    state: State,
    /// Bumped on every start and stop, so late results of an older runner
    /// are dropped.
    generation: u64,
    watch: Option<Rc<Process>>,
    /// Processes running now.
    busy: usize,
    /// What runs have said about each test file, for the status count.
    outcomes: BTreeMap<String, FileStates>,
}

impl Ws {
    fn label(&self) -> &str {
        &self.tree.root_label
    }

    /// Parses a known test file again, through `query`, so from the editor's
    /// unsaved text when there is one. Returns whether its blocks changed;
    /// when they did, the rows earlier runs revealed under its dynamic
    /// blocks go, as their blocks may have moved.
    fn reparse(&mut self, rel: &str, path: &str) -> bool {
        let Some(file) = self.tree.files.get_mut(rel) else {
            return false;
        };
        let blocks = parse_or_log(path);
        if blocks == file.blocks {
            return false;
        }
        file.blocks = blocks;
        file.dynamic.clear();
        true
    }
}

/// A run of one workspace, inside a Testing run.
struct Job {
    ws: usize,
    item: String,
    target: Target,
    scope: Scope,
    coverage: bool,
    update_snapshot: bool,
}

struct Jest {
    /// Invalidate pending work before a workspace index can be reassigned.
    layout: Rc<()>,
    project_root: String,
    workspaces: Vec<Ws>,
    roots: Vec<Item>,
    /// The workspace of the active editor.
    active: Option<usize>,
    reports: u64,
    /// The processes of each open run, for Stop.
    running: HashMap<RunId, Vec<Rc<Process>>>,
    cancelled: HashSet<RunId>,
    jest30_hinted: bool,
}

/// A root Jest config or explicit setup owns discovery. Otherwise configs
/// inside packages are independent, exactly like user-defined virtual folders.
/// Do not run a broad root scan over sibling packages using other runners.
fn workspaces(settings: &Settings, project: &str) -> Result<(Vec<WorkspaceConfig>, Vec<String>)> {
    let (mut configs, problems) = config::workspaces(settings, project);
    if !settings.enable
        || !settings.root_path.is_empty()
        || !settings.jest_command_line.is_empty()
        || !settings.virtual_folders.is_null()
    {
        return Ok((configs, problems));
    }
    if fs::read(format!("{project}/package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|manifest| manifest["jest"].is_object())
    {
        return Ok((configs, problems));
    }
    let markers =
        workspace::find_files(["**/jest.config.{js,ts,mjs,cjs,json}", "**/jest.json"], 257)?;
    if markers.len() > 256 {
        return Err("Too many Jest configurations. Set virtual_folders explicitly.".into());
    }
    let mut roots = config::package_roots(std::path::Path::new(project), &markers);
    roots.retain(|root| fs::exists(format!("{project}/{root}/package.json")).unwrap_or(false));
    if !roots.is_empty()
        && let Some(base) = configs.pop()
    {
        for root in roots {
            configs.push(WorkspaceConfig {
                name: Some(root.clone()),
                root,
                ..base.clone()
            });
        }
    }
    Ok((configs, problems))
}

/// npm and Yarn can hoist a package's Jest to an ancestor. Never search
/// outside the open project. When node_modules itself is an external link
/// the guest cannot inspect it, but Node can resolve the declared local entry.
fn node_entry(project: &str, dir: &str) -> Option<String> {
    let root = std::path::Path::new(project);
    let package = std::path::Path::new(dir);
    for ancestor in package.ancestors().take_while(|d| d.starts_with(root)) {
        let entry = ancestor.join(JEST_ENTRY);
        if fs::exists(&entry).unwrap_or(false) {
            return Some(entry.display().to_string());
        }
    }
    let manifest: Value =
        serde_json::from_slice(&fs::read(package.join("package.json")).ok()?).ok()?;
    ["dependencies", "devDependencies"]
        .iter()
        .any(|k| manifest[*k]["jest"].is_string())
        .then(|| package.join(JEST_ENTRY).display().to_string())
}

fn read_settings() -> Settings {
    match settings::get::<Settings>() {
        Ok(settings) => settings,
        Err(e) => {
            wisp_sdk::warn!("settings can't be read, using the defaults: {e}");
            Settings::default()
        }
    }
}

impl Plugin for Jest {
    fn activate(activation: Activation) -> Result<Self> {
        wisp_sdk::info!("Jest started by {}", activation.reason);
        let project_root = runtime::project_root()
            .ok_or("Jest needs a project folder: open a folder with Jest tests")?
            .display()
            .to_string();
        let mut jest = Jest {
            layout: Rc::new(()),
            project_root,
            workspaces: Vec::new(),
            roots: Vec::new(),
            active: None,
            reports: 0,
            running: HashMap::new(),
            cancelled: HashSet::new(),
            jest30_hinted: false,
        };
        jest.rebuild(&read_settings())?;
        watch_files()?;
        if let Ok(Some(editor)) = workspace::active_editor() {
            jest.active = jest.ws_of_path(&editor.path);
        }
        jest.refresh_status();
        Ok(jest)
    }

    fn deactivate(&mut self) {
        for ws in &mut self.workspaces {
            if let Some(watch) = ws.watch.take() {
                let _ = watch.terminate();
            }
        }
    }

    fn settings_changed(&mut self, keys: Vec<String>) -> Result<()> {
        wisp_sdk::info!("settings changed: {}", keys.join(", "));
        let settings = read_settings();
        let (configs, problems) = workspaces(&settings, &self.project_root)?;
        report_problems(&problems);
        let same_layout = configs.len() == self.workspaces.len()
            && configs
                .iter()
                .zip(&self.workspaces)
                .all(|(c, w)| c.name == w.cfg.name && c.root == w.cfg.root);
        if !same_layout {
            return self.rebuild(&settings);
        }
        for (index, cfg) in configs.into_iter().enumerate() {
            let ws = &mut self.workspaces[index];
            // The session keeps its run mode and coverage unless the saved
            // run mode itself changed. Saving the session's run mode
            // changes nothing that runs.
            let mode = session_mode(&ws.cfg, &ws.mode, &cfg);
            let mut before = ws.cfg.clone();
            before.run_mode = ws.mode.clone();
            let mut after = cfg.clone();
            after.run_mode = mode.clone();
            ws.cfg = cfg;
            if after == before {
                continue;
            }
            ws.mode = mode;
            self.stop(index);
            self.start(index)?;
        }
        self.publish_context()?;
        self.publish_roots()?;
        self.refresh_status();
        Ok(())
    }

    fn document_saved(&mut self, path: String) -> Result<()> {
        if !is_source(&path) {
            return Ok(());
        }
        for index in 0..self.workspaces.len() {
            let ws = &self.workspaces[index];
            if ws.state != State::Ready || ws.mode.kind != ModeKind::OnSave {
                continue;
            }
            let Some(rel) = ws.tree.relative(&path) else {
                continue;
            };
            if !ws.tree.owns(&rel) {
                continue;
            }
            let coverage = ws.mode.coverage;
            let job = if ws.tree.files.contains_key(&rel) {
                let node = Node::File { rel: rel.clone() };
                let (target, scope) = ws.tree.target(&node);
                job(index, ws.tree.file_id(&rel), target, scope, coverage, false)
            } else if ws.mode.test_file_only {
                continue;
            } else {
                job(
                    index,
                    ws.tree.root_id.clone(),
                    Target::Related(path.clone()),
                    Scope::All,
                    coverage,
                    false,
                )
            };
            let run = Run::begin(None, "Jest (on-save)")?;
            self.start_jobs(run, vec![job])?;
        }
        Ok(())
    }

    fn active_editor_changed(&mut self, editor: Option<Editor>) -> Result<()> {
        if let Some(editor) = editor
            && let Some(index) = self.ws_of_path(&editor.path)
        {
            self.active = Some(index);
            self.refresh_status();
        }
        Ok(())
    }

    fn files_changed(
        &mut self,
        _watch: workspace::WatchId,
        changes: Vec<FileChange>,
    ) -> Result<()> {
        self.apply_changes(changes)
    }

    /// The user typed in a test file: `query` reads the unsaved text, so the
    /// tree follows it before the save.
    fn document_changed(&mut self, path: String) -> Result<()> {
        if !is_source(&path) {
            return Ok(());
        }
        for index in 0..self.workspaces.len() {
            let ws = &mut self.workspaces[index];
            if ws.state != State::Ready {
                continue;
            }
            let Some(rel) = ws.tree.relative(&path) else {
                continue;
            };
            if ws.tree.owns(&rel) && ws.reparse(&rel, &path) {
                self.publish(index)?;
            }
        }
        Ok(())
    }

    fn run_requested(&mut self, request: RunRequest) -> Result<()> {
        if request.profile == Profile::Debug {
            return self.debug_request(&request);
        }
        let mut targets: Vec<(usize, String)> = Vec::new();
        if request.runs_all() {
            for (index, ws) in self.workspaces.iter().enumerate() {
                if ws.state != State::Disabled {
                    targets.push((index, ws.tree.root_id.clone()));
                }
            }
        } else {
            for id in &request.include {
                match self.ws_of_item(id) {
                    Some(index) => targets.push((index, id.clone())),
                    None => wisp_sdk::warn!("no test item `{id}` to run"),
                }
            }
        }
        let mut jobs = Vec::new();
        for (index, id) in targets {
            if self.workspaces[index].state == State::Deferred {
                self.undefer(index)?;
            }
            let ws = &self.workspaces[index];
            let Some(node) = ws.tree.node(&id).cloned() else {
                continue;
            };
            let (target, scope) = ws.tree.target(&node);
            let coverage = request.profile == Profile::Coverage || ws.mode.coverage;
            jobs.push(job(index, id, target, scope, coverage, false));
        }
        let run = Run::answer(&request, "Jest")?;
        self.start_jobs(run, jobs)
    }

    fn run_cancelled(&mut self, run: RunId) -> Result<()> {
        self.cancelled.insert(run);
        if let Some(processes) = self.running.get(&run) {
            for process in processes {
                process.terminate()?;
            }
        }
        Ok(())
    }

    fn command(&mut self, command: &str, invocation: Invocation) -> Result<()> {
        match command {
            "start" => {
                for index in 0..self.workspaces.len() {
                    self.restart(index)?;
                }
                self.refresh_status();
                Ok(())
            }
            "stop" => {
                for index in 0..self.workspaces.len() {
                    self.stop(index);
                }
                self.refresh_status();
                Ok(())
            }
            "toggle-coverage" => {
                for index in 0..self.workspaces.len() {
                    self.toggle_coverage(index)?;
                }
                self.refresh_status();
                Ok(())
            }
            "run-all-tests" => {
                let all: Vec<usize> = (0..self.workspaces.len()).collect();
                self.run_all(&all)
            }
            "workspace-start"
            | "workspace-stop"
            | "workspace-toggle-coverage"
            | "workspace-run-all-tests" => {
                self.pick_workspace(command.trim_start_matches("workspace-").to_owned());
                Ok(())
            }
            "editor-workspace-run-all-tests" | "editor-workspace-toggle-coverage" => {
                let Some(index) = self.ws_of_invocation(&invocation) else {
                    ui::warning("Open a file in a Jest workspace first.");
                    return Ok(());
                };
                self.workspace_action(command.trim_start_matches("editor-workspace-"), index)
            }
            "save-run-mode" => self.save_run_mode(),
            "run-related" => self.run_related(&invocation),
            "change-run-mode" => {
                let index = invocation
                    .test_item
                    .as_deref()
                    .and_then(|id| self.ws_of_item(id))
                    .or_else(|| self.ws_of_invocation(&invocation))
                    .unwrap_or(0);
                self.change_run_mode(index);
                Ok(())
            }
            "reveal-output" => {
                let index = invocation
                    .test_item
                    .as_deref()
                    .and_then(|id| self.ws_of_item(id))
                    .or(self.active)
                    .unwrap_or(0);
                let Some(ws) = self.workspaces.get(index) else {
                    return Ok(());
                };
                ui::reveal_test(&ws.tree.root_id)
            }
            "update-snapshot" => self.update_snapshot(&invocation),
            _ => Err(format!("unknown command `{command}`").into()),
        }
    }
}

fn job(
    ws: usize,
    item: String,
    target: Target,
    scope: Scope,
    coverage: bool,
    update_snapshot: bool,
) -> Job {
    Job {
        ws,
        item,
        target,
        scope,
        coverage,
        update_snapshot,
    }
}

impl Jest {
    /// Makes the workspaces the settings describe and starts each.
    fn rebuild(&mut self, settings: &Settings) -> Result<()> {
        self.layout = Rc::new(());
        for child in self.running.values().flatten() {
            let _ = child.terminate();
        }
        for index in 0..self.workspaces.len() {
            self.stop(index);
        }
        let (configs, problems) = workspaces(settings, &self.project_root)?;
        report_problems(&problems);
        let previous: Vec<(WorkspaceConfig, RunMode)> =
            self.workspaces.drain(..).map(|w| (w.cfg, w.mode)).collect();
        self.workspaces = configs
            .into_iter()
            .map(|cfg| Ws {
                tree: Tree::new(cfg.name.as_deref(), &cfg.root, &self.project_root),
                mode: previous
                    .iter()
                    .find(|(old, _)| old.name == cfg.name && old.root == cfg.root)
                    .map_or_else(
                        || cfg.run_mode.clone(),
                        |(old, mode)| session_mode(old, mode, &cfg),
                    ),
                cfg,
                published: HashMap::new(),
                cli: Err(String::new()),
                state: State::Stopped,
                generation: 0,
                watch: None,
                busy: 0,
                outcomes: BTreeMap::new(),
            })
            .collect();
        self.active = None;
        self.publish_context()?;
        for index in 0..self.workspaces.len() {
            self.prepare(index);
        }
        self.publish_roots()?;
        for index in 0..self.workspaces.len() {
            self.start(index)?;
        }
        self.refresh_status();
        Ok(())
    }

    /// Sets the context values the commands' `when` reads: `disabled` while
    /// no workspace has `enable` on, `multi-root` with several workspaces.
    /// `disabled` is unset, and so false, before the plugin starts, so the
    /// commands are offered and one of them starts it.
    fn publish_context(&self) -> Result<()> {
        commands::set_context("disabled", !self.workspaces.iter().any(|w| w.cfg.enable))?;
        commands::set_context("multi-root", self.workspaces.len() > 1)
    }

    /// Settles whether a workspace is on, before its root is published.
    fn prepare(&mut self, index: usize) {
        let ws = &mut self.workspaces[index];
        ws.state = if ws.cfg.enable {
            State::Stopped
        } else {
            State::Disabled
        };
    }

    /// Starts a workspace's runner: finds Jest, lists the tests, and in
    /// watch mode starts the watcher.
    fn start(&mut self, index: usize) -> Result<()> {
        let ws = &mut self.workspaces[index];
        ws.generation += 1;
        if !ws.cfg.enable {
            ws.state = State::Disabled;
            return Ok(());
        }
        let local = format!("{}/node_modules/.bin/jest", ws.tree.absolute(&ws.cfg.root));
        let local_jest = fs::exists(&local).unwrap_or(false);
        ws.cli = Cli::new(
            &ws.cfg.jest_command_line,
            &ws.cfg.root,
            local_jest,
            ws.cfg.use_dashed_args,
            ws.cfg.use_jest30,
        );
        if let Ok(cli) = &mut ws.cli
            && ws.cfg.jest_command_line.is_empty()
            && !local_jest
        {
            let dir = ws.tree.absolute(&ws.cfg.root);
            if let Some(entry) = node_entry(&self.project_root, &dir) {
                cli.program = "node".into();
                cli.args = vec![entry];
            }
        }
        if let Err(problem) = &ws.cli {
            ui::error(format!("Jest can't start in {}: {problem}", ws.label()));
            ws.state = State::Stopped;
            return Ok(());
        }
        if ws.mode.deferred {
            ws.state = State::Deferred;
            wisp_sdk::info!("{}: deferred until the first run", ws.label());
            return Ok(());
        }
        ws.state = State::Ready;
        self.list_tests(index)
    }

    fn stop(&mut self, index: usize) {
        let ws = &mut self.workspaces[index];
        ws.generation += 1;
        ws.busy = 0;
        if let Some(watch) = ws.watch.take() {
            let _ = watch.terminate();
        }
        if ws.state == State::Ready {
            ws.state = State::Stopped;
        }
    }

    fn restart(&mut self, index: usize) -> Result<()> {
        self.stop(index);
        self.start(index)
    }

    /// Leaves the deferred mode: the runner starts as the mode says.
    fn undefer(&mut self, index: usize) -> Result<()> {
        self.workspaces[index].mode.deferred = false;
        self.start(index)?;
        self.refresh_status();
        Ok(())
    }

    fn command_for(&self, index: usize, args: Vec<String>) -> Result<Command> {
        let ws = &self.workspaces[index];
        let cli = ws
            .cli
            .as_ref()
            .map_err(|e| wisp_sdk::Error::msg(e.clone()))?;
        let mut command = Command::new(cli.program.clone())
            .args(args)
            .cwd(ws.cfg.root.clone());
        for (key, value) in &ws.cfg.node_env {
            command = command.env(key.clone(), value.clone());
        }
        Ok(command)
    }

    fn next_report(&mut self, kind: &str) -> String {
        self.reports += 1;
        let path = storage::scratch_dir().join(format!("jest-{kind}-{}.json", self.reports));
        let _ = std::fs::remove_file(&path);
        path.display().to_string()
    }

    /// Lists the test files with `--listTests`, then parses them.
    fn list_tests(&mut self, index: usize) -> Result<()> {
        let report = self.next_report("list");
        let Ok(cli) = self.workspaces[index].cli.clone() else {
            return Ok(());
        };
        let process = Process::spawn(self.command_for(index, cli.list_args(&report))?)?;
        let generation = self.workspaces[index].generation;
        self.workspaces[index].busy += 1;
        self.refresh_status();
        let layout = Rc::downgrade(&self.layout);
        wisp_sdk::spawn(async move {
            let captured = process.wait_with_output().await;
            if layout.upgrade().is_none() {
                return Ok(());
            }
            let listed = std::fs::read(&report);
            wisp_sdk::with_plugin(|jest: &mut Jest| -> Result<()> {
                let ws = &mut jest.workspaces[index];
                if ws.generation != generation {
                    return Ok(());
                }
                ws.busy = ws.busy.saturating_sub(1);
                let files: Vec<String> = match listed.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
                    Some(files) => files,
                    None => {
                        let said = String::from_utf8_lossy(&captured.stderr);
                        let said = report::strip_ansi(said.trim());
                        wisp_sdk::error!("{}: listing tests failed with {}: {said}", ws.label(), captured.status);
                        ui::error(format!(
                            "Jest couldn't list the tests in {} ({}). Check jestCommandLine and rootPath; the plugin's log has Jest's output.",
                            ws.label(),
                            captured.status
                        ));
                        jest.refresh_status();
                        return Ok(());
                    }
                };
                jest.discovered(index, files)?;
                if jest.workspaces[index].mode.kind == ModeKind::Watch {
                    jest.start_watch(index)?;
                }
                if jest.workspaces[index].mode.run_all_tests_on_startup {
                    jest.run_all(&[index])?;
                }
                jest.refresh_status();
                Ok(())
            })
            .transpose()?;
            Ok(())
        });
        Ok(())
    }

    /// Parses the listed files into the tree and publishes it.
    fn discovered(&mut self, index: usize, files: Vec<String>) -> Result<()> {
        let ws = &mut self.workspaces[index];
        let mut model = BTreeMap::new();
        for path in files {
            let Some(rel) = ws.tree.relative(&path) else {
                continue;
            };
            if !ws.tree.owns(&rel) {
                continue;
            }
            let previous = ws.tree.files.remove(&rel).unwrap_or_default();
            model.insert(
                rel,
                FileModel {
                    blocks: parse_or_log(&path),
                    ..previous
                },
            );
        }
        wisp_sdk::info!("{}: {} test files", ws.label(), model.len());
        ws.tree.files = model;
        self.publish(index)
    }

    fn publish_roots(&mut self) -> Result<()> {
        let roots: Vec<Item> = self
            .workspaces
            .iter()
            .filter(|w| w.state != State::Disabled)
            .map(|w| w.tree.root_item())
            .collect();
        if roots != self.roots {
            testing::set_roots(&roots)?;
            for ws in &mut self.workspaces {
                ws.published.clear();
            }
            self.roots = roots;
            for index in 0..self.workspaces.len() {
                self.publish(index)?;
            }
        }
        Ok(())
    }

    /// Sends the lists of children that changed since the last time.
    fn publish(&mut self, index: usize) -> Result<()> {
        if !self
            .roots
            .iter()
            .any(|r| r.id == self.workspaces[index].tree.root_id)
        {
            return Ok(());
        }
        let ws = &mut self.workspaces[index];
        let lists = ws.tree.layout();
        let mut seen = HashSet::new();
        for (parent, items) in &lists {
            seen.insert(parent.clone());
            if ws.published.get(parent) != Some(items) {
                testing::set_children(parent, items)?;
            }
        }
        let emptied: Vec<String> = ws
            .published
            .keys()
            .filter(|k| !seen.contains(*k))
            .cloned()
            .collect();
        for parent in emptied {
            if ws.tree.node(&parent).is_some() {
                testing::set_children(&parent, &[])?;
            }
        }
        ws.published = lists.into_iter().collect();
        Ok(())
    }

    /// Reparses changed test files, and lists the tests again when files
    /// come or go.
    fn apply_changes(&mut self, changes: Vec<FileChange>) -> Result<()> {
        for index in 0..self.workspaces.len() {
            if self.workspaces[index].state != State::Ready {
                continue;
            }
            let mut relist = false;
            let mut changed = false;
            for change in &changes {
                let ws = &mut self.workspaces[index];
                let Some(rel) = ws.tree.relative(&change.path) else {
                    continue;
                };
                if !ws.tree.owns(&rel)
                    || rel
                        .split('/')
                        .any(|p| p == "node_modules" || p == "coverage")
                {
                    continue;
                }
                match change.kind {
                    ChangeKind::Changed => changed |= ws.reparse(&rel, &change.path),
                    ChangeKind::Removed => {
                        changed |= ws.tree.files.remove(&rel).is_some();
                    }
                    // Created, or a kind a later Wisp added: list again.
                    ChangeKind::Created | ChangeKind::Other(_) => relist = true,
                }
            }
            if relist {
                self.list_tests(index)?;
            } else if changed {
                self.publish(index)?;
            }
        }
        Ok(())
    }

    /// Runs the jobs one after another in `run`, then ends it.
    fn start_jobs(&mut self, run: Run, jobs: Vec<Job>) -> Result<()> {
        // Jest picks a related run's tests, so only the others queue theirs;
        // a related run marks a file's tests running as Jest starts the file.
        for job in jobs
            .iter()
            .filter(|j| !matches!(j.target, Target::Related(_)))
        {
            for id in self.workspaces[job.ws].tree.tests_in(&job.scope) {
                run.queued(&id)?;
            }
        }
        let run_id = run.id();
        self.running.insert(run_id, Vec::new());
        let layout = Rc::downgrade(&self.layout);
        wisp_sdk::spawn(async move {
            for job in jobs {
                if layout.upgrade().is_none() {
                    break;
                }
                let Some(step) =
                    wisp_sdk::with_plugin(|jest: &mut Jest| jest.spawn_job(run_id, &job))
                else {
                    break;
                };
                let Some((process, report, generation)) = step? else {
                    continue;
                };
                let done = Rc::new(Cell::new(false));
                monitor(job.ws, done.clone());
                let mut output = process.output();
                let mut jest30 = false;
                let related = matches!(job.target, Target::Related(_));
                while let Some(line) = output.next_line().await {
                    if layout.upgrade().is_none() {
                        break;
                    }
                    match if related {
                        cycle::run_line(&line.text)
                    } else {
                        RunLine::Output
                    } {
                        RunLine::Started(path) => {
                            wisp_sdk::with_plugin(|jest: &mut Jest| {
                                jest.file_started(job.ws, generation, &run, path)
                            })
                            .transpose()?;
                        }
                        RunLine::Quiet => {}
                        RunLine::Output => run.append_output(format!("{}\n", line.text))?,
                    }
                    jest30 |= line.text.contains(JEST30_HINT);
                }
                let status = process.wait().await;
                done.set(true);
                if layout.upgrade().is_none() {
                    break;
                }
                let bytes = std::fs::read(&report);
                let stop = wisp_sdk::with_plugin(|jest: &mut Jest| -> Result<bool> {
                    jest.job_done(job.ws, run_id, &process, generation);
                    let cancelled = jest.cancelled.contains(&run_id);
                    if jest.workspaces[job.ws].generation != generation {
                        return Ok(cancelled);
                    }
                    match bytes.ok().map(|b| report::parse(&b)) {
                        Some(Ok(parsed)) => jest.apply(job.ws, &run, &job.scope, parsed)?,
                        Some(Err(problem)) => wisp_sdk::error!("{problem}"),
                        None if cancelled => {}
                        None => jest.failed_to_run(
                            job.ws,
                            &run,
                            &job.item,
                            &status.to_string(),
                            jest30,
                        )?,
                    }
                    jest.refresh_status();
                    Ok(cancelled)
                });
                if stop.transpose()?.unwrap_or(true) {
                    break;
                }
            }
            wisp_sdk::with_plugin(|jest: &mut Jest| {
                jest.running.remove(&run_id);
                jest.cancelled.remove(&run_id);
            });
            run.end()
        });
        Ok(())
    }

    /// Spawns one job's Jest, or says why it can't run.
    fn spawn_job(&mut self, run: RunId, job: &Job) -> Result<Option<(Rc<Process>, String, u64)>> {
        if self.cancelled.contains(&run) {
            return Ok(None);
        }
        let report = self.next_report("run");
        let Ok(cli) = self.workspaces[job.ws].cli.clone() else {
            wisp_sdk::warn!(
                "{}: no Jest command to run",
                self.workspaces[job.ws].label()
            );
            return Ok(None);
        };
        let mut args = cli.run_args(
            &job.target,
            &report,
            job.coverage,
            job.update_snapshot,
            Watch::No,
        );
        // Jest picks a related run's files, so the plugin's reporter names
        // each as it starts.
        if matches!(job.target, Target::Related(_))
            && let Some(reporter) = self.write_reporter(job.ws)
        {
            cli.add_reporter(&mut args, &reporter);
        }
        let process = Rc::new(Process::spawn(self.command_for(job.ws, args)?)?);
        self.running.entry(run).or_default().push(process.clone());
        let ws = &mut self.workspaces[job.ws];
        ws.busy += 1;
        let generation = ws.generation;
        self.refresh_status();
        Ok(Some((process, report, generation)))
    }

    /// Writes the plugin's reporter to its scratch folder, giving its path,
    /// or logs why it can't.
    fn write_reporter(&self, index: usize) -> Option<String> {
        let reporter = storage::scratch_dir().join(cycle::REPORTER_FILE);
        if let Err(e) = std::fs::write(&reporter, cycle::REPORTER) {
            wisp_sdk::error!(
                "{}: the plugin's reporter can't be written to {}: {e}",
                self.workspaces[index].label(),
                reporter.display()
            );
            return None;
        }
        Some(reporter.display().to_string())
    }

    /// Jest started a test file in a run whose files it picks: the file's
    /// known tests are running.
    fn file_started(&mut self, index: usize, generation: u64, run: &Run, path: &str) -> Result<()> {
        let ws = &self.workspaces[index];
        if ws.generation != generation {
            return Ok(());
        }
        let Some(rel) = ws.tree.relative(path) else {
            return Ok(());
        };
        if !ws.tree.files.contains_key(&rel) {
            return Ok(());
        }
        for id in ws.tree.tests_in(&Scope::File(rel)) {
            run.started(&id)?;
        }
        Ok(())
    }

    fn job_done(&mut self, index: usize, run: RunId, process: &Rc<Process>, generation: u64) {
        let ws = &mut self.workspaces[index];
        if ws.generation == generation {
            ws.busy = ws.busy.saturating_sub(1);
        }
        if let Some(list) = self.running.get_mut(&run) {
            list.retain(|p| !Rc::ptr_eq(p, process));
        }
    }

    /// Jest ended without results: a broken command line or config.
    fn failed_to_run(
        &mut self,
        index: usize,
        run: &Run,
        item: &str,
        status: &str,
        jest30: bool,
    ) -> Result<()> {
        let label = self.workspaces[index].label().to_owned();
        run.errored(
            item,
            &[Message::new(format!(
                "Jest ended with {status} before reporting results. The run's output says why."
            ))],
        )?;
        if jest30 {
            if !self.jest30_hinted {
                self.jest30_hinted = true;
                wisp_sdk::spawn(async move {
                    let mut notice = ui::notify(
                        Level::Warning,
                        "This project runs Jest 30, which renamed --testPathPattern. Turn on useJest30 to run files and tests.",
                        &["Use Jest 30"],
                    );
                    if notice.action().await == "Use Jest 30" {
                        settings::set("use_jest30", true, SettingScope::Project)?;
                    }
                    Ok(())
                });
            }
            return Ok(());
        }
        let root = self.workspaces[index].tree.root_id.clone();
        let status = status.to_owned();
        wisp_sdk::spawn(async move {
            let mut notice = ui::notify(
                Level::Error,
                format!(
                    "Jest failed to run in {label} ({status}). Check jestCommandLine and rootPath."
                ),
                &["Show Output"],
            );
            if notice.action().await == "Show Output" {
                ui::reveal_test(&root)?;
            }
            Ok(())
        });
        Ok(())
    }

    /// Sets the states, messages and coverage of a report.
    fn apply(&mut self, index: usize, run: &Run, scope: &Scope, parsed: Report) -> Result<()> {
        let project_root = self.project_root.clone();
        let ws = &mut self.workspaces[index];
        let mut added = false;
        for file in &parsed.test_results {
            if let Some(rel) = ws.tree.relative(&file.name)
                && !ws.tree.files.contains_key(&rel)
                && ws.tree.owns(&rel)
            {
                ws.tree.files.insert(
                    rel,
                    FileModel {
                        blocks: parse_or_log(&file.name),
                        ..FileModel::default()
                    },
                );
                added = true;
            }
        }
        if added {
            self.publish(index)?;
        }
        let ws = &mut self.workspaces[index];
        let mut states = Vec::new();
        let mut changed = false;
        for file in &parsed.test_results {
            let Some(rel) = ws.tree.relative(&file.name) else {
                continue;
            };
            if !ws.tree.files.contains_key(&rel) {
                continue;
            }
            let file_failed = file.status == "failed";
            let file_error =
                file.assertion_results.is_empty() && file_failed && !file.message.is_empty();
            if scope.touches_file(&rel) || file_error {
                let ran = file
                    .assertion_results
                    .iter()
                    .filter(|test| scope.contains(&rel, &test.full()))
                    .map(|test| (test.full(), report::outcome(&test.status)))
                    .collect();
                ws.outcomes.entry(rel.clone()).or_default().update(
                    file_failed,
                    scope.covers_file(&rel),
                    ran,
                );
            }
            if file_error {
                states.push((
                    ws.tree.file_id(&rel),
                    None,
                    report::without_stack(&report::strip_ansi(&file.message)),
                    rel.clone(),
                ));
                continue;
            }
            for test in &file.assertion_results {
                let full = test.full();
                if !scope.contains(&rel, &full) {
                    continue;
                }
                let (id, grew) = ws.tree.result_id(&rel, &full, &test.title, test.line());
                changed |= grew;
                states.push((id, Some(test), String::new(), rel.clone()));
            }
        }
        if changed {
            self.publish(index)?;
        }
        let ws = &self.workspaces[index];
        for (id, test, file_message, rel) in states {
            let Some(test) = test else {
                run.errored(
                    &id,
                    &[Message::new(file_message.trim())
                        .location(Location::file(ws.tree.absolute(&rel)))],
                )?;
                continue;
            };
            let duration = test
                .duration
                .map(|d| Duration::from_millis(d.max(0.0) as u64));
            match report::outcome(&test.status) {
                Outcome::Passed => run.passed(&id, duration)?,
                Outcome::Skipped => run.skipped(&id)?,
                Outcome::Failed => {
                    let path = ws.tree.absolute(&rel);
                    let messages: Vec<Message> = test
                        .failure_messages
                        .iter()
                        .enumerate()
                        .map(|(i, text)| {
                            failure(
                                text,
                                test.failure_details.get(i),
                                &path,
                                test.location,
                                &project_root,
                            )
                        })
                        .collect();
                    run.failed(&id, duration, &messages)?;
                }
            }
        }
        if let Some(map) = &parsed.coverage_map {
            let files: Vec<FileCoverage> = map
                .iter()
                .map(|(path, value)| {
                    let found = report::coverage(value);
                    let mut file = FileCoverage::new(path);
                    for (line, hits) in found.lines {
                        file = file.line(line, hits);
                    }
                    for (line, taken) in found.branches {
                        file = file.branch(line, taken);
                    }
                    file
                })
                .collect();
            if !files.is_empty() {
                run.set_coverage(&files)?;
            }
        }
        Ok(())
    }

    /// Starts `jest --watch` (or `--watchAll` outside git), each of whose
    /// cycles with tests to run is a run of the plugin's own. Whether the
    /// project is a git repository is checked at each start.
    fn start_watch(&mut self, index: usize) -> Result<()> {
        let report = self.next_report("watch");
        let Ok(cli) = self.workspaces[index].cli.clone() else {
            return Ok(());
        };
        let Some(reporter) = self.write_reporter(index) else {
            ui::error(format!(
                "Jest's watch mode can't start in {}: the plugin's scratch folder can't be written.",
                self.workspaces[index].label()
            ));
            return Ok(());
        };
        let git = fs::exists(format!("{}/.git", self.project_root)).unwrap_or(false);
        let watch = if git { Watch::Changed } else { Watch::All };
        let coverage = self.workspaces[index].mode.coverage;
        let args = cli.watch_args(&report, coverage, watch, &reporter);
        let process = Rc::new(Process::spawn(self.command_for(index, args)?)?);
        let ws = &mut self.workspaces[index];
        ws.watch = Some(process.clone());
        let generation = ws.generation;
        let layout = Rc::downgrade(&self.layout);
        wisp_sdk::spawn(async move {
            let mut output = process.output();
            let mut cycles = Cycles::default();
            let mut run: Option<Run> = None;
            let mut done = Rc::new(Cell::new(false));
            while let Some(line) = output.next_line().await {
                if layout.upgrade().is_none() {
                    break;
                }
                let text = line.text.trim_end_matches('\r');
                match cycles.step(text) {
                    Step::Quiet => {}
                    Step::Idle => {
                        wisp_sdk::with_plugin(|jest: &mut Jest| {
                            wisp_sdk::info!(
                                "{}: Jest (watch): {text}",
                                jest.workspaces[index].label()
                            );
                        });
                    }
                    Step::Begin => {
                        if let Some(unfinished) = run.take() {
                            done.set(true);
                            cycle_ended(index, generation);
                            unfinished.end()?;
                        }
                        let begun = Run::begin(None, "Jest (watch)")?;
                        done = Rc::new(Cell::new(false));
                        monitor(index, done.clone());
                        wisp_sdk::with_plugin(|jest: &mut Jest| {
                            let ws = &mut jest.workspaces[index];
                            if ws.generation == generation {
                                ws.busy += 1;
                            }
                            jest.refresh_status();
                        });
                        run = Some(begun);
                    }
                    Step::Started => {
                        if let (Some(current), Some(path)) = (&run, cycle::started_file(text)) {
                            wisp_sdk::with_plugin(|jest: &mut Jest| {
                                jest.file_started(index, generation, current, path)
                            })
                            .transpose()?;
                        }
                    }
                    Step::Output => {
                        if let Some(current) = &run {
                            current.append_output(format!("{text}\n"))?;
                        }
                    }
                    Step::End => {
                        let Some(finished) = run.take() else { continue };
                        finished.append_output(format!("{text}\n"))?;
                        done.set(true);
                        let bytes = std::fs::read(&report);
                        wisp_sdk::with_plugin(|jest: &mut Jest| -> Result<()> {
                            let ws = &mut jest.workspaces[index];
                            if ws.generation != generation {
                                return Ok(());
                            }
                            ws.busy = ws.busy.saturating_sub(1);
                            if let Some(parsed) = bytes.ok().and_then(|b| report::parse(&b).ok()) {
                                jest.apply(index, &finished, &Scope::All, parsed)?;
                            }
                            jest.refresh_status();
                            Ok(())
                        })
                        .transpose()?;
                        finished.end()?;
                    }
                }
            }
            let status = process.wait().await;
            done.set(true);
            if let Some(run) = run {
                run.end()?;
            }
            if layout.upgrade().is_none() {
                return Ok(());
            }
            wisp_sdk::with_plugin(|jest: &mut Jest| {
                let ws = &mut jest.workspaces[index];
                if ws.generation != generation {
                    return;
                }
                ws.watch = None;
                ws.busy = 0;
                ws.state = State::Stopped;
                wisp_sdk::warn!("{}: watch mode ended with {status}", ws.label());
                ui::warning(format!(
                    "Jest's watch mode stopped in {} ({status}). Start the runner to resume.",
                    ws.label()
                ));
                jest.refresh_status();
            });
            Ok(())
        });
        Ok(())
    }

    fn run_all(&mut self, workspaces: &[usize]) -> Result<()> {
        let mut jobs = Vec::new();
        for &index in workspaces {
            match self.workspaces[index].state {
                State::Disabled => continue,
                State::Deferred => self.undefer(index)?,
                _ => {}
            }
            let ws = &self.workspaces[index];
            let (target, scope) = ws.tree.target(&Node::Root);
            jobs.push(job(
                index,
                ws.tree.root_id.clone(),
                target,
                scope,
                ws.mode.coverage,
                false,
            ));
        }
        if jobs.is_empty() {
            return Ok(());
        }
        let run = Run::begin(None, "Jest")?;
        self.start_jobs(run, jobs)
    }

    fn toggle_coverage(&mut self, index: usize) -> Result<()> {
        let ws = &mut self.workspaces[index];
        ws.mode.coverage = !ws.mode.coverage;
        wisp_sdk::info!(
            "{}: coverage {}",
            ws.label(),
            if ws.mode.coverage { "on" } else { "off" }
        );
        if ws.watch.is_some() {
            self.restart(index)?;
        }
        Ok(())
    }

    fn workspace_action(&mut self, action: &str, index: usize) -> Result<()> {
        match action {
            "start" => self.restart(index)?,
            "stop" => self.stop(index),
            "toggle-coverage" => self.toggle_coverage(index)?,
            "run-all-tests" => self.run_all(&[index])?,
            _ => {}
        }
        self.refresh_status();
        Ok(())
    }

    /// Asks which workspace, when there are several, then acts on it.
    fn pick_workspace(&mut self, action: String) {
        if self.workspaces.len() == 1 {
            if let Err(e) = self.workspace_action(&action, 0) {
                wisp_sdk::error!("{action}: {e}");
            }
            return;
        }
        let items: Vec<PickItem> = self
            .workspaces
            .iter()
            .map(|w| PickItem::new(w.label()))
            .collect();
        let layout = Rc::downgrade(&self.layout);
        wisp_sdk::spawn(async move {
            let chosen = ui::quick_pick(&items, &PickOptions::new().title("Jest workspace")).await;
            let Some(&[index]) = chosen.as_deref() else {
                return Ok(());
            };
            if layout.upgrade().is_none() {
                return Ok(());
            }
            wisp_sdk::with_plugin(|jest: &mut Jest| jest.workspace_action(&action, index))
                .transpose()?;
            Ok(())
        });
    }

    fn change_run_mode(&mut self, index: usize) {
        let Some(ws) = self.workspaces.get(index) else {
            return;
        };
        let current = ws.mode.clone();
        let with = |kind: ModeKind, test_file_only: bool, deferred: bool| RunMode {
            kind,
            test_file_only,
            deferred,
            ..current.clone()
        };
        // A deferred mode of another type, such as `on-save (deferred)`, is
        // the deferred choice, so the current mode is always one of them.
        let deferred = if current.deferred {
            current.clone()
        } else {
            with(ModeKind::OnDemand, false, true)
        };
        let choices: Vec<(RunMode, &str)> = vec![
            (
                with(ModeKind::Watch, false, false),
                "run tests as files change",
            ),
            (
                with(ModeKind::OnSave, false, false),
                "run related tests on save",
            ),
            (
                with(ModeKind::OnSave, true, false),
                "run a test file when it is saved",
            ),
            (
                with(ModeKind::OnDemand, false, false),
                "run tests only when asked",
            ),
            (deferred, "do nothing until the first run"),
        ];
        // The current mode is picked, so the pick opens on it, and says so.
        let items: Vec<PickItem> = choices
            .iter()
            .map(|(mode, about)| {
                let is_current = *mode == current;
                let about = if is_current {
                    format!("current: {about}")
                } else {
                    (*about).to_owned()
                };
                PickItem::new(mode.label())
                    .description(about)
                    .picked(is_current)
            })
            .collect();
        let title = format!("Jest run mode for {}", ws.label());
        let layout = Rc::downgrade(&self.layout);
        wisp_sdk::spawn(async move {
            let chosen = ui::quick_pick(&items, &PickOptions::new().title(title)).await;
            let Some(&[choice]) = chosen.as_deref() else {
                return Ok(());
            };
            if layout.upgrade().is_none() {
                return Ok(());
            }
            let mode = choices[choice].0.clone();
            wisp_sdk::with_plugin(|jest: &mut Jest| -> Result<()> {
                let ws = &mut jest.workspaces[index];
                if ws.mode == mode {
                    return Ok(());
                }
                wisp_sdk::info!("{}: run mode {}", ws.label(), mode.label());
                ws.mode = mode;
                jest.restart(index)?;
                jest.refresh_status();
                Ok(())
            })
            .transpose()?;
            Ok(())
        });
    }

    /// Writes each workspace's session run mode to the project's settings.
    fn save_run_mode(&mut self) -> Result<()> {
        let virtual_folders = self.workspaces.iter().any(|w| w.cfg.name.is_some());
        if !virtual_folders {
            let Some(ws) = self.workspaces.first() else {
                return Ok(());
            };
            return settings::set("run_mode", ws.mode.to_value(), SettingScope::Project);
        }
        let mut folders = match settings::get_json()?.get("virtual_folders") {
            Some(Value::Array(folders)) => folders.clone(),
            _ => self
                .workspaces
                .iter()
                .filter_map(|ws| {
                    Some(serde_json::json!({
                        "name": ws.cfg.name.as_ref()?, "rootPath": ws.cfg.root
                    }))
                })
                .collect(),
        };
        config::set_folder_run_modes(&mut folders, |name| {
            self.workspaces
                .iter()
                .find(|w| w.cfg.name.as_deref() == Some(name))
                .map(|w| w.mode.to_value())
        });
        settings::set(
            "virtual_folders",
            Value::Array(folders),
            SettingScope::Project,
        )
    }

    /// Run Related Tests: the file itself when it is a test file, or the
    /// tests that depend on it.
    fn run_related(&mut self, invocation: &Invocation) -> Result<()> {
        let path = match invocation.path() {
            Some(path) => path.to_owned(),
            None => match workspace::active_editor()? {
                Some(editor) => editor.path,
                None => {
                    ui::warning("Open a test or source file to run its related tests.");
                    return Ok(());
                }
            },
        };
        let mut jobs = Vec::new();
        for index in 0..self.workspaces.len() {
            if self.workspaces[index].state == State::Disabled {
                continue;
            }
            if self.workspaces[index].state == State::Deferred {
                self.undefer(index)?;
            }
            let ws = &self.workspaces[index];
            let Some(rel) = ws.tree.relative(&path) else {
                continue;
            };
            if !ws.tree.owns(&rel) {
                continue;
            }
            let coverage = ws.mode.coverage;
            if ws.tree.files.contains_key(&rel) {
                let (target, scope) = ws.tree.target(&Node::File { rel: rel.clone() });
                jobs.push(job(
                    index,
                    ws.tree.file_id(&rel),
                    target,
                    scope,
                    coverage,
                    false,
                ));
            } else {
                jobs.push(job(
                    index,
                    ws.tree.root_id.clone(),
                    Target::Related(path.clone()),
                    Scope::All,
                    coverage,
                    false,
                ));
            }
        }
        if jobs.is_empty() {
            ui::warning("This file isn't in a Jest workspace.");
            return Ok(());
        }
        let run = Run::begin(None, "Jest")?;
        self.start_jobs(run, jobs)
    }

    fn update_snapshot(&mut self, invocation: &Invocation) -> Result<()> {
        let Some(id) = invocation.test_item.clone() else {
            ui::warning("Choose a test item to update its snapshots.");
            return Ok(());
        };
        let Some(index) = self.ws_of_item(&id) else {
            return Err(format!("no test item `{id}`").into());
        };
        let ws = &self.workspaces[index];
        let Some(node) = ws.tree.node(&id).cloned() else {
            return Ok(());
        };
        let (target, scope) = ws.tree.target(&node);
        let update = job(index, id, target, scope, ws.mode.coverage, true);
        let run = Run::begin(None, "Jest (update snapshot)")?;
        self.start_jobs(run, vec![update])
    }

    /// Debug Test: a js-debug session with the `${jest.*}` variables set.
    fn debug_request(&mut self, request: &RunRequest) -> Result<()> {
        let run = Run::answer(request, "Jest (debug)")?;
        let found = request.include.first().and_then(|id| {
            let index = self.ws_of_item(id)?;
            Some((index, self.workspaces[index].tree.node(id)?.clone()))
        });
        let Some((index, node)) = found else {
            ui::warning("Choose a test or a test file to debug.");
            return run.end();
        };
        let ws = &self.workspaces[index];
        let (target, _) = ws.tree.target(&node);
        let file = Tree::file_of(&node).map(|rel| ws.tree.absolute(rel));
        let base = file
            .as_deref()
            .and_then(|f| f.rsplit('/').next())
            .unwrap_or("all tests")
            .to_owned();
        let (name_pattern, label) = match &target {
            Target::Tests { name, .. } => (Some(name.clone()), node_label(&node).unwrap_or(base)),
            _ => (None, base),
        };
        let vars = debugcfg::Vars {
            test_file_pattern: file.as_deref().map(|f| cli::path_pattern(f, true)),
            test_file: file,
            test_name_pattern: name_pattern,
            workspace_folder: self.project_root.clone(),
        };
        let mut launch_files = Vec::new();
        for rel in debugcfg::LAUNCH_FILES {
            let path = format!("{}/{rel}", self.project_root);
            if fs::exists(&path)? {
                launch_files.push((rel, fs::read_to_string(&path)?));
            }
        }
        let launch_files: Vec<(&str, &str)> = launch_files
            .iter()
            .map(|(rel, text)| (*rel, text.as_str()))
            .collect();
        let (template, problems) =
            debugcfg::from_launch_files(&launch_files, ws.cfg.name.as_deref());
        for problem in problems {
            ui::warning(format!(
                "{problem}. Jest skips that file. Fix its JSON to use its configurations."
            ));
        }
        let (source, mut config) = match template {
            Some((path, template)) => {
                let name = template
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                (format!("{path} `{name}`"), template)
            }
            None => {
                let Ok(cli) = &ws.cli else { return run.end() };
                // pnpm's .bin/jest is a shell script. js-debug needs the Node entry.
                let entry = format!("{}/{JEST_ENTRY}", ws.tree.absolute(&ws.cfg.root));
                let words = if ws.cfg.jest_command_line.is_empty() && cli.program == "node" {
                    cli.args.clone()
                } else if ws.cfg.jest_command_line.is_empty() && fs::exists(&entry).unwrap_or(false)
                {
                    vec![entry]
                } else {
                    std::iter::once(cli.program.clone())
                        .chain(cli.args.iter().cloned())
                        .collect()
                };
                let config = debugcfg::generated(
                    &words,
                    &self.project_root,
                    &ws.tree.absolute(&ws.cfg.root),
                    ws.cfg.use_dashed_args,
                );
                ("the Jest command line".to_owned(), config)
            }
        };
        debugcfg::substitute(&mut config, &vars);
        if !ws.cfg.node_env.is_empty()
            && let Some(fields) = config.as_object_mut()
            && let Some(env) = fields
                .entry("env")
                .or_insert_with(|| Value::Object(Default::default()))
                .as_object_mut()
        {
            for (key, value) in &ws.cfg.node_env {
                env.entry(key.clone())
                    .or_insert_with(|| Value::String(value.clone()));
            }
        }
        let (kind, config) = debugcfg::split_type(config);
        let name = format!("Debug {label}");
        wisp_sdk::info!(
            "{}: {}",
            ws.label(),
            debugcfg::describe(&name, &source, &config)
        );
        let session = match debug::start_test(&run, &name, &kind, &config) {
            Ok(session) => session,
            Err(e) => {
                ui::error(format!("Jest couldn't start the debugger: {e}"));
                return run.end();
            }
        };
        wisp_sdk::spawn(async move {
            session.ended().await;
            run.end()
        });
        Ok(())
    }

    fn ws_of_item(&self, id: &str) -> Option<usize> {
        self.workspaces
            .iter()
            .position(|w| w.tree.node(id).is_some())
    }

    fn ws_of_path(&self, path: &str) -> Option<usize> {
        self.workspaces.iter().position(|w| {
            w.state != State::Disabled && w.tree.relative(path).is_some_and(|rel| w.tree.owns(&rel))
        })
    }

    fn ws_of_invocation(&self, invocation: &Invocation) -> Option<usize> {
        let path = match invocation.path() {
            Some(path) => Some(path.to_owned()),
            None => workspace::active_editor().ok().flatten().map(|e| e.path),
        };
        path.and_then(|p| self.ws_of_path(&p)).or(self.active)
    }

    /// The status item: the active workspace's mode and its test files'
    /// outcomes.
    fn refresh_status(&mut self) {
        let index = self.active.unwrap_or(0);
        let Some(ws) = self
            .workspaces
            .get(index)
            .filter(|w| w.state != State::Disabled)
        else {
            ui::clear_status("jest");
            return;
        };
        let name = match &ws.cfg.name {
            Some(name) => format!("Jest ({name})"),
            None => "Jest".to_owned(),
        };
        let mode = if ws.state == State::Deferred {
            "deferred".to_owned()
        } else {
            ws.mode.label()
        };
        let coverage = if ws.mode.coverage { " + coverage" } else { "" };
        let (state, state_tip) = match ws.state {
            State::Stopped => (" (stopped)", ", stopped"),
            _ if ws.busy > 0 => (" (running)", ", running"),
            _ => ("", ""),
        };
        let count = |wanted: Outcome| {
            ws.outcomes
                .iter()
                .filter(|(rel, f)| f.outcome() == Some(wanted) && ws.tree.files.contains_key(*rel))
                .count()
        };
        let (passed, failed) = (count(Outcome::Passed), count(Outcome::Failed));
        let unknown = ws.tree.files.len().saturating_sub(passed + failed);
        let text = format!("{name}: {mode}{coverage}{state} | ✓ {passed} ✗ {failed} ? {unknown}");
        let tooltip = format!(
            "Jest in {}: run mode {mode}{state_tip}, coverage {}. Test files: {passed} passed, {failed} failed, {unknown} not run. Click to show the output.",
            ws.label(),
            if ws.mode.coverage { "on" } else { "off" },
        );
        if let Err(e) = ui::set_status(
            "jest",
            &StatusItem::new(text)
                .tooltip(tooltip)
                .command("reveal-output"),
        ) {
            wisp_sdk::warn!("status: {e}");
        }
    }
}

/// A block's or a result's full name, for a debug session's title.
fn node_label(node: &Node) -> Option<String> {
    match node {
        Node::Block {
            full: Some(full), ..
        }
        | Node::Result { full, .. } => Some(full.clone()),
        Node::Block {
            anchor: Some(anchor),
            ..
        } => Some(anchor.clone()),
        _ => None,
    }
}

/// A failure message: the text without its stack, the place at the
/// `expect` in the test file, the diff, and the stack in the project.
fn failure(
    text: &str,
    detail: Option<&Value>,
    path: &str,
    location: Option<report::Loc>,
    project_root: &str,
) -> Message {
    let text = report::strip_ansi(text);
    let frames = report::frames(&text, project_root);
    let body = report::without_stack(&text);
    let body = body
        .strip_prefix("Error: ")
        .filter(|b| b.starts_with("expect("))
        .unwrap_or(&body);
    let mut message = Message::new(body);
    let at = frames
        .iter()
        .find(|f| f.path == path)
        .map(|f| Position::new(f.line, f.column))
        .or_else(|| {
            location.map(|l| Position::new(l.line.saturating_sub(1), l.column.saturating_sub(1)))
        });
    if let Some(at) = at {
        message = message.location(Location::at(path, Range::point(at)));
    }
    if let Some((expected, actual)) = report::diff(detail) {
        message = message.diff(expected, actual);
    }
    for frame in frames {
        message = message.frame(Location::at(
            &frame.path,
            Range::point(Position::new(frame.line, frame.column)),
        ));
    }
    message
}

fn parse_or_log(path: &str) -> Vec<discover::Block> {
    match discover::parse_file(path) {
        Ok(blocks) => blocks,
        Err(e) => {
            wisp_sdk::warn!("{e}");
            Vec::new()
        }
    }
}

fn is_source(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    matches!(
        ext,
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts"
    )
}

fn report_problems(problems: &[String]) {
    for problem in problems {
        wisp_sdk::warn!("{problem}");
        ui::warning(format!("Jest settings: {problem}"));
    }
}

/// Watches the project's source files for test files that come, change
/// or go.
fn watch_files() -> Result<()> {
    let mut watch = workspace::watch(SOURCE_GLOBS)?;
    wisp_sdk::spawn(async move {
        loop {
            let changes = watch.changed().await;
            wisp_sdk::with_plugin(|jest: &mut Jest| jest.apply_changes(changes)).transpose()?;
        }
    });
    Ok(())
}

/// Warns once a run goes past `monitorLongRun`, unless `done` is set by then.
fn monitor(index: usize, done: Rc<Cell<bool>>) {
    let Some((Some(limit), label)) = wisp_sdk::with_plugin(|jest: &mut Jest| {
        (
            jest.workspaces[index].cfg.monitor_long_run,
            jest.workspaces[index].label().to_owned(),
        )
    }) else {
        return;
    };
    wisp_sdk::spawn(async move {
        runtime::sleep(Duration::from_millis(limit)).await;
        if done.get() {
            return Ok(());
        }
        let mut notice = ui::notify(
            Level::Warning,
            format!(
                "Jest has run for more than {} s in {label}. A test may hang: run fewer tests, or turn this warning off.",
                limit / 1000
            ),
            &["Turn Off"],
        );
        if notice.action().await == "Turn Off" {
            settings::set("monitor_long_run", "off", SettingScope::User)?;
        }
        Ok(())
    });
}

/// A workspace's run mode after its settings changed from `old` to `new`:
/// the session's, unless the saved run mode changed. Only Wisp starting the
/// plugin takes the saved one regardless.
fn session_mode(old: &WorkspaceConfig, session: &RunMode, new: &WorkspaceConfig) -> RunMode {
    if old.run_mode == new.run_mode {
        session.clone()
    } else {
        new.run_mode.clone()
    }
}

/// A watch cycle's run ended without results: it no longer counts as busy.
fn cycle_ended(index: usize, generation: u64) {
    wisp_sdk::with_plugin(|jest: &mut Jest| {
        let ws = &mut jest.workspaces[index];
        if ws.generation == generation {
            ws.busy = ws.busy.saturating_sub(1);
        }
        jest.refresh_status();
    });
}

wisp_sdk::export!(Jest);
