import { test } from "node:test";
import assert from "node:assert/strict";
import {
  announcements,
  localURL,
  nodeConfig,
  browserConfig,
  discover,
} from "./browser.mjs";
import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("only local server announcements, including colored Vite output", () => {
  assert.equal(
    announcements()("Local: \x1b[36mhttp://localhost:\x1b[1m5174\x1b[22m/")[0]
      .port,
    "5174",
  );
  for (const url of [
    "http://localhost:0",
    "http://other:8080",
    "http://localhost:89@other/",
    "file:///tmp",
    "http://127.0.0.1:65536",
    "http://localhost:80.example.com/",
  ]) {
    assert.throws(() => localURL(url));
    assert.deepEqual(announcements()(url + "\n"), []);
  }
});
test("attach selects only local targets and stays on origin", async () => {
  const base = localURL("http://127.0.0.1:5100");
  const args = { browser: "firefox", cwd: process.cwd(), port: 6000 };
  const config = await browserConfig(args, "attach", base);
  assert.equal(config.host, "127.0.0.1");
  for (const browser of ["chrome", "edge", "firefox"]) {
    const target = await browserConfig(
      { ...args, browser, route: "/app" },
      "attach",
      base,
    );
    assert.equal(target.urlFilter ?? target.tabFilter, base.origin + "/app");
  }
  assert.equal(config.reloadOnAttach, false);
  for (const route of ["//other", "https://elsewhere/", "file:///tmp"])
    await assert.rejects(browserConfig({ ...args, route }, "attach", base));
  await assert.rejects(browserConfig({ ...args, port: 0 }, "attach", base));
});
test("choose a manager within the selected directory", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "web-debug-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  writeFileSync(join(cwd, "pnpm-lock.yaml"), "");
  const config = nodeConfig({ cwd, server: { script: "dev:app" } });
  assert.equal(config.outputCapture, "std");
  assert.equal(config.runtimeExecutable, "pnpm");
  assert.deepEqual(config.runtimeArgs, ["run", "dev:app"]);
  writeFileSync(join(cwd, "yarn.lock"), "");
  assert.throws(() => nodeConfig({ cwd, server: { script: "dev" } }));
  assert.throws(() =>
    nodeConfig({ cwd, server: { script: "-C", manager: "npm" } }),
  );
  assert.throws(() =>
    nodeConfig({ cwd, server: { script: "dev", manager: "./npm" } }),
  );
});
test("discovery honors explicit executable paths", () => {
  assert.equal(
    discover("edge", { WISP_EDGE: process.execPath }),
    process.execPath,
  );
  assert.equal(discover("edge", { WISP_EDGE: "./untrusted" }), undefined);
  assert.throws(() => discover("constructor"));
});

test("split ports and several announcements in one chunk", () => {
  const receive = announcements();
  assert.deepEqual(receive("http://localhost:51"), []);
  assert.deepEqual(
    receive("74/ and http://localhost:5175\nhttp://localhost:5").map(
      (u) => u.port,
    ),
    ["5174", "5175"],
  );
  assert.deepEqual(
    receive("176/").map((u) => u.port),
    ["5176"],
  );
});

test("mount a local source directory under an asset prefix", async () => {
  const base = localURL("http://127.0.0.1:5173/");
  const args = {
    browser: "chrome",
    cwd: process.cwd(),
    port: 5000,
    webPrefix: "/_nuxt",
  };
  const chrome = await browserConfig(args, "attach", base);
  assert.deepEqual(chrome.pathMapping, { "/_nuxt": args.cwd });
  const fox = await browserConfig(
    { ...args, browser: "firefox" },
    "attach",
    base,
  );
  assert.deepEqual(fox.pathMappings, [
    { url: base.origin + "/_nuxt/", path: args.cwd + "/" },
  ]);
  for (const webPrefix of ["//evil", "/../escape", "http://remote", "", 2])
    await assert.rejects(browserConfig({ ...args, webPrefix }, "attach", base));
});

test("absolute source roots retain the HTTP source directory", async () => {
  const base = localURL("http://localhost:5173/");
  const args = {
    browser: "chrome",
    cwd: process.cwd(),
    port: 5000,
    sourceMapDirectory: "src",
  };
  const config = await browserConfig(args, "attach", base);
  if (args.cwd.startsWith("/"))
    assert.deepEqual(config.pathMapping, {
      [args.cwd]: args.cwd,
      "/src": join(args.cwd, "src"),
    });
  for (const sourceMapDirectory of ["../out", "", "/src", "src/foo"])
    await assert.rejects(
      browserConfig({ ...args, sourceMapDirectory }, "attach", base),
    );
});
