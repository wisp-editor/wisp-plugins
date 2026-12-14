# JavaScript Browsers

Install this pack and review its `web-debug` adapter permission. The
adapter program runs trusted project code when you select a dev script.
It shares a [Node 24 installation](../js-runtime/adapter) with the runtime
adapter. You can use this pack without installing the runtime Wasm plugin.

~~~sh
npm install --global --ignore-scripts ./plugins/js-runtime/adapter
wisp-web-debug --discover
~~~

Make `wisp-web-debug` visible on Wisp's PATH. Set `WISP_JS_DEBUG` to
the absolute path to js-debug's `src/dapDebugServer.js`. Firefox needs
`WISP_FIREFOX_DEBUG` pointing to the [Firefox debug adapter](https://github.com/firefox-devtools/vscode-firefox-debug)
`dist/adapter.bundle.js` with its sibling files. See the
[verified downloads](../../fixtures/js-ts/README.md#coordinated-browser-debugging).
The adapter checks standard install paths and PATH. To select an executable
set `WISP_CHROME`, `WISP_EDGE` or `WISP_FIREFOX` in Wisp's environment.

Select a dev or attach configuration in Wisp. Edit a saved configuration
for nested packages, a different script or a specific tab. For example,

~~~json
{
  "name": "Debug orders",
  "type": "web-debug",
  "request": "launch",
  "browser": "chrome",
  "cwd": "${workspaceFolder}/apps/shop",
  "webRoot": "${workspaceFolder}/apps/shop",
  "server": { "manager": "pnpm", "script": "dev" },
  "route": "/orders"
}
~~~

For a client served below a prefix, set `webPrefix` to its URL path
(for example `/_nuxt`) and `webRoot` to the corresponding absolute source
directory. Adapter 0.1.1 reads server stdout and stderr directly so
tools can report their address without calling console APIs.

The built-in templates assume the workspace root owns the script. Set the
manager explicitly for a nested workspace. Without it the adapter checks
the package declaration and lockfiles in cwd, then defaults to npm.
Alternatively, set `server.program` to an absolute Node entry point
and `server.args` to its argument array. The first responsive local
HTTP endpoint reported on stdout or stderr wins. For quiet tools specify
`readyUrl`. The coordinator skips that address if it already has a
listener before launch. A response below 500, including a redirect, is considered
ready. Set `readyTimeout` in milliseconds to override 30 seconds.
The route stays on that origin. Select the browser or Node child session
to step and inspect. Stop the group to clean up both sides.

To debug an already running site, omit `server` and set `url` to a
loopback URL. To reuse an existing browser too, choose `request: "attach"`
and specify its local debugger `port`. Launch the browser separately
with remote debugging enabled and a dedicated temporary profile. Use
[Firefox's attach instructions](https://github.com/firefox-devtools/vscode-firefox-debug#attach)
for Firefox. Avoid enabling remote debugging on a personal profile.
Stop leaves externally supplied processes running. The templates use
the common defaults, so edit the URL and port to match your project.

For Qwik projects on macOS with an absolute source map root, adapter
0.1.2 accepts `"sourceMapDirectory": "src"` with `webRoot` pointing at
the package. Use a single directory name and omit `webPrefix`. The
additional mappings apply to Chromium on POSIX paths. An initial stop
in a tiny generated module can still show a virtual source, especially
when the requested line falls past the generated function body.
