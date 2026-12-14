# Plugin settings

### Format on Save

Under **Settings → Languages**, turn on **Format on Save** to apply
formatting when saving local files. Manual **Format File** keeps its
picker. Automatic formatting, source actions and autosave all default
to off. Use the user settings file for finer control, then restart Wisp.

~~~json
{
  "format_on_save": true,
  "autosave": false,
  "code_actions_on_save": {
    "source.fixAll.eslint": true,
    "source.organizeImports": true
  },
  "languages": {
    "typescript": { "formatter": "example:pretty" },
    "vue": { "formatter": "language-server" }
  },
  "projects": {
    "/work/site/packages/client": {
      "languages": {
        "typescript": {
          "formatter": "another:pretty",
          "code_actions_on_save": { "source.organizeImports": false }
        }
      }
    }
  }
}
~~~

Replace the example folders and formatter ids with your own. Wisp
applies global settings, then language overrides, then matching absolute
folders from the open root down to the file's directory. Within each
folder its language overrides win. The keys in `code_actions_on_save`
merge individually. A more specific action can opt out of a family.
These settings live in the user's configuration. A repository cannot
turn on automatic tools for its visitors.

A formatter is `pack:contribution`, a unique contribution id, or
`language-server`. Use `language-server/oxfmt` to select a particular
server by its registered id. With no selection Wisp uses a capable language
server first, then a single approved formatter if available. There is
no automatic choice among multiple plugins. Missing or ambiguous explicit
choices cause a notice. Folder trust, per-file trust and all existing
plugin permissions still apply. Restricted Mode saves plain user text.

Save, Save All, Save on close and one-second idle autosave use one
operation per local file. A second save waits for the first. Save As
copies the buffer to a new destination without invoking the original
file's providers. Remote files keep their existing save protocol.

1. Request enabled `source.fixAll` and `source.organizeImports` kinds
   from the active servers. Only same-document text edits are eligible.
   Wisp never runs a command returned by an automatic action. Server
   formatting and source edits refer to a single snapshot. Reject the
   whole batch on overlap, confirmation requirements or a stale version.
2. If a plugin formatter was selected, pass it the result of that batch.
   Make one undoable replacement and write once after checking the editor,
   servers and permissions again. A write failure leaves the edits in
   the editor. A conflicting disk change keeps the existing warning.
3. Run post-save checks only for the just-written text while still current.
   Typing during disk I/O keeps the newer edits dirty and the tab open.

The preparation budget is five seconds. Tool failures, invalid replies
and timeouts discard all automatic edits and save the original snapshot
with a notice. Typing, closing the file, a provider restart or losing
permission during preparation cancels that save. Autosave waits for
another edit after a failure. No automatic operation prompts for access.

## Execution targets

An approved pack can run an existing application configuration through
a debug adapter inside a target. Set `target_for` on a stdio adapter
to the exact launch `type` it understands. For example, the
[Python in Docker pack](../plugins/docker-python/wisp-plugin.toml) uses
`target_for = "debugpy"`. The approval includes the type, arguments
and environment. A changed declaration requires renewed approval.

In `.wisp/launch.json` set `wispTarget` to `"local"` or to the
`plugin-id/adapter-id` of the provider. Omitting it selects local
execution. A pick input can offer both choices for the same application.

```json
{
  "configurations": [{
    "type": "debugpy",
    "name": "Sample",
    "request": "launch",
    "program": "${workspaceFolder}/main.py",
    "env": { "SAMPLE": "41" },
    "wispTarget": "${input:where}"
  }],
  "inputs": [{
    "id": "where",
    "type": "pickString",
    "description": "Run on",
    "options": ["local", "docker-python/container-python"]
  }]
}
```

Wisp verifies the declared type and owner, project trust, approval and
current adapter identity. A missing provider, an incompatible type or
a conflicting user adapter setting blocks the launch. No local fallback
occurs. Both Run Without Debugging and Start Debugging use this choice.
Wisp passes `noDebug` for the former. An adapter must honor it.

This first contract uses a single attached stdio adapter and an identical
absolute project path on both sides. Only a target's command arguments
expand `{workspace}`. The provider mounts or prepares the project there.
Use a UTF-8 absolute POSIX project path below the filesystem root without
control characters, commas, double quotes, colons or backslashes. Wisp
normalizes `program` and `cwd` inside the project and uses the same
paths for breakpoint and stack navigation. Use an explicit program,
an optional string list of arguments, and a string map for `env`. The
target receives this data. Keep sensitive values out of launch files.
The application runs in the target's environment with those overrides.
Only `internalConsole` is supported. The session uses no forwarded
ports or local terminal. Attach, child adapters, arbitrary adapter
options and local build tasks are unsupported. Compound launches require
local members. Run configurations with a target selector input separately.

Preparation resolves the approved program off the UI thread. Stop
cancels a pending launch or disconnects the session and closes its
transport. A provider must release everything it creates when the
adapter exits or loses standard input. Wisp owns the client process
group. Target PIDs are never signalled on the host. Keep daemon
resources scoped to a single run.
