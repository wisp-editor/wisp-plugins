# Known differences from VS Code Container Tools and lazydocker

Compared with VS Code Container Tools' Containers view and lazydocker's
Containers and Services panels.

## Compose status in Wisp

With approval, trusted Compose editors share the list and event stream
even when Docker's tool is closed. Stats still require a visible tool.
Hints cover direct service entries in a block-style `services:` mapping
in `compose.yaml`, `compose.yml` and their `docker-` variants. They use
the exact file path from the container's Compose configuration labels.
Missing labels, ambiguous project names for one file, paths containing
commas, alternate path spellings and
inline YAML mappings can leave services without hints. Replicas show a
running count. Status follows the selected Docker context.

For services with full container IDs, click the Logs lens below the
service or use the gutter menu to stop it. Shift+F10 on the service
line offers both actions when applicable. The frame uses the theme's
success or warning color. Actions cover the current replicas of one
service, up to 64, and disappear on edits or context changes.

## The same

- **Compose projects as groups.** Containers carrying a Compose project
  label sit under one row per project, as VS Code groups by default and
  lazydocker lists services; the group row reads "N of M running", and
  containers without the label follow the groups.
- **The actions:** Start, Stop, Restart, Remove…, Show Logs, Open Shell and
  Inspect on a container; Start, Stop, Restart and Down… on a Compose group.
- **Stopped containers show by default,** as in both, and Show Stopped hides
  them (lazydocker's `e`). The toolbar's filter narrows by name, service,
  image or project (lazydocker's `/`).
- **The `docker` CLI and its contexts,** as VS Code uses them: the plugin
  runs `docker` from the login shell's `PATH`, so contexts, TLS and SSH hosts
  work as they do in a terminal. Switch Context… picks from `docker context
  ls`, as VS Code's Contexts view does.
- **Nothing runs until the tool is in sight,** as in VS Code. Then a
  `docker events` stream re-lists after each container event.
- **Open Shell** opens a new terminal titled "Shell: <name>" each time
  ("Shell: <name> (2)" for the second in one container), runs `bash` when
  the image has it and `sh` otherwise, and `cmd` on a Windows daemon, as VS
  Code's Attach Shell does. The CLI's "What's next" hints are off
  (`DOCKER_CLI_HINTS=false`), so none prints into a shell as it ends.
- **A shell outlives its terminal inside the container.** Closing the
  terminal or quitting Wisp ends the `docker exec` client, but the daemon
  keeps the process it started until it exits or the container stops
  (moby's long-standing behavior for an exec whose client goes). VS Code's
  Attach Shell and lazydocker's shell run the same `docker exec -it`, so
  theirs stay too.
- **Remove keeps anonymous volumes** (`docker rm` without `-v`), as VS
  Code's does. **Down…** keeps volumes too, as lazydocker's `D` does.
- **The palette:** run with no row, an action asks which container (or
  project) in a quick pick of those it applies to (Stop lists running
  ones), as VS Code's tree item picker does.

## Docker Images and Create Container

Open **Docker Images** or run **Images and Create Container**. The header
shows the resolved Docker context and endpoint. Pull an image by reference,
sort or filter the list, and mark rows with a click or Space. Each row
groups tags by full image ID. Removal asks about every marked ID, including
hidden ones, runs without force and reports each result separately.

**Create Container** runs a local image in detached mode on the displayed
daemon. Select a subset first when more than 256 images are available.
The draft supports up to 32 pairs per section. Clear both fields to
remove a pair. Published TCP ports bind to the daemon's loopback address.
Bind mounts are read-only with absolute Unix paths on the daemon. Only
enter non-secret environment values. Docker inspect, process arguments
and scenario recordings can show them. Switching context in Wisp discards the
draft. The plugin compares the context endpoint again before each launch.
The CLI resolves the context separately, so an external edit between the
check and launch can still redirect it. Avoid editing a context in use. Closing the view stops further launches in a bulk operation.
A command already sent to Docker may finish. Click the pull status item
or run **Cancel Image Pull** to stop the CLI process. Closing Docker Images
also stops an active pull. Refresh to check what the daemon retained.

**Copy ID** copies the full container ID. With a Unix socket endpoint, the
Mounts tab also offers a local folder picker and container details offer
HTTP links for published IPv4 TCP ports on loopback or all interfaces.
Wisp asks before opening a loopback URL. Check the destination if the socket
forwards to another machine. SSH and TCP endpoints have no local shortcuts.

## Trusted project commands

After trusting the folder, open Docker Images to **Build Dockerfile** at
the project root or run **Compose Up** on `./compose.yaml` in detached
mode. Both ask before launching and name the project and daemon.
Compose can create mounts and recreate existing services. The context
setting is now user-only, so a project cannot choose the destination.
Recheck this setting if you previously selected a context per project.

Changing trust invalidates a pending confirmation and stops an active
project client. The daemon can retain work already submitted, including
running services. Check the resource list before retrying. Existing
container management and logs stay available in Restricted Mode.
This mode needs a fresh approval when upgrading from the earlier plugin.

## Saved runs

In a trusted project choose **Run Docker Configuration…** in the run
picker or palette. Save a Dockerfile build tag, a local image name or
a Compose service with 1–32 replicas. Saving replaces an entry with
the same name in local project storage. The image recipe starts a new
detached container using the local image. The full ports, mounts and
environment form in Docker Images is still a separate one-time action.

The gutter menu on `services:` in the root `compose.yaml` offers
**Run Compose configuration…**. This uses the file on disk. It
operates on one service with `--no-deps` and may replace containers.
Review the context, endpoint, project and arguments each time. Stop,
tab close, context change and trust loss cancel the attached client.
Build artifacts and detached containers can remain. Check Docker before
retrying. Run configurations never issue a project-wide cleanup.

## Container files

In a trusted project run **Browse Container Files…**. Select a full ID
and approve use of Python inside a trusted running Linux container.
The provider requires a local Unix Docker endpoint and Python 3. It
binds operations to the context, endpoint and full ID. A replacement
container with the same name cannot receive a pending Save. Writes to
mounted paths may affect files outside the container.

Browse directories with at most 512 entries. Open regular UTF-8 files
up to 64 KiB. Use Save to update the remote file or Save As for a new
local recovery copy. Rename and Delete require confirmation in the
browser. Symlinks and special files are skipped. Saves refuse hard links,
special permission bits and extended attributes. The provider checks
identity and content revisions, locks the directory for cooperating
writers and stages a replacement beside the destination. External
programs that ignore the lock can still race the final filesystem call.
Rename uses link then unlink. Interruption can leave both names.
A timeout can leave the outcome unknown. Inspect the file before retrying.

The browser reports its own rename and delete actions. External changes
are checked on reopen and mutation. There is no background watcher or
binary editing. Reconciliation after a conflict is manual. Use Save As
before discarding the remote tab and reopening the current file.

## Python execution target

The separate [Python in Docker pack](../docker-python/README.md) runs
debugpy over stdio in a disposable container. Its approval is independent
of this plugin. It uses the local Unix socket, an existing local image
and an identical read-only project path. It does not follow this
plugin's context setting.

## Out of scope, by design

- **Other resources.** Registry, network and volume management, pruning
  and a dedicated context manager remain open.
- **Editing and building:** VS Code's Dockerfile and Compose language
  support, debugging, tasks and scaffolding.
- **Pause, unpause and kill.** lazydocker's `p` isn't offered; Stop kills a
  container that outlasts its stop timeout.
- **Files, processes and attach** include VS Code's
  Download and Open Files, and lazydocker's `w`, `a` and Top tab. Open Shell
  stands in for attach.
- **Other runtimes.** VS Code's `containers.containerClient` (Podman,
  nerdctl, Finch), `containerCommand` and `environment` settings: the plugin
  runs `docker` only, and a Podman or remote daemon is reached through a
  Docker context.
- **No permanent context status item.** VS Code's `containers.contexts.showInStatusBar` (off by
  default) has no counterpart; the tool's header names the context and its
  endpoint.
- **Network and block I/O and PIDs,** which `docker stats` prints, aren't
  shown, nor VS Code's Stats command in a terminal.
- **A custom shell or user** for Open Shell (lazydocker's custom commands),
  and a shell for a whole group.

## Other differences

- **Columns instead of a label and a description.** VS Code labels a row
  with the image and puts the name and status beside it; the tool shows
  Name, State, Image, Ports, Status, CPU and Memory columns. A Compose
  container's Name is its service, with the full container name as the
  cell's tooltip. Each state is a badge with its own color.
- **Order by name, not by creation.** VS Code sorts newest first; the tool
  sorts groups and containers by name (a Compose container by service and
  number), so rows don't jump under the pointer when a container restarts.
- **Refresh.** VS Code reopens `docker events` in 5-minute windows, gives up
  after 3 failed tries and polls every 60 s beside it. The tool keeps one
  stream open while it is in sight, re-lists 250 ms after an event (one
  re-list for a burst) and every 30 s, and when the stream ends checks the
  daemon and reopens it at most once per 5 s, with no limit on tries. While
  the daemon is down it tries again after 2, 5, 10 and then every 30 s.
- **CPU and memory in the rows.** lazydocker draws CPU % and Memory % graphs
  with axes; the tool shows a sparkline of the last 60 s with the CLI's CPU
  percentage, and the memory in use with its limit as the cell's tooltip.
  The history starts when the tool comes into sight: hiding it ends
  `docker stats` and drops the samples, where lazydocker keeps sampling.
  The `stats` setting turns them off.
- **Group actions by ids.** Start, Stop and Restart on a Compose group run
  `docker start|stop|restart <ids…>`, not `docker compose`, so they work
  without the project's files. A group action that partly fails names only
  the containers that failed. Down… is `docker compose -p <project> down`,
  with an empty folder of the plugin's own as `--project-directory` so
  Compose reads no `.env` from the open project; there is no "also remove
  volumes" choice.
- **Restricted Mode** uses `untrusted = "limited"`. The plugin reserves
  workspace builds and Compose Up for trusted projects.
- **Remove… and Down… ask first** in a dialog whose Cancel has the keyboard;
  Remove… on a running container says it will be stopped first and runs
  `docker rm -f`. lazydocker's `d` asks too.
- **Details beside the list.** Selecting a container shows read-only
  Markdown sections (Overview, Ports, Networks, Compose, Labels,
  Environment) with CPU and Memory line charts, labelled axes and current values, and a project shows its
  Compose fields and containers. lazydocker's Env and Config tabs map to the
  Environment and Overview sections. Inspect as JSON writes `docker
  inspect`'s output to a file and opens it in an editor.
- **Logs in an editor-area tab.** VS Code runs `docker logs -f` in a
  terminal; lazydocker shows one container's log in a pane. Show Logs opens
  one tab per container, so several logs sit side by side and outlive the
  tool being hidden, and Show Logs again brings the tab forward. Enter on a
  group row opens a tab for each of its containers; there is no merged
  `docker compose logs` stream with service prefixes.
- **The last 1000 lines.** The `log_tail` setting (1000) bounds the history a
  tab starts with; VS Code reads the whole log and lazydocker the last 60
  minutes. There is no "since" picker and no way to load earlier lines.
- **Timestamps are the CLI's.** The Timestamps toggle (`log_timestamps`)
  follows again with `--timestamps` in a new stream, so the tab starts over
  from the tail; lazydocker toggles them in place.
- **stdout and stderr aren't told apart.** Lines reach the tab as they come
  and never pass through the plugin, so there are no per-line stream tags;
  the container's ANSI colors come through.
- **Stops, starts and removal are marked in the tab:** "Container stopped
  at", "Container started at" and "Container removed". After a restart the
  tab follows the new run from the stop's time with no repeated line, where
  VS Code's terminal just ends.
- **Find, Follow, Clear and Copy** are the log view's own. There is no level
  filter or Save Log, and log tabs aren't restored with the layout.
- **Open Shell in one step:** `sh -c 'command -v bash ... || exec sh'`
  where VS Code first runs `which bash`.
- **Keys.** Remove… has the project tree's Move to Trash keys in the tool
  (Cmd+Backspace on macOS, Delete elsewhere). lazydocker's one-letter keys
  aren't there: the row's buttons and menu, and the palette, run the
  actions.
