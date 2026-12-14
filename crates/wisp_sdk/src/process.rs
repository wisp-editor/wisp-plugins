//! Programs the plugin runs (`wisp:process`), with pipes for stdin, stdout
//! and stderr. No shell and no terminal are involved.
//!
//! Each program needs its file name under `[capabilities] process` in
//! `wisp-plugin.toml`, such as `process = ["jest", "npx"]`. `program` is a
//! bare name, looked up on the `PATH` of the user's login shell, or a path
//! inside the project, such as `node_modules/.bin/jest`.
//!
//! [`Process::spawn`] returns at once. Output arrives in chunks of at most
//! 64 KiB, read through [`Process::output`], and the end through
//! [`Process::wait`]:
//!
//! ```no_run
//! use wisp_sdk::process::{Command, Process};
//!
//! wisp_sdk::spawn(async {
//!     let mut jest = Process::spawn(Command::new("jest").args(["--json", "--watch"]))?;
//!     let mut output = jest.output();
//!     while let Some(line) = output.next_line().await {
//!         wisp_sdk::info!("{:?}: {}", line.pipe, line.text);
//!     }
//!     let status = jest.wait().await;
//!     wisp_sdk::info!("jest ended: {status}");
//!     Ok(())
//! });
//! ```
//!
//! A [`Process`] and its [`Output`] take the process's events while either
//! lives. Once both drop, or after [`Process::detach`], the events go to
//! [`Plugin::process_output`](crate::Plugin::process_output) and
//! [`Plugin::process_exited`](crate::Plugin::process_exited). Dropping
//! doesn't stop the process; [`Process::kill`] does, and every process
//! stops when the plugin does.

use std::{collections::VecDeque, fmt, path::Path, rc::Rc};

use crate::{
    Error, Result,
    bindings::{exports::wisp::process::events, wisp::process::host},
    executor::{self, Guard, Route, Shared},
    host::inside_wisp,
    view::Log,
};

pub use events::{ExitStatus, Pipe};
pub use host::{CargoPlatform, CargoScope, Command, ListMode, ProcessId, Signal, SupportPrepend};

/// The project's target interpreter for a directed collection or run.
#[derive(Clone, Debug)]
pub struct ProjectPython(host::SelectedPython);

impl ProjectPython {
    /// Selects the interpreter at a project-relative directory, or the workspace's Python project.
    pub fn for_collection(collection: u64, directory: Option<&str>) -> Result<Self> {
        Self::select(host::PythonOperation::Collection(collection), directory)
    }

    /// Selects the same project interpreter for a Run or Debug Test request.
    pub fn for_run(run: &crate::testing::Run, directory: Option<&str>) -> Result<Self> {
        Self::select(host::PythonOperation::Run(run.id()), directory)
    }

    fn select(operation: host::PythonOperation, directory: Option<&str>) -> Result<Self> {
        inside_wisp("process.project-python");
        host::project_python(operation, directory)
            .map(Self)
            .map_err(|e| Error::host("process.project-python", e))
    }

    /// Interpreter invocation path, for diagnostics.
    pub fn executable(&self) -> &str {
        &self.0.executable
    }

    /// Directory shared by collection, Run and Debug.
    pub fn directory(&self) -> &str {
        &self.0.directory
    }

    /// Starts the selected Python with these arguments and environment overrides.
    pub fn spawn(&self, args: &[String], env: &[(String, String)]) -> Result<Process> {
        self.spawn_selected(args, env, None)
    }

    /// Starts the selected Python with the private support directory on its search path.
    pub fn spawn_with_support(
        &self,
        args: &[String],
        env: &[(String, String)],
        prepend: &SupportPrepend,
    ) -> Result<Process> {
        self.spawn_selected(args, env, Some(prepend))
    }

    fn spawn_selected(
        &self,
        args: &[String],
        env: &[(String, String)],
        prepend: Option<&SupportPrepend>,
    ) -> Result<Process> {
        inside_wisp("process.spawn-python");
        host::spawn_python(self.0.handle, args, env, prepend)
            .map(Process::attached)
            .map_err(|e| Error::host("process.spawn-python", e))
    }

    /// Starts debugpy for this selection with the same support-directory prepend.
    pub fn debug_with_support(
        &self,
        run: &crate::testing::Run,
        name: &str,
        configuration: &impl serde::Serialize,
        prepend: &SupportPrepend,
    ) -> Result<crate::debug::Session> {
        self.debug_selected(run, name, configuration, Some(prepend))
    }

    /// Starts debugpy using this selection for its target and cwd. The launch
    /// configuration supplies the module or program, arguments and environment.
    pub fn debug(
        &self,
        run: &crate::testing::Run,
        name: &str,
        configuration: &impl serde::Serialize,
    ) -> Result<crate::debug::Session> {
        self.debug_selected(run, name, configuration, None)
    }

    fn debug_selected(
        &self,
        run: &crate::testing::Run,
        name: &str,
        configuration: &impl serde::Serialize,
        prepend: Option<&SupportPrepend>,
    ) -> Result<crate::debug::Session> {
        inside_wisp("debug.start-python-test");
        let config = serde_json::to_string(configuration)
            .map_err(|e| Error::new(crate::ErrorKind::InvalidArgument, e.to_string()))?;
        crate::bindings::wisp::debug::host::start_python_test(
            run.id(),
            self.0.handle,
            name,
            &config,
            prepend,
        )
        .map(crate::debug::Session::attached)
        .map_err(|e| Error::host("debug.start-python-test", e))
    }
}

/// Host-readable path of one file declared under `[capabilities] support-files`.
/// Use it in arguments to a program or the selected Python debugger.
pub fn support_file(file: &str) -> Result<std::path::PathBuf> {
    inside_wisp("process.support-file");
    host::support_file(file)
        .map(Into::into)
        .map_err(|e| Error::host("process.support-file", e))
}

/// Host-native parent directory of a declared file for an argument or environment variable.
pub fn support_directory(file: &str) -> Result<std::path::PathBuf> {
    inside_wisp("process.support-directory");
    host::support_directory(file)
        .map(Into::into)
        .map_err(|e| Error::host("process.support-directory", e))
}

impl SupportPrepend {
    /// Prepend this file's containing directory to the child's search variable.
    pub fn new(file: impl Into<String>, variable: impl Into<String>) -> Self {
        Self {
            file: file.into(),
            variable: variable.into(),
        }
    }
}

/// A directed Cargo collection generation. A replacement or cancellation
/// retires the generation and all its harness handles.
#[derive(Clone, Copy, Debug)]
pub struct CargoBuild(u64);

impl CargoBuild {
    /// Starts Cargo metadata. Drain or route the process output as usual.
    pub fn prepare(collection: u64, scope: &CargoScope) -> Result<(Self, Process)> {
        inside_wisp("process.cargo-prepare");
        let build = host::cargo_prepare(collection, scope)
            .map_err(|e| Error::host("process.cargo-prepare", e))?;
        Ok((Self(build.generation), Process::attached(build.process)))
    }

    /// Starts metadata for an active, user-requested Debug run. Requires the
    /// debug grant in addition to the normal scoped Cargo grants.
    pub fn prepare_debug(run: &crate::testing::Run, scope: &CargoScope) -> Result<(Self, Process)> {
        inside_wisp("debug.prepare-cargo-test");
        let build = crate::bindings::wisp::debug::host::prepare_cargo_test(run.id(), scope)
            .map_err(|e| Error::host("debug.prepare-cargo-test", e))?;
        Ok((Self(build.generation), Process::attached(build.process)))
    }

    /// Start the no-run build after the metadata process exits successfully.
    pub fn compile(self) -> Result<Process> {
        inside_wisp("process.cargo-compile");
        host::cargo_compile(self.0)
            .map(Process::attached)
            .map_err(|e| Error::host("process.cargo-compile", e))
    }

    /// The verified test targets after a successful build.
    pub fn artifacts(self) -> Result<Vec<CargoArtifact>> {
        inside_wisp("process.cargo-artifacts");
        let rows =
            host::cargo_artifacts(self.0).map_err(|e| Error::host("process.cargo-artifacts", e))?;
        Ok(rows
            .into_iter()
            .map(|r| CargoArtifact {
                generation: self,
                handle: r.handle,
                package_id: r.package_id,
                target_name: r.target_name,
                target_kind: r.target_kind,
                platform: r.platform,
                source: r.source,
            })
            .collect())
    }
}

/// A test harness from a specific successful build. Its handle stays private.
#[derive(Clone, Debug)]
pub struct CargoArtifact {
    generation: CargoBuild,
    handle: u64,
    pub package_id: String,
    pub target_name: String,
    pub target_kind: Vec<String>,
    pub platform: CargoPlatform,
    pub source: String,
}

impl CargoArtifact {
    /// Starts one normal or ignored-only listing in the target's launch context.
    pub fn list(&self, mode: ListMode) -> Result<Process> {
        self.start(mode, false)
    }

    /// Retry a failed direct listing through Cargo for the same package/target.
    pub fn list_via_cargo(&self, mode: ListMode) -> Result<Process> {
        self.start(mode, true)
    }

    /// Starts the preferred native adapter on a verified local debug artifact.
    /// Pass one complete name from its libtest listing.
    pub fn debug(&self, test: &str, ignored: bool) -> Result<crate::debug::Session> {
        inside_wisp("debug.start-cargo-test");
        crate::bindings::wisp::debug::host::start_cargo_test(
            self.generation.0,
            self.handle,
            test,
            ignored,
        )
        .map(crate::debug::Session::attached)
        .map_err(|e| Error::host("debug.start-cargo-test", e))
    }

    fn start(&self, mode: ListMode, via_cargo: bool) -> Result<Process> {
        inside_wisp("process.cargo-list");
        host::cargo_list(self.generation.0, self.handle, mode, via_cargo)
            .map(Process::attached)
            .map_err(|e| Error::host("process.cargo-list", e))
    }
}

impl Command {
    /// Runs `program`, a bare name such as `jest` or a path inside the
    /// project, with no arguments, in the project root, with an empty stdin.
    ///
    /// ```
    /// use wisp_sdk::process::Command;
    ///
    /// let command = Command::new("npx")
    ///     .args(["jest", "--json"])
    ///     .arg("--ci")
    ///     .cwd("packages/app")
    ///     .env("CI", "true");
    /// assert_eq!(command.args, ["jest", "--json", "--ci"]);
    /// assert_eq!(command.cwd.as_deref(), Some("packages/app"));
    /// ```
    pub fn new(program: impl Into<String>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            cwd: None,
            env: Vec::new(),
            stdin: false,
        }
    }

    /// Adds an argument.
    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    /// Adds arguments.
    pub fn args<I>(mut self, args: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    /// Sets the working directory: absolute, or relative to the project
    /// root, and inside the project either way.
    pub fn cwd(mut self, dir: impl AsRef<Path>) -> Self {
        self.cwd = Some(dir.as_ref().to_string_lossy().into_owned());
        self
    }

    /// Adds a variable to the environment the process gets, which starts
    /// as the user's login shell's.
    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Keeps stdin open as a pipe for [`Process::write_stdin`] when
    /// `piped` is true. By default the process gets an empty stdin.
    pub fn stdin(mut self, piped: bool) -> Self {
        self.stdin = piped;
        self
    }

    /// Spawn with the parent directory of a declared support file prepended to a child variable.
    pub fn spawn_with_support(self, prepend: &SupportPrepend) -> Result<Process> {
        inside_wisp("process.spawn-with-support");
        host::spawn_with_support(&self, prepend)
            .map(Process::attached)
            .map_err(|e| Error::host("process.spawn-with-support", e))
    }

    /// Starts the command, as [`Process::spawn`] does.
    pub fn spawn(self) -> Result<Process> {
        Process::spawn(self)
    }
}

impl ExitStatus {
    /// Whether the process exited with code 0.
    ///
    /// ```
    /// use wisp_sdk::process::ExitStatus;
    ///
    /// assert!(ExitStatus { code: Some(0), signal: None }.success());
    /// assert!(!ExitStatus { code: None, signal: Some(9) }.success());
    /// ```
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }
}

impl fmt::Display for ExitStatus {
    /// "exit code 1", "signal 9", or "an unknown status".
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.code, self.signal) {
            (Some(code), _) => write!(f, "exit code {code}"),
            (None, Some(signal)) => write!(f, "signal {signal}"),
            (None, None) => f.write_str("an unknown status"),
        }
    }
}

/// Bytes a process wrote to one pipe, as they arrived. Lines may be split
/// across chunks; [`Output::next_line`] joins them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub pipe: Pipe,
    pub bytes: Vec<u8>,
}

/// A line a process wrote to one pipe, without its line ending (`\n` or
/// `\r\n`), decoded as UTF-8 with invalid bytes replaced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub pipe: Pipe,
    pub text: String,
}

/// What [`Process::wait_with_output`] collects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Captured {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct ProcessState {
    chunks: VecDeque<Chunk>,
    status: Option<ExitStatus>,
}

/// An event for a process, as the route hands it on.
pub(crate) enum ProcessEvent {
    Output(Pipe, Vec<u8>),
    Exited(ExitStatus),
}

impl ProcessState {
    pub(crate) fn apply(&mut self, event: ProcessEvent) {
        match event {
            ProcessEvent::Output(pipe, bytes) => self.chunks.push_back(Chunk { pipe, bytes }),
            ProcessEvent::Exited(status) => self.status = Some(status),
        }
    }
}

/// A running program, from [`Process::spawn`].
pub struct Process {
    id: ProcessId,
    state: Shared<ProcessState>,
    guard: Rc<Guard>,
}

impl Process {
    /// Starts `command` and returns at once.
    ///
    /// Fails with [`ErrorKind::MissingCapability`](crate::ErrorKind) when
    /// the program isn't under `[capabilities] process`,
    /// [`ErrorKind::NotFound`](crate::ErrorKind) when it isn't on the `PATH`
    /// or in the project or the working directory doesn't exist,
    /// [`ErrorKind::InvalidArgument`](crate::ErrorKind) for an absolute
    /// program path or a working directory outside the project, or an
    /// environment variable name that is empty or holds `=`,
    /// [`ErrorKind::Unavailable`](crate::ErrorKind) in a window without a
    /// project folder, and [`ErrorKind::Io`](crate::ErrorKind) when the
    /// system can't start it.
    ///
    /// ```no_run
    /// use wisp_sdk::process::{Command, Process};
    ///
    /// # fn run() -> wisp_sdk::Result<()> {
    /// let jest = Process::spawn(Command::new("jest").arg("--listTests"))?;
    /// wisp_sdk::spawn(async move {
    ///     let captured = jest.wait_with_output().await;
    ///     wisp_sdk::info!("{}", String::from_utf8_lossy(&captured.stdout));
    ///     Ok(())
    /// });
    /// # Ok(())
    /// # }
    /// ```
    pub fn spawn(command: Command) -> Result<Process> {
        inside_wisp("process.spawn");
        let id = host::spawn(&command)
            .map_err(|e| Error::from(e).context(format!("process.spawn `{}`", command.program)))?;
        Ok(Self::attached(id))
    }

    pub(crate) fn attached(id: ProcessId) -> Self {
        let state = Shared::new(ProcessState::default());
        let guard = Rc::new(executor::register(Route::Process(id), &state));
        Self { id, state, guard }
    }

    /// The process's id, which the plugin's handlers see once it's
    /// detached.
    pub fn id(&self) -> ProcessId {
        self.id
    }

    /// The process's output, to read as it arrives. Take it once: two
    /// readers would split the chunks between them. It may move to another
    /// task, and keeps taking the output after the [`Process`] drops.
    pub fn output(&self) -> Output {
        Output {
            state: self.state.clone(),
            partial: [Vec::new(), Vec::new()],
            _guard: self.guard.clone(),
        }
    }

    /// Waits until the process ends. Output not read yet stays readable.
    pub async fn wait(&self) -> ExitStatus {
        self.state.wait(|state| state.status).await
    }

    /// How the process ended, or `None` while it runs.
    pub fn try_status(&self) -> Option<ExitStatus> {
        self.state.with(|state| state.status)
    }

    /// Waits until the process ends and collects what it wrote and nobody
    /// read yet, like `std::process::Child::wait_with_output`.
    pub async fn wait_with_output(self) -> Captured {
        let status = self.wait().await;
        let mut captured = Captured {
            status,
            stdout: Vec::new(),
            stderr: Vec::new(),
        };
        self.state.with(|state| {
            for chunk in state.chunks.drain(..) {
                match chunk.pipe {
                    Pipe::Stdout => captured.stdout.extend(chunk.bytes),
                    Pipe::Stderr => captured.stderr.extend(chunk.bytes),
                }
            }
        });
        captured
    }

    /// Writes to the process's stdin, which needs
    /// [`Command::stdin(true)`](Command::stdin).
    /// A blocked write times out after three seconds. Wisp closes stdin
    /// and stops the process because part of the payload may have landed.
    pub fn write_stdin(&self, bytes: impl AsRef<[u8]>) -> Result<()> {
        inside_wisp("process.write-stdin");
        host::write_stdin(self.id, bytes.as_ref())
            .map_err(|e| Error::host("process.write-stdin", e))
    }

    /// Closes the process's stdin, which many programs read as the end of
    /// their input.
    pub fn close_stdin(&self) -> Result<()> {
        inside_wisp("process.close-stdin");
        host::close_stdin(self.id).map_err(|e| Error::host("process.close-stdin", e))
    }

    /// Sends `signal` to the process's whole group. Its end arrives
    /// through [`Process::wait`] as usual. Fails with
    /// [`ErrorKind::NotFound`](crate::ErrorKind) once it has exited.
    pub fn kill(&self, signal: Signal) -> Result<()> {
        inside_wisp("process.kill");
        host::kill(self.id, signal).map_err(|e| Error::host("process.kill", e))
    }

    /// Asks the process to stop (SIGTERM to its group).
    pub fn terminate(&self) -> Result<()> {
        self.kill(Signal::Terminate)
    }

    /// Interrupts the process, as Ctrl+C does (SIGINT to its group).
    pub fn interrupt(&self) -> Result<()> {
        self.kill(Signal::Interrupt)
    }

    /// Sends the process's stdout and stderr into a log stream as they
    /// arrive, interleaved, without passing through the plugin: from now
    /// on [`Process::output`] gets nothing, and [`Process::wait`] still
    /// ends. Call it right after [`Process::spawn`]; output that arrived in
    /// between goes to the stream too. Fails with
    /// [`ErrorKind::NotFound`](crate::ErrorKind) for a process that exited
    /// or a stream that ended.
    ///
    /// ```no_run
    /// use wisp_sdk::{process::Command, view::Log};
    ///
    /// # fn follow(log: &Log) -> wisp_sdk::Result<()> {
    /// Command::new("docker")
    ///     .args(["logs", "-f", "web-1"])
    ///     .spawn()?
    ///     .pipe_to(log)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn pipe_to(&self, log: &Log) -> Result<()> {
        Log::pipe(self.id, log)
    }

    /// Lets go of the process: its output and end go to
    /// [`Plugin::process_output`](crate::Plugin::process_output) and
    /// [`Plugin::process_exited`](crate::Plugin::process_exited) from now
    /// on, even while an [`Output`] lives. Returns its id.
    pub fn detach(self) -> ProcessId {
        let id = self.id;
        let route = Route::Process(id);
        drop(self);
        executor::unregister(route);
        id
    }
}

/// A process's output from [`Process::output`]: chunks or lines, in order,
/// stdout and stderr interleaved as they arrived.
pub struct Output {
    state: Shared<ProcessState>,
    /// The unfinished last line of stdout and of stderr.
    partial: [Vec<u8>; 2],
    _guard: Rc<Guard>,
}

impl Output {
    /// The next chunk, or `None` once the process has exited and every
    /// chunk is read.
    pub async fn next(&mut self) -> Option<Chunk> {
        self.state
            .wait(|state| match state.chunks.pop_front() {
                Some(chunk) => Some(Some(chunk)),
                None => state.status.map(|_| None),
            })
            .await
    }

    /// The next whole line, from either pipe, or `None` once the process
    /// has exited and every line is read. A last line without a line
    /// ending comes out after the process exits.
    pub async fn next_line(&mut self) -> Option<Line> {
        loop {
            if let Some(line) = self.split_line() {
                return Some(line);
            }
            match self.next().await {
                Some(chunk) => self.partial[pipe_slot(chunk.pipe)].extend(chunk.bytes),
                None => return self.flush_line(),
            }
        }
    }

    /// A finished line from the partial buffers, stdout's first.
    fn split_line(&mut self) -> Option<Line> {
        for pipe in [Pipe::Stdout, Pipe::Stderr] {
            let buffer = &mut self.partial[pipe_slot(pipe)];
            if let Some(end) = buffer.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = buffer.drain(..=end).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Some(Line {
                    pipe,
                    text: String::from_utf8_lossy(&line).into_owned(),
                });
            }
        }
        None
    }

    /// An unterminated last line, once nothing more will arrive.
    fn flush_line(&mut self) -> Option<Line> {
        for pipe in [Pipe::Stdout, Pipe::Stderr] {
            let buffer = &mut self.partial[pipe_slot(pipe)];
            if !buffer.is_empty() {
                let line = std::mem::take(buffer);
                return Some(Line {
                    pipe,
                    text: String::from_utf8_lossy(&line).into_owned(),
                });
            }
        }
        None
    }
}

fn pipe_slot(pipe: Pipe) -> usize {
    match pipe {
        Pipe::Stdout => 0,
        Pipe::Stderr => 1,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::executor::{deliver, run_until_stalled, spawn};

    fn output(id: ProcessId, pipe: Pipe, bytes: &str) -> bool {
        let bytes = bytes.as_bytes().to_vec();
        deliver::<ProcessState>(Route::Process(id), |s| {
            s.apply(ProcessEvent::Output(pipe, bytes))
        })
    }

    fn exited(id: ProcessId, code: i32) -> bool {
        deliver::<ProcessState>(Route::Process(id), |s| {
            s.apply(ProcessEvent::Exited(ExitStatus {
                code: Some(code),
                signal: None,
            }))
        })
    }

    #[test]
    fn commands_build_the_record_the_host_takes() {
        let command = Command::new("jest")
            .args(["--json", "--watch"])
            .env("CI", "1")
            .stdin(true);
        assert_eq!(
            command,
            Command {
                program: "jest".into(),
                args: vec!["--json".into(), "--watch".into()],
                cwd: None,
                env: vec![("CI".into(), "1".into())],
                stdin: true,
            }
        );
    }

    #[test]
    fn lines_join_across_chunks_and_pipes_stay_apart() {
        let lines = Rc::new(RefCell::new(Vec::new()));
        let seen = lines.clone();
        let process = Process::attached(3);
        let mut out = process.output();
        spawn(async move {
            while let Some(line) = out.next_line().await {
                seen.borrow_mut().push((line.pipe, line.text));
            }
            let status = process.wait().await;
            seen.borrow_mut().push((Pipe::Stdout, status.to_string()));
            Ok(())
        });
        run_until_stalled();
        assert!(output(3, Pipe::Stdout, "PASS src/a.te"));
        assert!(output(3, Pipe::Stderr, "warn: slow\r\n"));
        assert!(output(3, Pipe::Stdout, "st.ts\nFAIL src/b"));
        run_until_stalled();
        assert!(exited(3, 1));
        run_until_stalled();
        assert_eq!(
            *lines.borrow(),
            [
                (Pipe::Stderr, "warn: slow".to_owned()),
                (Pipe::Stdout, "PASS src/a.test.ts".to_owned()),
                (Pipe::Stdout, "FAIL src/b".to_owned()),
                (Pipe::Stdout, "exit code 1".to_owned()),
            ]
        );
    }

    #[test]
    fn wait_with_output_collects_what_was_not_read() {
        let captured = Rc::new(RefCell::new(None));
        let slot = captured.clone();
        let process = Process::attached(5);
        spawn(async move {
            *slot.borrow_mut() = Some(process.wait_with_output().await);
            Ok(())
        });
        output(5, Pipe::Stdout, "a");
        output(5, Pipe::Stderr, "e");
        output(5, Pipe::Stdout, "b");
        exited(5, 0);
        run_until_stalled();
        let captured = captured.borrow_mut().take().expect("finished");
        assert!(captured.status.success());
        assert_eq!(captured.stdout, b"ab");
        assert_eq!(captured.stderr, b"e");
    }

    #[test]
    fn output_outlives_the_process_handle_and_detach_lets_go() {
        let process = Process::attached(8);
        let out = process.output();
        drop(process);
        assert!(output(8, Pipe::Stdout, "still mine"));
        drop(out);
        assert!(!output(8, Pipe::Stdout, "the handler's"));

        let process = Process::attached(9);
        let _out = process.output();
        assert_eq!(process.detach(), 9);
        assert!(!output(9, Pipe::Stdout, "the handler's"));
    }

    #[test]
    fn exit_statuses_read_plainly() {
        let signal = ExitStatus {
            code: None,
            signal: Some(15),
        };
        assert_eq!(signal.to_string(), "signal 15");
        assert!(!signal.success());
    }
}
