# JavaScript test providers

Install each provider separately. The shared Rust library builds into each
Wasm component. Wisp owns the Testing tree, rerun requests, Stop, failures
and coverage rendering. The plugins choose package directories and translate
a selection to runner flags. Tests run serially with one invocation per
selected test. Selecting both a file and one of its children runs that
child once. Exclusions win. An edit on disk refreshes inventory after
250 ms and cancels obsolete work. Discovery is bounded to 1,024 manifest
matches and runner output to 16 MiB per invocation.

## Vitest

Install Vitest in the package declaring it and put vitest.config.ts or
another supported Vitest config there. Opening the workspace activates
the plugin when a config or root node_modules/.bin/vitest is present.
**Refresh Vitest Tests** also activates it. It calls the local JavaScript
entry with Node. No global install is required. Install the matching
@vitest/coverage-v8 for line coverage. The Testing menu on one test
offers **Update Vitest Snapshot**. This runs Vitest with --update and
can write snapshot files. **Toggle Vitest Watch** reruns the discovered
tests after changes on disk. Debug one test with js-debug.

The supported layout has one Vitest project per package, with a local
node_modules/vitest. Keep names unique within a file. CLI filters cannot
distinguish identical full names. Distinct providers rely on the configured
runner include/exclude rules for files in the same package. See the
[mixed fixture](../../fixtures/js-ts/README.md) for live checks.

## Mocha, Node Test Runner, Bun Test and Deno Test

These four packages discover quoted test names with the editor's syntax
tree. They search for test and spec suffixes, common files under test/
and _test.js or _test.ts. Collection uses the nearest package or Deno
marker. Test files use literal it or test calls and describe or suite
groups, or Deno.test for Deno. Names must be unique within their suite.
Generated cases, aliases, custom loaders, skipped modifiers and computed
names are outside this discovery model. Refresh after changing runners.

| Pack | Package identification | Coverage | Debug and limitations |
| --- | --- | --- | --- |
| mocha | Direct mocha dependency | Local c8, LCOV | js-debug with local mocha/bin/mocha.js, BDD names and JSON reporter |
| node-test | test script starting with node and including --test | Experimental Node coverage, LCOV | js-debug, single process with test isolation disabled |
| bun-test | test script starting with bun test | Built-in LCOV | JavaScript Runtimes inspector 0.1.3, plain Bun console reporter |
| deno-test | deno.json, deno.jsonc or a test script starting with deno test | deno coverage --lcov | JavaScript Runtimes inspector 0.1.3, named Deno.test calls without additional permissions |

The providers launch a filtered file directly, without shell expansion
or copying arguments from the package script. Coverage shows executable
line hits within the package. Diagnostic navigation uses a stack location
in the selected file when available, otherwise the declaration. A zero
exit without a matching result is reported as an error.

## Playwright and Cypress

Install each runner locally in its declaring package. Add a config there
to activate it on opening the workspace. Pick the spec in Testing and
run a single child for the target browser. Each result covers the whole
spec. Use **Open Playwright Result Artifact** or **Open Cypress Result
Artifact** on that child to see what the runner recorded. Wisp opens
images, Playwright opens traces with its own installed Chromium, and
macOS or Linux opens videos in the default player. This requires process
grants for Node, open and xdg-open. Files stay in private scratch storage
until another run of the item, removal from inventory or plugin teardown.

Playwright uses its list reporter and shows the config's project name
and channel or browser. Use names distinct ignoring case, without wildcards
for multiple projects. The single-spec run skips dependency projects.
Enable screenshots or tracing in the Playwright config to retain them.
Cypress scans the conventional cypress/e2e/**/*.cy.{js,jsx,ts,tsx}
layout. Set the plugin's **Cypress browser** to Electron, Chrome, Edge
or Firefox. Use a browser installed and supported by your Cypress
version. Custom spec patterns and component testing are outside this
provider. Enable video in the project if desired. Each provider uses
a single Run profile and leaves browser installation to the user.
