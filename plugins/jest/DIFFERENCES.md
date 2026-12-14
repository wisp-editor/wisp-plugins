# Known differences from vscode-jest 6.4.4

## Out of scope, by design

- **`jest.shell`**: Wisp runs programs without a shell, with the login
  shell's environment. `jestCommandLine` is split into words with shell rules.
- **`jest.coverageFormatter` and `jest.coverageColors`**: Wisp draws coverage
  itself (red and yellow bands while Show Coverage is on).
- **`jest.outputConfig` and auto focus** (also the deprecated
  `autoRevealOutput` and `autoClearTerminal`, and the Save Current Output
  Config and Disable Auto Focus commands): the Testing tool decides. A run the
  user asks for brings it forward; runs the plugin starts (watch, on-save)
  don't.
- **`jest.debugMode`**: the plugin's log (Show Log) holds what it does, every
  spawn included, and each debug configuration it starts on one info line:
  its name, where it came from (a launch file and the configuration's name,
  or the Jest command line), `program` (or `runtimeExecutable`), `args`,
  `cwd`, and `env`'s variable names without their values.
- **`jest.parserPluginOptions`**: tests are found with tree-sitter queries,
  not Babel.
- **Failures in the Problems list**: plugins can't add diagnostics; failures
  show in the Testing tool and inline at the `expect`.
- **The Setup Extension wizard** and the quick-fix chooser.

## Other differences

- **View Snapshot** (gutter) isn't there; Update Snapshot is, in every Testing
  row's menu and in a test mark's menu when the test calls a snapshot matcher.
- **Status bar:** one item, `Jest: <mode>[ + coverage][ (running|stopped)] | ✓ n ✗ n ? n`,
  for the active editor's workspace, counting its test files (suites) as
  vscode-jest's `Jest-WS` item does. A file's count follows its tests' latest
  states after any run, a one-test or describe run included: it is failed
  when a test's latest state is failed or Jest's latest result for the file
  itself is an error (it didn't run, or failed outside its tests), passed
  when it has run and no test failed (skipped tests don't count against it),
  and unknown before any run. A newer result replaces an older error, as in
  the Testing tree, and tests a partial run didn't run keep their states.
  vscode-jest shows two items with icons and a spinner; Wisp's status items
  are text. A click reveals the workspace's output.
- **Change RunMode** is one quick pick of five modes (watch, on-save, on-save
  for test files only, on-demand, deferred), keeping the mode's coverage and
  `runAllTestsOnStartup`. The current mode's item is picked, so the pick
  opens on it, and its description starts with "current:"; a deferred mode
  of another type, such as `on-save (deferred)`, is the deferred item. vscode-jest's chooser also toggles coverage and
  deferred and edits the mode as JSON; here Toggle Coverage does coverage.
  The session's run mode and coverage outlast the runner's restarts (Start
  Runner, Toggle Coverage, Use Jest 30 and other settings changes) and
  follow the saved `runMode` only when it changes; Wisp starting the plugin
  takes the saved one.
- **`runMode.showInlineError`** isn't read: a failure always has its location
  at the `expect`, and Wisp shows its first line there.
- **Tree updates** follow typing (`document_changed`, which Wisp sends
  300 ms after the last edit) and saves. Only test files Jest listed are
  reparsed: a new test file appears once saved, when Jest lists it.
- **Debug configuration:** besides `.vscode/launch.json`, Wisp's own
  `.wisp/launch.json` is read, first, as Wisp's debugger reads them; a
  `vscode-jest-tests.v2.<folder>` configuration in either wins over a plain
  `vscode-jest-tests.v2`. A launch file that isn't JSON is skipped with a
  warning.
- **Excluded items** in a run request (`exclude`) are run anyway: Jest takes
  no list of names to leave out.
- **Several items in one request** run one Jest after another in one run,
  rather than one Jest with combined patterns.
- **Folders** run with a path pattern of the folder; **debugging** a folder or
  the root runs all of its tests without a name pattern.
- **Jest 30:** `useJest30` defaults to off as in vscode-jest. When Jest refuses
  `--testPathPattern`, the plugin offers "Use Jest 30" in a notice, which sets
  it for the project.
- **Multi-root workspaces** aren't a Wisp concept: the `(Select Workspace)`
  and `Current Workspace` commands act on virtual folders, and `multi-root`
  holds when there is more than one. `disabledWorkspaceFolders` isn't there;
  `enable` (also per virtual folder) is.
- **Commands follow `enable`:** every Jest command needs `disabled` to be
  false, and the plugin sets it while no workspace has `enable` on. With it
  off everywhere, the palette shows them as not available and their keys run
  nothing. Before the plugin starts the value is unset, so the commands are
  offered and running one starts the plugin.
  vscode-jest's palette lists them whatever its folders' settings.
- **Test names**: dynamic names (`test.each`, `describe.each`, templates with
  `${}`, names from variables) show their source text and run through the
  nearest static `describe`, or the file; the rows a run reveals appear under
  them and run by their own names afterwards.
- **Watch mode** uses `--watch` in a project with `.git` at its root and
  `--watchAll` otherwise (Jest refuses `--watch` without git or hg), checked
  each time the runner starts. A git repository above the project folder
  isn't seen. As in vscode-jest, the watcher gets a reporter of the plugin's
  own besides `default` (so reporters in the Jest config don't run in watch
  mode), whose start line opens each cycle's run and the long-run timer. A
  cycle in which Jest finds no tests, as `--watch` does at start in a clean
  git tree, opens no run: Jest's "No tests found" line goes to the log.
- **Running marks:** a run of a file, a test, a folder or all queues its
  tests when it starts. Where Jest picks the files (a watch cycle, and a
  related-tests run: Run Related Tests, its key, on-save of a source file),
  the plugin's reporter names each test file as Jest starts it
  (`onTestFileStart`), and that file's known tests are running until its
  results. Related-tests runs get the reporter besides `default` too, so
  reporters in the Jest config don't run in them either; its lines stay out
  of the run's output.
- **The run's output** is Jest's own reporter output, uncolored (Jest sees a
  pipe). vscode-jest's terminal also shows its configuration notes.

## Package discovery in 0.2

When root_path, jest_command_line and virtual_folders are unset and the
root has no Jest config, nested configs next to a package.json act like
virtual folders named by path. A root Jest config, including the jest
object in package.json, keeps the previous root behavior. Set explicit
virtual folders for custom layouts. Restart after adding a new Jest
package. Debug Test uses the JavaScript entry when available so pnpm
shell wrappers work, and Testing Stop now owns the debug launch.
