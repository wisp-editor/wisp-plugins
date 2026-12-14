# JavaScript Runtimes

Install **JavaScript Projects** and **JavaScript Runtimes**, trust the
project and review the workspace read, project service, debug and adapter
permissions. Install Wisp's js-debug for Node. For Bun and Deno, install
the separate stdio adapter with Node 24 or newer from this checkout.

~~~sh
npm install --global --ignore-scripts ./plugins/js-runtime/adapter
~~~

Ensure Wisp can find `wisp-js-inspector` and the runtime on PATH. For a
local-only installation see the [fixture](../../fixtures/js-ts/README.md#runtime-debugging).
The Wasm package never runs an installer.

Open a script under a package.json or a Deno project. Run **Debug
JavaScript or TypeScript in This Package**. The detected runtime comes
first. Launch uses the saved file. Package scripts use the detected
manager (npm if unspecified) and the owning directory. Only run scripts
you trust. They can execute arbitrary project code. Script debugging uses
js-debug for Node subprocesses. For native Bun and Deno use the file
choices or attach. For a Deno application that needs permissions,
supply explicit `runtimeArgs` in a launch configuration. For example,

~~~json
{
  "name": "Debug server",
  "type": "js-inspector",
  "request": "launch",
  "runtime": "deno",
  "program": "${file}",
  "cwd": "${fileDirname}",
  "runtimeArgs": ["--allow-net=127.0.0.1:8080"]
}
~~~

For attach, start your own process with `node --inspect`,
`bun --inspect=127.0.0.1:0` or `deno run --inspect=127.0.0.1:0` and a
script. Enter the port for Node or the local ws URL printed by Bun or
Deno. Restart relaunches owned targets and reconnects to attached ones.
Stop disconnects from externally started processes.

The [Bun WebKit inspector](https://bun.com/docs/runtime/debugger) and
[Deno V8 inspector](https://docs.deno.com/runtime/fundamentals/debugging/)
have different startup, script and variable protocols. This adapter
supports one local target, ordinary line breakpoints, stack frames,
locals, pause, resume and stepping. It uses single-source inline maps
from the runtime for TypeScript. No external bundles, conditional or
log breakpoints, evaluation, workers or subprocess auto-attach in this
adapter. Binding during a module's first synchronous execution depends on
when its runtime publishes the map. Native file launches require syntax
supported directly by that runtime.

On Unix the adapter gives each launch its own process group and stops
that group on disconnect or restart. Independently detached descendants
are outside the group. On Windows only the direct child is supervised.
Attach never sends process signals. Run Without Debugging skips inspector
startup. Unsupported breakpoint types remain unverified.

The Bun Test and Deno Test providers need adapter 0.1.3 or newer. Their
launches set `testMode: true` to start the runtime's test subcommand
and pass the test filter as an argument. Deno debug launches keep its
ordinary reporter so the adapter can see the inspector address.
