# Python in Docker

Use a trusted project with a `debugpy` launch configuration. This pack
requires a local Docker daemon at `unix:///var/run/docker.sock`, a POSIX
project path Docker can mount at the same absolute location and a
locally built image. The Wisp plugin package contains the manifest.
Install the supplied executable `wisp-docker-python` in a trusted
directory on Wisp's login PATH. It needs Python 3.9+ and Docker CLI on
that PATH. Use a system with `env -S` and POSIX pipes. Inspect the
helper before installation. It runs with your local Docker access.

Build the image separately from this directory. Check that the tag is
free or already belongs to this example before building.

```sh
docker --host unix:///var/run/docker.sock build -t wisp-debugpy:1.8.22 - < Dockerfile
wisp-plugin check
wisp-plugin pack
```

Install and approve the pack. Use the [sample launch configuration](../../docs/plugins.md#execution-targets)
with this `main.py`.

```python
import os
answer = int(os.environ["SAMPLE"]) + 1
print(answer)
```

Set a breakpoint on line 3 and choose Start Debugging. Select local
with a local debugpy install, then repeat with
`docker-python/container-python`. Inspect `answer` and open the top
stack frame. Both should show the same source file and the value 42.

Each run attaches one disposable container over standard input and
output. The project mount is read-only. The container uses a temporary
`/tmp`, no published ports and no external network. The image supplies
Python and debugpy. Install other dependencies in the image before use.
The target does not run a local pre-launch task or a local terminal.
Stop disconnects the adapter. A separate Python process owns creation
and waits on a pipe held by the adapter. Even if the client group is
killed during preparation or debugging, the owner checks both
`wisp.target=docker-python` and a random `wisp.run` label and removes
the container by full ID. Docker also removes exited containers.
Cleanup can take several seconds. A machine crash, daemon failure or
termination of the owner itself may require manual recovery. Check
the labels, full ID and image in Docker before removing anything.
Never remove resources based only on a shared label.

The ignored `python_execution_target` test in `wisp_dap` uses this
checkout's helper directly. Set `WISP_DEBUGPY_PYTHON` to a local Python
with debugpy and `WISP_DOCKER_PYTHON_IMAGE` to the full immutable image
ID of a dedicated build. Use a Docker-accessible temporary directory.
The test compares container inventories after stopping normally,
killing the client during preparation and forcing quit at a breakpoint.
