#!/usr/bin/env node
import { basename, isAbsolute } from "node:path";
import { pathToFileURL } from "node:url";
import { connect, reader } from "../transport.mjs";
import { launch } from "../runtime.mjs";
import { script } from "../source.mjs";

let sequence = 0;
function send(message) {
  const data = JSON.stringify({ seq: ++sequence, ...message });
  process.stdout.write(
    "Content-Length: " + Buffer.byteLength(data) + "\r\n\r\n" + data,
  );
}
const event = (event, body = {}) => send({ type: "event", event, body });
const output = (category, output) => event("output", { category, output });

const requests = new Map();
let active;
let breakpointId = 0;
function supported(point) {
  return (
    point.condition == null &&
    point.logMessage == null &&
    point.hitCondition == null
  );
}
class Target {
  scripts = new Map();
  installed = new Map();
  bindings = new Map();
  frames = [];
  objects = new Map();
  nextId = 1;
  configured = false;
  closed = false;
  constructor(args, owns) {
    if (!["deno", "bun"].includes(args.runtime)) throw Error("Unknown runtime");
    if (args.noDebug && !owns) throw Error("Cannot attach without debugging");
    this.args = args;
    this.bun = args.runtime === "bun";
    this.owns = owns;
  }

  async start() {
    if (this.owns) this.child = launch(this.args, output);
    const url = this.child ? await this.child.address : this.args.inspectorUrl;
    if (this.child)
      event("process", {
        name: this.args.runtime,
        systemProcessId: this.child.pid,
        isLocalProcess: true,
        startMethod: "launch",
      });
    if (this.closed) throw Error("Launch cancelled");
    if (this.args.noDebug) return;
    this.peer = await connect(
      url,
      (method, params) => this.notify(method, params),
      () => {
        if (!this.closed) this.end().finally(() => event("terminated"));
      },
    );
    if (this.closed) {
      this.peer.close();
      throw Error("Launch cancelled");
    }
    if (this.bun) await this.peer.call("Inspector.enable");
    await this.peer.call("Runtime.enable");
    await this.peer.call("Debugger.enable");
    await this.peer.call("Debugger.setBreakpointsActive", { active: true });
    for (const [path, points] of requests)
      await this.breakpoints(path, points, true);
  }

  async run() {
    if (this.args.noDebug) {
      this.child.exited.then(async ([status]) => {
        if (this.closed) return;
        await this.end();
        event("exited", { exitCode: status ?? -1 });
        event("terminated");
      });
      return;
    }
    // WebKit first supplies its inline map after Inspector.initialized.
    // Pause before the entry statement until the mapped breakpoints bind.
    if (
      this.owns &&
      this.bun &&
      [...requests.values()].some((points) => points.some(supported))
    ) {
      this.entry = true;
      await this.peer.call("Debugger.pause");
    }
    this.configured = true;
    await this.peer.call(
      this.bun ? "Inspector.initialized" : "Runtime.runIfWaitingForDebugger",
    );
  }

  notify(method, params) {
    if (this.closed) return;
    if (method === "Debugger.scriptParsed" && params.url) {
      const source = script(params);
      if (!source) return;
      this.scripts.set(params.scriptId, source);
      // WebKit can first report a script after Inspector.initialized.
      const points = requests.get(source.path);
      if (
        this.configured &&
        points?.some(
          (p) => supported(p) && source.generated(p.line - 1) !== p.line - 1,
        )
      ) {
        enqueue(() =>
          this.breakpoints(source.path, requests.get(source.path) ?? [], true),
        );
      }
    } else if (method === "Debugger.breakpointResolved") {
      enqueue(() => {
        if (this.closed) return;
        const binding = this.bindings.get(params.breakpointId);
        if (
          binding &&
          !binding.verified &&
          this.matches(binding, params.location)
        ) {
          binding.verified = true;
          event("breakpoint", { reason: "changed", breakpoint: binding });
        }
      });
    } else if (method === "Debugger.paused") {
      if (this.entry) {
        this.entry = false;
        const { scriptId, lineNumber } = params.callFrames[0].location;
        const src = this.scripts.get(scriptId);
        if (
          !src ||
          !requests
            .get(src.path)
            ?.some(
              (p) => supported(p) && src.generated(p.line - 1) === lineNumber,
            )
        ) {
          enqueue(() => this.peer.call("Debugger.resume"));
          return;
        }
      }
      this.frames = params.callFrames;
      this.objects.clear();
      event("stopped", {
        threadId: 1,
        reason: this.step ? "step" : "breakpoint",
        allThreadsStopped: true,
      });
      this.step = false;
    } else if (method === "Debugger.resumed") {
      this.frames = [];
      this.objects.clear();
      event("continued", { threadId: 1, allThreadsContinued: true });
    }
  }

  matches(binding, location) {
    const source = this.scripts.get(location.scriptId);
    return (
      source?.path === binding.source.path &&
      source.generated(binding.line - 1) === location.lineNumber
    );
  }

  async breakpoints(path, points, update = false) {
    if (this.closed) return;
    if (!isAbsolute(path)) throw Error("Expected absolute source path");
    for (const breakpointId of this.installed.get(path) ?? []) {
      this.bindings.delete(breakpointId);
      await this.peer.call("Debugger.removeBreakpoint", { breakpointId });
    }
    const set = new Set();
    this.installed.set(path, set);
    const source = [...this.scripts.values()].find((s) => s.path === path);
    const url = source?.url ?? (this.bun ? path : pathToFileURL(path).href);
    const breakpoints = [];
    for (const point of points) {
      const binding = {
        id: point.id,
        verified: false,
        line: point.line,
        source: { path },
      };
      breakpoints.push(binding);
      if (this.args.noDebug || !supported(point)) {
        binding.message = this.args.noDebug
          ? "Debugging is disabled"
          : "Only ordinary line breakpoints are supported";
        continue;
      }
      const lineNumber = source?.generated(point.line - 1) ?? point.line - 1;
      try {
        const { breakpointId, locations = [] } = await this.peer.call(
          "Debugger.setBreakpointByUrl",
          { url, lineNumber, columnNumber: 0 },
        );
        set.add(breakpointId);
        this.bindings.set(breakpointId, binding);
        binding.verified = locations.some((location) =>
          this.matches(binding, location),
        );
      } catch (err) {
        binding.message = err.message;
      }
      if (update)
        event("breakpoint", { reason: "changed", breakpoint: binding });
    }
    return { breakpoints };
  }

  stack(args) {
    const frames = this.frames.map((f, index) => {
      const { scriptId, lineNumber, columnNumber } = f.location;
      const source = this.scripts.get(scriptId);
      return {
        id: index + 1,
        name: f.functionName || "(anonymous)",
        source: source && { name: basename(source.path), path: source.path },
        ...(source?.original(lineNumber, columnNumber) ?? {
          line: lineNumber + 1,
          column: columnNumber + 1,
        }),
      };
    });
    const start = args.startFrame ?? 0;
    return {
      totalFrames: frames.length,
      stackFrames: frames.slice(
        start,
        args.levels ? start + args.levels : undefined,
      ),
    };
  }

  reference(value) {
    if (!value?.objectId) return 0;
    const reference = this.nextId++;
    this.objects.set(reference, value.objectId);
    return reference;
  }

  scopes({ frameId }) {
    const f = this.frames[frameId - 1];
    if (!f) throw Error("Expired stack frame");
    return {
      scopes: f.scopeChain
        .filter((s) => !s.empty)
        .map((scope) => ({
          name: scope.type,
          variablesReference: this.reference(scope.object),
          expensive: scope.type === "global",
        })),
    };
  }

  async variables({ variablesReference }) {
    const objectId = this.objects.get(variablesReference);
    if (!objectId) throw Error("Expired variable reference");
    const properties = await this.peer.call("Runtime.getProperties", {
      objectId,
      ownProperties: true,
    });
    return {
      variables: (properties.properties ?? properties.result ?? [])
        .filter((p) => p.value)
        .map((p) => ({
          name: p.name,
          type: p.value.type,
          value: p.value.description ?? String(p.value.value ?? p.value.type),
          variablesReference: this.reference(p.value),
        })),
    };
  }

  end() {
    return (this.ending ??= this.cleanup());
  }

  async cleanup() {
    this.closed = true;
    if (this.peer) {
      // Leave an attached process running, with no breakpoints of ours.
      if (!this.owns) {
        if (this.frames.length)
          await this.peer.call("Debugger.resume").catch(() => {});
        await this.peer.call("Debugger.disable").catch(() => {});
      }
      this.peer.close();
    }
    await this.child?.stop();
  }
}

async function dispatch(command, args) {
  switch (command) {
    case "initialize":
      return {
        supportsConfigurationDoneRequest: true,
        supportsRestartRequest: true,
      };
    case "launch":
    case "attach":
      if (active) throw Error("A session is already active");
      active = new Target(args, command === "launch");
      await active.start();
      event("initialized");
      return;
    case "configurationDone":
      return active.run();
    case "threads":
      return { threads: [{ id: 1, name: active.args.runtime }] };
    case "setExceptionBreakpoints":
      return { breakpoints: [] };
    case "setBreakpoints": {
      const points = (args.breakpoints ?? []).map((point) => ({
        ...point,
        id: ++breakpointId,
      }));
      requests.set(args.source.path, points);
      return active.breakpoints(args.source.path, points);
    }
    case "stackTrace":
      return active.stack(args);
    case "scopes":
      return active.scopes(args);
    case "variables":
      return active.variables(args);
    case "pause":
      await active.peer.call("Debugger.pause");
      return;
    case "continue":
    case "next":
    case "stepIn":
    case "stepOut": {
      const method = {
        continue: "resume",
        next: "stepOver",
        stepIn: "stepInto",
        stepOut: "stepOut",
      }[command];
      active.step = command !== "continue";
      await active.peer.call("Debugger." + method);
      return command === "continue" ? { allThreadsContinued: true } : undefined;
    }
    case "restart": {
      const { args: config, owns } = active;
      await active.end();
      active = new Target(config, owns);
      await active.start();
      await active.run();
      return;
    }
    case "disconnect":
      await active?.end();
      return;
    default:
      throw Error("Unsupported request " + command);
  }
}

let queue = Promise.resolve();
function enqueue(job) {
  queue = queue.then(job).catch((err) => output("stderr", err.message + "\n"));
}
const read = reader((message) =>
  enqueue(async () => {
    const { command, seq: request_seq } = message;
    const header = { type: "response", request_seq, command };
    try {
      const body = await dispatch(command, message.arguments ?? {});
      send({ ...header, success: true, body });
      if (command === "disconnect") {
        event("terminated");
        process.stdin.destroy();
      }
    } catch (error) {
      if (
        ["launch", "attach", "restart", "configurationDone"].includes(command)
      )
        await active?.end();
      send({ ...header, success: false, message: error.message });
    }
  }),
);

async function stop() {
  await active?.end();
  process.exit();
}
process.stdin.on("data", (chunk) => {
  try {
    read(chunk);
  } catch {
    stop();
  }
});
process.stdin.on("end", stop);
process.stdout.on("error", stop);
process.on("SIGINT", stop);
process.on("SIGTERM", stop);
