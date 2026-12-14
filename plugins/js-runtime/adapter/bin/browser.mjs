#!/usr/bin/env node
// One Wisp DAP tree. Wisp reconnects to the same adapter for every
// startDebugging request, including js-debug's processes and tabs.
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { isAbsolute } from "node:path";
import { createServer, createConnection } from "node:net";
import { setTimeout as delay } from "node:timers/promises";
import {
  browserConfig,
  nodeConfig,
  discover,
  freePort,
  announcements,
  localURL,
  host,
} from "../browser.mjs";
import { reader } from "../transport.mjs";

if (process.argv[2] === "--discover") {
  for (const name of ["chrome", "edge", "firefox"])
    console.log(name, discover(name) ?? "missing");
  process.exit();
}

function write(socket, message) {
  if (!socket?.writable) return;
  const body = JSON.stringify(message);
  socket.write(
    "Content-Length: " + Buffer.byteLength(body) + "\r\n\r\n" + body,
  );
}
function read(stream, handle) {
  const consume = reader(handle, false);
  stream.on("data", (chunk) => {
    try {
      consume(chunk);
    } catch (err) {
      fail(err);
    }
  });
  stream.on("error", (err) => {
    if (!closing && err.code !== "ECONNRESET") fail(err);
  });
}

let seq = 0,
  root,
  closing = false,
  settings,
  backend,
  browserStarted = false,
  readyTimer;
const children = new Set();
const processes = new Set();
const pending = new Map();
const controller = new AbortController();
const event = (event, body = {}) =>
  write(root, { seq: ++seq, type: "event", event, body });
function answer(socket, request, body, message) {
  write(socket, {
    seq: ++seq,
    type: "response",
    command: request.command,
    request_seq: request.seq,
    success: !message,
    body,
    message,
  });
}
// Wisp opens a fresh connection per reverse request. Bind it to the
// exact configuration we issued, including js-debug's pending target.
function childTicket(configuration, primary = false) {
  const ticket = randomUUID();
  pending.set(ticket, { configuration, primary });
  return { name: configuration.name, type: configuration.type, ticket };
}
function start(configuration) {
  if (closing) return;
  write(root, {
    type: "request",
    seq: ++seq,
    command: "startDebugging",
    arguments: {
      request: configuration.request,
      configuration: childTicket(configuration, true),
    },
  });
}
function fail(err) {
  if (closing) return;
  event("output", {
    category: "stderr",
    output: String(err.message || err) + "\n",
  });
  stop();
}
async function stop(request) {
  if (closing) return;
  closing = true;
  clearTimeout(readyTimer);
  controller.abort();
  listener.close();
  for (const child of children) {
    if (!child.stopping && child.input)
      write(child.input, {
        seq: ++seq,
        type: "request",
        command: "disconnect",
        arguments: { terminateDebuggee: child.owns },
      });
  }
  // Wisp normally stops children first. On startup failure give their
  // adapters a chance to release launched processes before closing the tree.
  if (children.size) await delay(750);
  for (const child of children) child.client.destroy();
  for (const proc of processes) proc.kill();
  if (request) answer(root, request);
  event("terminated");
  root?.end();
}

function adapter(key, args = []) {
  const path = process.env[key];
  if (!path || !isAbsolute(path))
    throw Error("Set " + key + " to the absolute path of the adapter script");
  const proc = spawn(process.execPath, [path, ...args], {
    stdio: ["pipe", "pipe", "pipe"],
  });
  processes.add(proc);
  proc.stderr.on("data", (chunk) =>
    event("output", { category: "stderr", output: chunk.toString() }),
  );
  proc.once("error", fail);
  proc.once("exit", () => processes.delete(proc));
  return proc;
}
async function jsDebug() {
  const port = await freePort();
  if (closing) throw Error("Session closed");
  const proc = adapter("WISP_JS_DEBUG", [String(port), host]);
  proc.stdout.resume();
  proc.on("exit", () => {
    if (!closing) fail(Error("js-debug exited"));
  });
  return port;
}
async function connect(launch) {
  if (launch.arguments.type === "firefox") {
    const proc = adapter("WISP_FIREFOX_DEBUG");
    return { input: proc.stdin, output: proc.stdout };
  }
  const port = await (backend ??= jsDebug());
  for (let i = 0; i < 100 && !closing; i++) {
    const socket = createConnection({ host, port });
    try {
      await once(socket, "connect");
      return { input: socket, output: socket };
    } catch (err) {
      if (err.code !== "ECONNREFUSED") throw err;
      await delay(40);
    }
  }
  throw Error("Cannot start js-debug");
}

async function openBrowser(base) {
  if (browserStarted || closing) return;
  browserStarted = true;
  clearTimeout(readyTimer);
  const config = await browserConfig(settings, settings.request, base);
  start(config);
}
const probing = new Set();
async function probe(url) {
  if (probing.has(url.origin) || browserStarted || closing || probing.size >= 8)
    return;
  probing.add(url.origin);
  while (!closing && !browserStarted) {
    try {
      const response = await fetch(url, {
        redirect: "manual",
        signal: AbortSignal.any([controller.signal, AbortSignal.timeout(1200)]),
      });
      await response.body?.cancel();
      if (response.status < 500) break;
    } catch {}
    await delay(125);
  }
  if (!closing && !browserStarted) await openBrowser(url);
}
function observe(child, message) {
  if (message.type !== "event") return;
  if (message.event === "terminated" && child.primary && !child.stopping) {
    if (!browserStarted)
      fail(Error("The dev server stopped before it was ready"));
    else stop();
  }
  if (message.event !== "output" || !settings.server || browserStarted) return;
  const { category, output } = message.body;
  if (!["stdout", "stderr", "console"].includes(category)) return;
  const receive = (child.streams[category] ??= announcements());
  for (const url of receive(output)) probe(url).catch(fail);
}

// Select the backend from the launch request. Respond to initialize first,
// then replay it and forward the backend's exact capabilities to Wisp.
function childConnection(client) {
  const child = { client, streams: {} };
  children.add(child);
  client.on("close", () => {
    children.delete(child);
    child.input?.end();
  });
  let init;
  const queue = [];
  async function route(request) {
    child.owns = request.command === "launch";
    const ticket = request.arguments.ticket;
    const intended = pending.get(ticket);
    if (!intended || child.input || child.connecting) {
      client.destroy();
      return;
    }
    pending.delete(ticket);
    child.connecting = true;
    child.primary = intended.primary;
    request.arguments = intended.configuration;
    const { input, output } = await connect(request);
    if (closing || client.destroyed) {
      input.end();
      return;
    }
    child.input = input;
    if (input !== output) input.on("error", fail);
    function backendGone() {
      if (!closing && child.primary && !child.stopping)
        fail(Error("Primary debug adapter disconnected"));
      client.end();
    }
    output.once("end", backendGone);
    output.once("close", backendGone);
    read(output, (message) => {
      if (message.type === "response" && message.command === "initialize") {
        if (!message.success) return fail(Error(message.message));
        write(client, {
          seq: ++seq,
          type: "event",
          event: "capabilities",
          body: { capabilities: message.body },
        });
        write(input, request);
        for (const pending of queue) write(input, pending);
        child.ready = true;
        return;
      }
      if (message.type === "request" && message.command === "startDebugging") {
        message.arguments.configuration = childTicket(
          message.arguments.configuration,
        );
      }
      observe(child, message);
      write(client, message);
    });
    init.arguments.adapterID = request.arguments.type;
    write(input, init);
  }
  read(client, (message) => {
    if (message.type === "request") {
      if (message.command === "initialize") {
        init = message;
        answer(client, message, { supportsConfigurationDoneRequest: true });
        return;
      }
      if (["launch", "attach"].includes(message.command)) {
        route(message).catch(fail);
        return;
      }
      if (message.command === "disconnect") child.stopping = true;
    }
    if (!child.ready) queue.push(message);
    else write(child.input, message);
  });
}
// Check the hint before launch. A listener already there belongs to
// someone else, even if its HTTP response looks like a healthy dev app.
async function occupied(url) {
  const socket = createConnection({
    host: url.hostname.replace(/^\[|\]$/g, ""),
    port: Number(url.port || (url.protocol === "https:" ? 443 : 80)),
    timeout: 1000,
  });
  socket.on("timeout", () => socket.destroy(Error("Port check timed out")));
  try {
    await once(socket, "connect");
    return true;
  } catch (err) {
    return err.code !== "ECONNREFUSED";
  } finally {
    socket.destroy();
  }
}

async function configure() {
  if (settings.server) {
    if (settings.request !== "launch")
      throw Error("An attach must not start a server");
    if (!discover(settings.browser))
      throw Error("Browser executable not found");
    if (settings.browser === "firefox" && !process.env.WISP_FIREFOX_DEBUG)
      throw Error("Set WISP_FIREFOX_DEBUG to the Firefox DAP bundle");
    const config = nodeConfig(settings);
    const hint = settings.readyUrl ? localURL(settings.readyUrl) : null;
    if (hint && (await occupied(hint))) probing.add(hint.origin);
    if (closing) return;
    start(config);
    readyTimer = setTimeout(
      () => fail(Error("Dev server readiness timed out")),
      settings.readyTimeout ?? 30000,
    );
    if (hint) probe(hint).catch(fail);
  } else openBrowser(localURL(settings.url)).catch(fail);
}
function parent(message) {
  if (message.type === "response") {
    if (!message.success)
      fail(Error(message.message || "Failed to start debug target"));
    return;
  }
  if (message.type !== "request") return;
  switch (message.command) {
    case "initialize":
      answer(root, message, { supportsConfigurationDoneRequest: true });
      break;
    case "launch":
    case "attach":
      settings = { ...message.arguments, request: message.command };
      answer(root, message);
      event("initialized");
      break;
    case "setBreakpoints":
      answer(root, message, {
        breakpoints: (message.arguments.breakpoints ?? []).map((p) => ({
          line: p.line,
          verified: false,
        })),
      });
      break;
    case "threads":
      answer(root, message, { threads: [] });
      break;
    case "configurationDone":
      answer(root, message);
      configure().catch(fail);
      break;
    case "disconnect":
      stop(message);
      break;
    default:
      answer(
        root,
        message,
        undefined,
        "Unsupported group request " + message.command,
      );
  }
}

const listener = createServer((client) => {
  if (!root) {
    root = client;
    read(client, parent);
    client.on("close", () => stop());
  } else if (settings && !closing) childConnection(client);
  else client.destroy();
});
listener.listen(Number(process.argv[2]), host);
process.on("SIGTERM", () => stop());
process.on("SIGINT", () => stop());
