import { accessSync, constants, statSync, readFileSync } from "node:fs";
import { delimiter, isAbsolute, join } from "node:path";
import { createServer } from "node:net";
import { once } from "node:events";

export const host = "127.0.0.1";
const browsers = {
  chrome: [
    "Google Chrome",
    "Google/Chrome/Application/chrome.exe",
    "google-chrome",
    "chromium",
    "chromium-browser",
  ],
  edge: [
    "Microsoft Edge",
    "Microsoft/Edge/Application/msedge.exe",
    "microsoft-edge",
    "microsoft-edge-stable",
  ],
  firefox: ["Firefox", "Mozilla Firefox/firefox.exe", "firefox", "firefox-esr"],
};
export function discover(browser, env = process.env) {
  if (!Object.hasOwn(browsers, browser))
    throw Error("Choose Chrome, Edge or Firefox");
  const [mac, windows, ...names] = browsers[browser];
  const override = env["WISP_" + browser.toUpperCase()];
  const paths = override
    ? [override]
    : [
        ...["/Applications", join(env.HOME ?? "", "Applications")].map((dir) =>
          join(
            dir,
            mac + ".app",
            "Contents/MacOS",
            browser === "firefox" ? "firefox" : mac,
          ),
        ),
        ...[env.PROGRAMFILES, env["PROGRAMFILES(X86)"], env.LOCALAPPDATA]
          .filter(Boolean)
          .map((dir) => join(dir, windows)),
        ...(env.PATH ?? "")
          .split(delimiter)
          .filter(isAbsolute)
          .flatMap((dir) => names.map((name) => join(dir, name))),
      ];
  return paths.find((file) => {
    if (!isAbsolute(file)) return false;
    try {
      accessSync(file, constants.X_OK);
      return statSync(file).isFile();
    } catch {
      return false;
    }
  });
}

export async function freePort() {
  const socket = createServer().listen(0, host);
  await once(socket, "listening");
  const { port } = socket.address();
  socket.close();
  await once(socket, "close");
  return port;
}

export function localURL(value) {
  const url = new URL(value);
  if (
    !["localhost", "127.0.0.1", "[::1]"].includes(url.hostname) ||
    url.username ||
    url.password ||
    !["http:", "https:"].includes(url.protocol) ||
    url.port === "0"
  )
    throw Error("Expected a loopback web URL");
  return url;
}

// stdout and stderr chunks can split anywhere, even inside the port
// or an ANSI color sequence. Only commit delimited origins.
export function announcements() {
  let tail = "";
  return (chunk) => {
    const text = (tail + chunk).replace(/\x1b\[[0-9;]*m/g, "");
    const urls = [];
    let end = 0;
    for (const match of text.matchAll(
      /https?:\/\/(?:localhost|127\.0\.0\.1|\[::1\]):\d{1,5}(?=[/\s])/g,
    )) {
      end = match.index + match[0].length;
      try {
        urls.push(localURL(match[0]));
      } catch {}
    }
    tail = text.slice(Math.max(end, text.length - 256));
    return urls;
  };
}

function manager(cwd) {
  try {
    const declared = JSON.parse(
      readFileSync(join(cwd, "package.json"), "utf8"),
    ).packageManager;
    if (declared) return declared.split("@")[0];
  } catch (err) {
    if (err.code !== "ENOENT") throw err;
  }
  const files = [
    ["pnpm-lock.yaml", "pnpm"],
    ["yarn.lock", "yarn"],
    ["package-lock.json", "npm"],
    ["bun.lock", "bun"],
    ["bun.lockb", "bun"],
  ];
  const options = new Set(
    files
      .filter(([file]) =>
        statSync(join(cwd, file), { throwIfNoEntry: false })?.isFile(),
      )
      .map(([, name]) => name),
  );
  if (options.size > 1)
    throw Error("Specify the package manager for this dev server");
  return [...options][0] ?? "npm";
}
export function nodeConfig({ server, cwd, noDebug }) {
  if (!isAbsolute(cwd)) throw Error("Expected absolute server cwd");
  const config = {
    name: "Dev server",
    type: "pwa-node",
    request: "launch",
    cwd,
    console: "internalConsole",
    // Dev tools that write directly to process.stdout bypass console APIs.
    outputCapture: "std",
    autoAttachChildProcesses: true,
    pauseForSourceMap: true,
    sourceMaps: true,
    noDebug,
  };
  if (server.program) {
    if (!isAbsolute(server.program))
      throw Error("Expected absolute server program");
    config.program = server.program;
    config.args = server.args ?? [];
  } else {
    const tool = server.manager ?? manager(cwd);
    if (
      !["npm", "pnpm", "yarn", "bun"].includes(tool) ||
      typeof server.script !== "string" ||
      !server.script ||
      /^[-]|[\x00-\x1f]/.test(server.script)
    )
      throw Error("Invalid package script or manager");
    config.runtimeExecutable = tool;
    config.runtimeArgs = ["run", server.script];
  }
  return config;
}

export async function browserConfig(args, request, base) {
  const { browser, webRoot = args.cwd, headless = false, port, noDebug } = args;
  if (!isAbsolute(webRoot) || !Object.hasOwn(browsers, browser))
    throw Error("Choose a browser and absolute webRoot");
  const url = new URL(args.route ?? "", base);
  if (url.origin !== base.origin)
    throw Error("Route must stay on the dev server");
  const firefox = browser === "firefox";
  const type = firefox
    ? "firefox"
    : browser === "edge"
      ? "pwa-msedge"
      : "pwa-chrome";
  const config = {
    type,
    name: browser,
    request,
    url: url.href,
    webRoot,
    sourceMaps: true,
    noDebug,
  };
  // Some optimizers emit an absolute sourceRoot with project-relative sources.
  // Resolve that root directly. The more specific source folder also lets
  // js-debug map a local breakpoint back to the shorter HTTP path.
  const folder = args.sourceMapDirectory;
  if (folder != null) {
    if (
      args.webPrefix != null ||
      typeof folder !== "string" ||
      !/^[a-zA-Z0-9_-]+$/.test(folder)
    )
      throw Error("Expected a source directory name without a web prefix");
    if (!firefox && webRoot.startsWith("/"))
      config.pathMapping = {
        [webRoot]: webRoot,
        ["/" + folder]: join(webRoot, folder),
      };
  }
  const prefix = args.webPrefix;
  if (prefix != null) {
    if (typeof prefix !== "string" || !/^(?:\/[a-zA-Z0-9_-]+)+$/.test(prefix))
      throw Error("Expected a local URL path prefix");
    if (firefox)
      config.pathMappings = [
        { url: url.origin + prefix + "/", path: webRoot + "/" },
      ];
    else config.pathMapping = { [prefix]: webRoot };
  }
  if (request === "attach") {
    if (url.href.includes("*")) throw Error("Attach needs a specific URL");
    if (!Number.isInteger(port) || port < 1 || port > 65535)
      throw Error("Expected a local browser inspector port");
    return {
      ...config,
      port,
      ...(firefox
        ? { host, tabFilter: url.href, reloadOnAttach: false }
        : { address: host, urlFilter: url.href }),
    };
  }
  const file = discover(browser);
  if (!file)
    throw Error(
      "Set WISP_" + browser.toUpperCase() + " to the browser executable",
    );
  if (firefox)
    return {
      ...config,
      port: await freePort(),
      firefoxExecutable: file,
      firefoxArgs: headless ? ["-headless"] : [],
      timeout: 15,
    };
  return {
    ...config,
    runtimeExecutable: file,
    runtimeArgs: [
      ...(headless ? ["--headless"] : []),
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-background-networking",
    ],
    userDataDir: true,
  };
}
