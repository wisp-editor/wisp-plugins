// Produce groups of ordinary .wisp archives. The host still prompts for
// each package individually. This tool never opens a user's Wisp profile.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  writeFileSync,
} from "node:fs";
import { basename, join, resolve } from "node:path";

const here = import.meta.dirname;
const root = resolve(here, "../..");
const groups = JSON.parse(readFileSync(join(here, "bundles.json"), "utf8"));
const requested = process.argv.slice(2);
const selected = requested.includes("--all")
  ? Object.keys(groups)
  : [...new Set(requested)];
if (
  !selected.length ||
  requested.some((name) => name !== "--all" && !Object.hasOwn(groups, name))
) {
  console.log("Usage: node plugins/js-bundles/build.mjs --all | <group> [...]");
  for (const [name, paths] of Object.entries(groups))
    console.log(name, paths.map((path) => basename(path)).join(", "));
  process.exit(requested.length ? 1 : 0);
}

const cli = join(root, "target/debug/wisp-plugin");
const archives = join(root, "target/js-audit");
const parent = join(root, "target/js-bundles");
mkdirSync(parent, { recursive: true });
mkdirSync(archives, { recursive: true });
const output = mkdtempSync(join(parent, "build-"));
const run = (...args) =>
  execFileSync(cli, args, { cwd: root, stdio: "inherit" });
const sources = new Map();
for (const name of selected) {
  for (const path of groups[name]) {
    const id = basename(path);
    if (sources.has(id) && sources.get(id) !== path)
      throw new Error("Conflicting sources for " + id);
    sources.set(id, path);
  }
}
for (const [id, path] of sources) {
  const dir = join(root, "plugins", path);
  if (existsSync(join(dir, "Cargo.toml"))) run("build", "--dir", dir);
  run("check", "--dir", dir);
  run("pack", "--dir", dir, "--out", join(archives, id + ".wisp"));
}

let adapter;
if (sources.has("js-runtime") || sources.has("js-browser")) {
  adapter = execFileSync(
    "npm",
    [
      "pack",
      "--silent",
      "--ignore-scripts",
      "--offline",
      "--cache",
      join(archives, "npm-cache"),
      "--pack-destination",
      archives,
    ],
    {
      cwd: join(root, "plugins/js-runtime/adapter"),
      encoding: "utf8",
    },
  ).trim();
}
for (const name of selected) {
  const dir = join(output, name);
  mkdirSync(dir);
  const ids = groups[name].map((path) => basename(path));
  const files = ids.map((id) => id + ".wisp");
  if (ids.includes("js-runtime") || ids.includes("js-browser"))
    files.push(adapter);
  const hashes = [];
  for (const file of files) {
    const target = join(dir, file);
    copyFileSync(join(archives, file), target);
    const digest = createHash("sha256")
      .update(readFileSync(target))
      .digest("hex");
    hashes.push(digest + "  " + file);
  }
  writeFileSync(join(dir, "SHA256SUMS"), hashes.join("\n") + "\n");
  copyFileSync(join(here, "INSTALL.md"), join(dir, "INSTALL.md"));
}
console.log(
  "Built",
  selected.length,
  "groups from",
  sources.size,
  "plugins in",
  output,
);
