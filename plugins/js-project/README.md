# JavaScript Projects

Install the pack and approve project read access and the project service.
Run **Show JavaScript Project for Current File** to inspect ownership.
The component never spawns a tool, evaluates a configuration or installs
dependencies.

## Query from another plugin

Request only the metadata you use. Both plugins need their own project
read grants. The provider accepts any caller that Wisp approves for this
service in the same trusted window.

~~~toml
[capabilities]
workspace = ["read"]
services = ["require js-project/project@1.0"]
~~~

~~~rust
let data = wisp_sdk::interop::request("project",
    r#"{"file":"apps/api/server.ts","tool":"prettier"}"#).await?;
~~~

The request requires a file path relative to the open folder or an
absolute path inside it. Optional fields are a bare tool name, an
`executable` path with that basename inside the selected workspace,
`manager` (npm, pnpm, yarn, bun or deno) and `runtime` (node, bun or deno).
The provider returns a JSON object with project-relative paths.

~~~json
{
  "package": "apps/api",
  "workspace": ".",
  "manager": "pnpm",
  "runtime": "node",
  "lockfile": "pnpm-lock.yaml",
  "configs": ["apps/api/tsconfig.json", "apps/api/jest.config.cjs", "apps/api/.prettierrc", "pnpm-workspace.yaml"],
  "executable": "apps/api/node_modules/.bin/prettier"
}
~~~

The nearest package.json or Deno config owns the file. A workspace
declaration can include the package via npm, Yarn or Bun workspaces or
pnpm-workspace.yaml patterns. A nearer independent project takes priority.
A lock or Deno marker at the package establishes a boundary. A manager
pin is checked against the enclosing workspace.
The runtime defaults to Node except for Bun and Deno. A manager override
settles conflicting markers. With no manager evidence, manager is null.
A missing lockfile or omitted tool also gives null. Missing requested
tools and ambiguous markers are errors.

Configs list known candidate files from the file up to the workspace,
nearest first. Tools interpret them. Paths are discovered anew on every
request. A tool lookup checks node_modules/.bin from the package up to
the workspace, including bounded in-workspace links. Symlinked source
paths and configuration files are rejected. A path identifies a candidate
only. Check the reply against your requested program and workspace, recheck
trust, and use your own process permission to launch with the selected
package as cwd. Never execute response text as a command. No PATH
fallback, Yarn PnP loader, Windows shim expansion or registry lookup is
performed. Manifest and workspace YAML reads are limited to 1 MiB each.

Run the [fixture checks](../../fixtures/js-ts/README.md) to exercise
real package binaries, packaging, approval, two-plugin routing and trust.
