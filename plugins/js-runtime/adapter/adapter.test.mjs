import test from "node:test";
import assert from "node:assert/strict";
import { reader, endpoint } from "./transport.mjs";
import { script } from "./source.mjs";
import { launch } from "./runtime.mjs";
import { pathToFileURL } from "node:url";
import { resolve } from "node:path";

test("stdio reads fragmented UTF-8 frames with byte counts", () => {
  const request = {
    type: "request",
    command: "launch",
    arguments: { program: "ї.ts" },
  };
  const text = JSON.stringify(request);
  const frame = Buffer.from(
    "Content-Length: " + Buffer.byteLength(text) + "\r\n\r\n" + text,
  );
  const messages = [];
  const feed = reader((m) => messages.push(m));
  for (const byte of frame) feed(Buffer.from([byte]));
  feed(Buffer.concat([frame, frame]));
  assert.deepEqual(messages, [request, request, request]);
  assert.throws(() => feed(Buffer.from("Content-Length: 8388609\r\n\r\n")));
});

test("attach only accepts local inspector addresses", () => {
  assert.equal(
    endpoint("ws://localhost:9000/a-b_c"),
    "ws://127.0.0.1:9000/a-b_c",
  );
  for (const addr of [
    "localhost:0/foo",
    "localhost:99999/foo",
    "user@localhost:7/foo",
    "localhost:7/foo?q=1",
    "127.0.0.1:4@remote/f",
    "remote:3/foo",
  ])
    assert.throws(() => endpoint("ws://" + addr));
});

test("source maps never redirect the file name or read remote files", () => {
  const path = resolve("project/ї.ts");
  const url = pathToFileURL(path).href;
  const payload = {
    version: 3,
    sources: ["../../redirect.ts"],
    names: [],
    mappings: "AACA;AACA",
  };
  const sourceMapURL =
    "data:application/json;base64," +
    Buffer.from(JSON.stringify(payload)).toString("base64");
  const source = script({ url, sourceMapURL });
  assert.equal(source.path, path);
  assert.deepEqual(source.original(0, 0), { line: 2, column: 1 });
  assert.equal(source.generated(1), 0);
  for (const unsupported of [
    "file:///invalid.map",
    "https://invalid.test",
    "data:application/json;base64,abcd",
  ]) {
    const fallback = script({ url, sourceMapURL: unsupported });
    assert.deepEqual(fallback.original(0, 0), { line: 1, column: 1 });
  }
});

test("launch accepts only the two runtimes, argv and an absolute program", () => {
  for (const args of [
    { runtime: "node", program: resolve("file.js") },
    { runtime: "bun", program: resolve("file.js"), testMode: "shell" },
    { runtime: "bun", program: "file.js" },
    { runtime: "deno", program: resolve("file.js"), args: "--allow-all" },
  ])
    assert.throws(() => launch(args, () => {}));
});
