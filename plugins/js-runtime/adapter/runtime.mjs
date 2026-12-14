import { spawn } from "node:child_process";
import { once } from "node:events";
import { setTimeout as delay } from "node:timers/promises";
import { isAbsolute } from "node:path";

// Only the launch path owns a child. Attach never accepts a process id.
export function launch(args, output) {
  const { runtime, cwd, program, args: argv = [], runtimeArgs = [] } = args;
  if (
    !["bun", "deno"].includes(runtime) ||
    !isAbsolute(program) ||
    (args.testMode !== undefined && typeof args.testMode !== "boolean") ||
    ![argv, runtimeArgs].every(
      (list) => Array.isArray(list) && list.every((s) => typeof s === "string"),
    )
  )
    throw Error("Expected a runtime, absolute program and argument arrays");
  const flags = args.testMode ? ["test"] : runtime === "deno" ? ["run"] : [];
  if (!args.noDebug) flags.push("--inspect-wait=127.0.0.1:0");
  const group = process.platform !== "win32";
  const child = spawn(runtime, [...flags, ...runtimeArgs, program, ...argv], {
    cwd,
    detached: group,
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, NO_COLOR: "1" },
  });
  const exited = once(child, "exit").catch(() => [-1]);
  child.stdout.on("data", (data) => output("stdout", data.toString()));
  const address = new Promise((resolve, reject) => {
    if (args.noDebug) {
      child.stderr.on("data", (data) => output("stderr", data.toString()));
      child.once("error", reject);
      child.once("spawn", resolve);
      return;
    }
    let log = "";
    const timer = setTimeout(
      () => reject(Error("No inspector URL from " + runtime)),
      6000,
    );
    child.once("error", (err) => {
      clearTimeout(timer);
      reject(err);
    });
    exited.then(() => {
      clearTimeout(timer);
      reject(Error(runtime + " exited before connecting"));
    });
    child.stderr.on("data", (data) => {
      if (log === null) return output("stderr", data.toString());
      log += data.toString();
      const url =
        /(?:^|\n)(?:Debugger listening on |\s*)(ws:\/\/127\.0\.0\.1:\d+\/[\w-]+)\r?\n/.exec(
          log,
        );
      if (url) {
        clearTimeout(timer);
        log = null;
        resolve(url[1]);
      } else if (log.length > 65536) {
        clearTimeout(timer);
        reject(Error("Missing inspector banner"));
      }
    });
  });
  function signal(value) {
    if (!child.pid) return false;
    if (!group)
      return (
        child.exitCode === null &&
        child.signalCode === null &&
        child.kill(value)
      );
    try {
      // The child leads a fresh process group. Never signal Wisp's group.
      process.kill(-child.pid, value);
      return true;
    } catch (err) {
      if (err.code !== "ESRCH") throw err;
      return false;
    }
  }
  return {
    address,
    exited,
    pid: child.pid,
    async stop() {
      if (signal("SIGTERM")) {
        for (let i = 0; i < 20 && signal(0); i++) await delay(20);
        if (signal(0)) signal("SIGKILL");
      }
      await exited;
      child.stdout.destroy();
      child.stderr.destroy();
    },
  };
}
