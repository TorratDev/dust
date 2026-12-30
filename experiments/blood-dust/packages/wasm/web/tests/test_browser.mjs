#!/usr/bin/env node
// Zero-dependency Node 22 raw-CDP browser E2E test for the Dust Blood web shell/PWA.
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, "../../../..");
const WEB_DIR = path.join(ROOT, "packages", "wasm", "web");
const SERVER = path.join(WEB_DIR, "server.py");
const WASM_PATH = path.resolve(
  process.argv[2] ?? process.env.DUST_WASM ?? path.join(ROOT, "target", "dust_blood.wasm")
);
const ROM_PATH = path.resolve(
  process.argv[3] ?? process.env.DUST_ROM ?? path.join(ROOT, "target", "roms", "homebrew_ds.nds")
);
const BROWSER_NAMES = [
  "brave-browser",
  "google-chrome",
  "google-chrome-stable",
  "chromium",
  "chromium-browser",
];
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function pass(message) {
  console.log(`PASS: ${message}`);
}

function failMessage(message) {
  return new Error(message);
}

function isExecutable(file) {
  try {
    fs.accessSync(file, fs.constants.X_OK);
    return fs.statSync(file).isFile();
  } catch {
    return false;
  }
}

function findInPath(name) {
  if (name.includes("/") || name.includes("\\")) return isExecutable(name) ? name : null;
  for (const dir of (process.env.PATH ?? "").split(path.delimiter)) {
    if (!dir) continue;
    const candidate = path.join(dir, name);
    if (isExecutable(candidate)) return candidate;
  }
  return null;
}

function resolveBrowser() {
  const explicit = process.env.DUST_BROWSER_BIN;
  if (explicit) {
    const found = findInPath(explicit);
    if (found) return found;
    console.error(`FAIL: DUST_BROWSER_BIN is not executable: ${explicit}`);
    process.exit(1);
  }
  for (const name of BROWSER_NAMES) {
    const found = findInPath(name);
    if (found) return found;
  }
  const tried = `DUST_BROWSER_BIN, ${BROWSER_NAMES.join(", ")}`;
  if (process.env.DUST_REQUIRE_BROWSER === "1") {
    console.error(`FAIL: no Chromium browser found (tried ${tried})`);
    process.exit(1);
  }
  console.log(`SKIP: no Chromium browser found (tried ${tried}); set DUST_BROWSER_BIN to run`);
  process.exit(0);
}

class CdpClient {
  constructor(url) {
    this.url = url;
    this.nextId = 1;
    this.pending = new Map();
    this.handlers = new Map();
  }

  async connect(timeoutMs = 10000) {
    this.ws = new WebSocket(this.url);
    await new Promise((resolve, reject) => {
      const timer = setTimeout(
        () => reject(new Error(`timed out connecting to CDP ${this.url}`)),
        timeoutMs
      );
      this.ws.addEventListener(
        "open",
        () => {
          clearTimeout(timer);
          resolve();
        },
        { once: true }
      );
      this.ws.addEventListener(
        "error",
        () => {
          clearTimeout(timer);
          reject(new Error(`CDP WebSocket error connecting to ${this.url}`));
        },
        { once: true }
      );
    });
    this.ws.addEventListener("message", (event) => {
      let msg;
      try {
        const data =
          typeof event.data === "string" ? event.data : Buffer.from(event.data).toString("utf8");
        msg = JSON.parse(data);
      } catch {
        return;
      }
      if (msg.id !== undefined) {
        const pending = this.pending.get(msg.id);
        if (!pending) return;
        this.pending.delete(msg.id);
        clearTimeout(pending.timer);
        if (msg.error) {
          const extra = msg.error.data ? ` (${msg.error.data})` : "";
          pending.reject(new Error(`${pending.method}: ${msg.error.message}${extra}`));
        } else {
          pending.resolve(msg.result ?? {});
        }
      } else if (msg.method) {
        const set = this.handlers.get(msg.method);
        if (set) {
          for (const fn of [...set]) {
            try {
              fn(msg.params ?? {});
            } catch {}
          }
        }
      }
    });
    this.ws.addEventListener("close", () => {
      for (const pending of this.pending.values()) {
        clearTimeout(pending.timer);
        pending.reject(new Error(`CDP connection closed during ${pending.method}`));
      }
      this.pending.clear();
    });
  }

  on(method, fn) {
    let set = this.handlers.get(method);
    if (!set) {
      set = new Set();
      this.handlers.set(method, set);
    }
    set.add(fn);
    return () => set.delete(fn);
  }

  send(method, params = {}, timeoutMs = 15000) {
    if (!this.ws || this.ws.readyState !== 1) {
      return Promise.reject(new Error(`CDP not connected (${method})`));
    }
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        reject(new Error(`CDP timeout after ${timeoutMs}ms: ${method}`));
      }, timeoutMs);
      this.pending.set(id, { resolve, reject, method, timer });
      try {
        this.ws.send(JSON.stringify({ id, method, params }));
      } catch (err) {
        clearTimeout(timer);
        this.pending.delete(id);
        reject(err);
      }
    });
  }

  close() {
    try {
      this.ws?.close();
    } catch {}
  }
}

async function evaluate(cdp, expression, timeoutMs = 15000) {
  const res = await cdp.send(
    "Runtime.evaluate",
    { expression, awaitPromise: true, returnByValue: true, userGesture: true },
    timeoutMs
  );
  if (res.exceptionDetails) {
    const detail =
      res.exceptionDetails.exception?.description ??
      res.exceptionDetails.text ??
      "unknown exception";
    throw new Error(`page evaluation failed: ${detail}`);
  }
  return res.result?.value;
}

async function waitForValue(cdp, expression, predicate, label, timeoutMs = 15000, intervalMs = 100) {
  const deadline = Date.now() + timeoutMs;
  let last;
  let lastError;
  while (Date.now() < deadline) {
    try {
      last = await evaluate(cdp, expression, Math.min(5000, timeoutMs));
      if (predicate(last)) return last;
    } catch (err) {
      lastError = err;
    }
    await sleep(intervalMs);
  }
  const detail = lastError
    ? `error=${lastError.message}`
    : `last=${JSON.stringify(last)}`;
  throw failMessage(`timed out after ${timeoutMs}ms waiting for ${label} (${detail})`);
}

async function stopProcess(proc, { group = false } = {}) {
  if (!proc || proc.exitCode !== null || proc.signalCode) return;
  const kill = (signal) => {
    try {
      if (group) process.kill(-proc.pid, signal);
      else proc.kill(signal);
    } catch {}
  };
  kill("SIGTERM");
  await Promise.race([new Promise((resolve) => proc.once("exit", resolve)), sleep(3000)]);
  if (proc.exitCode === null && !proc.signalCode) {
    kill("SIGKILL");
    await Promise.race([new Promise((resolve) => proc.once("exit", resolve)), sleep(1000)]);
  }
}

function parseSwInfo(swText) {
  const prefixMatch = swText.match(/const\s+CACHE_PREFIX\s*=\s*["']([^"']+)["']/);
  const nameMatch = swText.match(/const\s+CACHE_NAME\s*=\s*([^;\n]+)/);
  if (!prefixMatch || !nameMatch) throw new Error("could not parse CACHE_PREFIX/CACHE_NAME from sw.js");
  const prefix = prefixMatch[1];
  const expr = nameMatch[1].trim();
  let cacheName = null;
  const literal = expr.match(/^["']([^"']+)["']$/);
  const template = expr.match(/^`\$\{CACHE_PREFIX\}([^`]*)`$/);
  if (literal) cacheName = literal[1];
  else if (template) cacheName = prefix + template[1];
  if (!cacheName) throw new Error(`unsupported CACHE_NAME expression in sw.js: ${expr}`);

  const assetsMatch = swText.match(/const\s+SHELL_ASSETS\s*=\s*\[([\s\S]*?)\]\s*;/);
  if (!assetsMatch) throw new Error("could not parse SHELL_ASSETS from sw.js");
  const assets = [];
  for (const match of assetsMatch[1].matchAll(/["']([^"']+)["']/g)) assets.push(match[1]);
  if (assets.length === 0) throw new Error("SHELL_ASSETS is empty in sw.js");
  return { cacheName, assets };
}

function tail(text, max = 4000) {
  if (!text) return "";
  return text.length > max ? `...${text.slice(-max)}` : text;
}

async function main() {
  const browserBin = resolveBrowser();
  if (!fs.existsSync(WASM_PATH) || !fs.statSync(WASM_PATH).isFile()) {
    throw failMessage(`wasm not found: ${WASM_PATH}`);
  }
  if (!fs.existsSync(ROM_PATH) || !fs.statSync(ROM_PATH).isFile()) {
    throw failMessage(`ROM not found: ${ROM_PATH} (try: python3 tools/gen_homebrew_roms.py target/roms)`);
  }
  if (!fs.existsSync(SERVER)) throw failMessage(`server.py not found: ${SERVER}`);

  const romBytes = fs.readFileSync(ROM_PATH);
  if (romBytes.length === 0) throw failMessage(`ROM is empty: ${ROM_PATH}`);
  const swInfo = parseSwInfo(fs.readFileSync(path.join(WEB_DIR, "sw.js"), "utf8"));
  console.log(`==> browser: ${browserBin}`);
  console.log(`==> wasm: ${WASM_PATH}`);
  console.log(`==> rom: ${ROM_PATH}`);

  const tmpBase = fs.existsSync("/tmp/opencode") ? "/tmp/opencode" : os.tmpdir();
  const tmpRoot = fs.mkdtempSync(path.join(tmpBase, "dust-web-browser-"));
  const shellDir = path.join(tmpRoot, "shell");
  const profileDir = path.join(tmpRoot, "profile");
  const downloadDir = path.join(tmpRoot, "downloads");
  let serverProc = null;
  let browserProc = null;
  let cdp = null;
  let browserCdp = null;
  let serverOutput = "";
  let browserOutput = "";

  async function cleanupResources() {
    try {
      cdp?.close();
    } catch {}
    try {
      browserCdp?.close();
    } catch {}
    try {
      await stopProcess(browserProc, { group: true });
      if (browserProc) {
        // Kill any Chromium child processes still in the group after the main process exits.
        try {
          process.kill(-browserProc.pid, "SIGKILL");
        } catch {}
        for (let i = 0; i < 40; i++) {
          try {
            process.kill(-browserProc.pid, 0);
          } catch {
            break;
          }
          await sleep(50);
        }
      }
    } catch {}
    try {
      await stopProcess(serverProc);
    } catch {}
    try {
      fs.rmSync(tmpRoot, { recursive: true, force: true, maxRetries: 5, retryDelay: 100 });
    } catch {}
  }
  let cleanupPromise = null;
  const runCleanup = () => {
    if (!cleanupPromise) cleanupPromise = cleanupResources();
    return cleanupPromise;
  };
  let signalExitCode = null;
  const onSignal = (code) => {
    if (signalExitCode !== null) return;
    signalExitCode = code;
    runCleanup().finally(() => process.exit(signalExitCode));
  };
  const onSigint = () => onSignal(130);
  const onSigterm = () => onSignal(143);
  process.on("SIGINT", onSigint);
  process.on("SIGTERM", onSigterm);

  try {
    fs.mkdirSync(shellDir, { recursive: true });
    fs.mkdirSync(profileDir, { recursive: true });
    fs.mkdirSync(downloadDir, { recursive: true });
    fs.cpSync(WEB_DIR, shellDir, {
      recursive: true,
      filter: (src) => {
        const rel = path.relative(WEB_DIR, src);
        if (!rel) return true;
        const base = path.basename(src);
        if (rel === "dust_blood.wasm") return false;
        if (rel === "tests" || rel.startsWith(`tests${path.sep}`)) return false;
        if (base === "__pycache__" || base === ".gitignore") return false;
        return true;
      },
    });
    fs.copyFileSync(WASM_PATH, path.join(shellDir, "dust_blood.wasm"));

    // Start the isolated static server on an ephemeral port.
    const serverInfo = await new Promise((resolve, reject) => {
      const proc = spawn(
        process.env.PYTHON ?? "python3",
        ["-u", SERVER, "--host", "127.0.0.1", "--port", "0", "--directory", shellDir],
        { stdio: ["ignore", "pipe", "pipe"] }
      );
      serverProc = proc;
      let buffer = "";
      let settled = false;
      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        reject(failMessage(`timed out waiting for server.py output: ${buffer.trim()}`));
      }, 10000);
      const onData = (chunk) => {
        const text = chunk.toString("utf8");
        buffer += text;
        serverOutput = `${serverOutput}${text}`.slice(-20000);
        if (settled) return;
        const match = buffer.match(/Open (http:\/\/[^\s]+\/)/);
        if (match) {
          settled = true;
          clearTimeout(timer);
          resolve({ proc, url: match[1] });
        }
      };
      proc.stdout.on("data", onData);
      proc.stderr.on("data", onData);
      proc.on("error", (err) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        reject(failMessage(`failed to spawn server.py: ${err.message}`));
      });
      proc.on("exit", (code, signal) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        reject(
          failMessage(
            `server exited early code=${code} signal=${signal}: ${buffer.trim()}`
          )
        );
      });
    });
    const appUrl = serverInfo.url;
    pass(`isolated server started at ${appUrl}`);

    // Launch a fresh headless Chromium with software WebGL and no autoplay gesture.
    const browserArgs = [
      `--user-data-dir=${profileDir}`,
      "--headless=new",
      "--remote-debugging-port=0",
      "--remote-allow-origins=*",
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-background-networking",
      "--disable-component-update",
      "--disable-sync",
      "--disable-extensions",
      "--disable-dev-shm-usage",
      "--autoplay-policy=no-user-gesture-required",
      "--mute-audio",
      "--use-angle=swiftshader",
      "--enable-unsafe-swiftshader",
      "--no-sandbox",
      "--window-size=1280,900",
      "about:blank",
    ];
    let browserWsUrl = null;
    let browserExit = null;
    const browserInfo = await new Promise((resolve, reject) => {
      const proc = spawn(browserBin, browserArgs, {
        detached: true,
        stdio: ["ignore", "pipe", "pipe"],
      });
      browserProc = proc;
      let buffer = "";
      let settled = false;
      let timer = null;
      let pollTimer = null;
      let pendingActivePort = null;
      const settle = (fn, value) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (pollTimer) clearInterval(pollTimer);
        fn(value);
      };
      const tryActivePort = () => {
        if (settled) return;
        try {
          const lines = fs
            .readFileSync(path.join(profileDir, "DevToolsActivePort"), "utf8")
            .split(/\r?\n/);
          if (lines.length < 2) return;
          const port = Number(lines[0]);
          const wsPath = lines[1]?.trim();
          if (!Number.isInteger(port) || port <= 0) return;
          if (!wsPath || !/^\/devtools\/browser\/[A-Za-z0-9._-]{8,}$/.test(wsPath)) return;
          const candidate = `${port}${wsPath}`;
          if (candidate !== pendingActivePort) {
            pendingActivePort = candidate;
            return;
          }
          const wsUrl = `ws://127.0.0.1:${port}${wsPath}`;
          browserWsUrl = wsUrl;
          settle(resolve, { proc, wsUrl });
        } catch {}
      };
      timer = setTimeout(() => {
        settle(
          reject,
          failMessage(`timed out waiting for DevTools endpoint: ${buffer.trim().slice(-2000)}`)
        );
      }, 15000);
      pollTimer = setInterval(tryActivePort, 100);
      tryActivePort();
      const onData = (chunk) => {
        const text = chunk.toString("utf8");
        buffer += text;
        browserOutput = `${browserOutput}${text}`.slice(-20000);
        if (settled) return;
        const match = buffer.match(/DevTools listening on (ws:\/\/[^\s]+)/);
        if (match) {
          browserWsUrl = match[1];
          settle(resolve, { proc, wsUrl: match[1] });
        }
      };
      proc.stdout.on("data", onData);
      proc.stderr.on("data", onData);
      proc.on("error", (err) => {
        settle(reject, failMessage(`failed to launch browser ${browserBin}: ${err.message}`));
      });
      proc.on("exit", (code, signal) => {
        browserExit = { code, signal };
        settle(
          reject,
          failMessage(
            `browser exited early code=${code} signal=${signal}: ${buffer.trim().slice(-2000)}`
          )
        );
      });
    });
    if (!browserInfo.wsUrl) throw failMessage("missing browser DevTools endpoint");
    const devtoolsPort = new URL(browserWsUrl).port;
    pass(`launched headless browser (${browserBin}) on CDP port ${devtoolsPort}`);

    // Find the initial about:blank page target via the DevTools HTTP endpoint.
    let pageTarget = null;
    const targetDeadline = Date.now() + 10000;
    let lastTargetError = "";
    while (Date.now() < targetDeadline) {
      if (browserExit) {
        throw failMessage(`browser exited before page target: ${JSON.stringify(browserExit)}`);
      }
      try {
        const res = await fetch(`http://127.0.0.1:${devtoolsPort}/json/list`, {
          signal: AbortSignal.timeout(2000),
        });
        const list = await res.json();
        pageTarget = list.find((t) => t.type === "page" && t.webSocketDebuggerUrl) ?? null;
        if (pageTarget) break;
        const created = await fetch(
          `http://127.0.0.1:${devtoolsPort}/json/new?about:blank`,
          { method: "PUT", signal: AbortSignal.timeout(2000) }
        );
        if (created.ok) {
          const target = await created.json();
          if (target?.webSocketDebuggerUrl) {
            pageTarget = target;
            break;
          }
        }
      } catch (err) {
        lastTargetError = err.message;
      }
      await sleep(100);
    }
    if (!pageTarget) {
      throw failMessage(
        `could not find CDP page target: ${lastTargetError || "none listed"}`
      );
    }

    cdp = new CdpClient(pageTarget.webSocketDebuggerUrl);
    await cdp.connect();
    await cdp.send("Page.enable");
    await cdp.send("Runtime.enable");

    const uncaught = [];
    cdp.on("Runtime.exceptionThrown", (params) => {
      const details = params.exceptionDetails ?? {};
      const description =
        details.exception?.description ??
        `${details.text ?? "uncaught exception"} at ${details.url ?? "?"}:${(details.lineNumber ?? 0) + 1}`;
      uncaught.push(description);
    });

    await cdp.send("Page.navigate", { url: appUrl });
    const initialStatus = await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Ready"),
      "initial Ready status",
      30000
    );
    pass(`initial status Ready: ${initialStatus}`);

    const swReady = await evaluate(
      cdp,
      `(async () => {
        if (!("serviceWorker" in navigator)) return { supported: false };
        return await Promise.race([
          navigator.serviceWorker.ready.then((r) => ({
            supported: true,
            active: !!r.active,
            scope: r.scope,
          })),
          new Promise((resolve) =>
            setTimeout(() => resolve({ supported: true, timeout: true }), 12000)
          ),
        ]);
      })()`,
      15000
    );
    if (!swReady || !swReady.supported || swReady.timeout || !swReady.active) {
      throw failMessage(`service worker not ready: ${JSON.stringify(swReady)}`);
    }
    pass(`service worker ready (scope ${swReady.scope})`);

    const hasController = await waitForValue(
      cdp,
      `!!navigator.serviceWorker.controller`,
      (value) => value === true,
      "service worker controller",
      10000
    );
    if (!hasController) throw failMessage("service worker controller missing");
    pass("service worker controls the page");

    const cacheCheck = await evaluate(
      cdp,
      `(async () => {
        const name = ${JSON.stringify(swInfo.cacheName)};
        const assets = ${JSON.stringify(swInfo.assets)};
        const keys = await caches.keys();
        const cache = await caches.open(name);
        const missing = [];
        for (const asset of assets) {
          const response = await cache.match(new URL(asset, location.href).href);
          if (!response) missing.push(asset);
        }
        return { keys, missing };
      })()`,
      15000
    );
    if (!cacheCheck.keys.includes(swInfo.cacheName)) {
      throw failMessage(
        `SW cache ${swInfo.cacheName} missing; caches=${JSON.stringify(cacheCheck.keys)}`
      );
    }
    pass(`SW cache ${swInfo.cacheName} present`);
    if (cacheCheck.missing.length > 0) {
      throw failMessage(
        `SW cache missing precached assets: ${cacheCheck.missing.join(", ")}`
      );
    }
    pass(`SW precached all ${swInfo.assets.length} shell assets`);

    const manifest = await cdp.send("Page.getAppManifest", {}, 15000);
    const manifestErrors = manifest.errors ?? [];
    if (manifestErrors.length > 0) {
      throw failMessage(`manifest errors: ${JSON.stringify(manifestErrors)}`);
    }
    pass("manifest errors empty");

    const installability = await cdp.send("Page.getInstallabilityErrors", {}, 15000);
    const installErrors = installability.installabilityErrors ?? [];
    if (installErrors.length > 0) {
      throw failMessage(`installability errors: ${JSON.stringify(installErrors)}`);
    }
    pass("installability errors empty");

    // Stop the dev server and verify the service worker serves the shell offline.
    await stopProcess(serverProc);
    serverProc = null;
    pass("stopped dev server for offline reload");

    const loadEvent = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        off();
        reject(failMessage("timed out waiting for offline reload load event"));
      }, 20000);
      const off = cdp.on("Page.loadEventFired", () => {
        clearTimeout(timer);
        off();
        resolve();
      });
    });
    await cdp.send("Page.reload", { ignoreCache: true });
    await loadEvent;
    const offlineStatus = await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Ready"),
      "offline reload Ready status",
      30000
    );
    pass(`offline reload Ready: ${offlineStatus}`);
    const offlineController = await waitForValue(
      cdp,
      `!!navigator.serviceWorker.controller`,
      (value) => value === true,
      "offline reload service worker controller",
      10000
    );
    if (!offlineController) throw failMessage("offline reload lost SW controller");
    pass("offline reload controlled by service worker");

    // Inject the ROM as a File through DataTransfer + change (not DOM.setFileInputFiles).
    const romBase64 = romBytes.toString("base64");
    const injected = await evaluate(
      cdp,
      `(() => {
        const raw = atob(${JSON.stringify(romBase64)});
        const bytes = new Uint8Array(raw.length);
        for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
        const file = new File([bytes], "homebrew_ds.nds", { type: "application/octet-stream" });
        const dt = new DataTransfer();
        dt.items.add(file);
        const input = document.getElementById("romInput");
        if (!input) throw new Error("#romInput missing");
        input.files = dt.files;
        const injected = { count: input.files.length, name: input.files[0]?.name, size: input.files[0]?.size };
        input.dispatchEvent(new Event("change", { bubbles: true }));
        return injected;
      })()`,
      30000
    );
    if (injected.count !== 1 || injected.name !== "homebrew_ds.nds" || injected.size !== romBytes.length) {
      throw failMessage(`ROM injection failed: ${JSON.stringify(injected)}`);
    }
    pass("injected homebrew_ds.nds via DataTransfer + change");

    const runningStatus = await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Running homebrew_ds.nds"),
      "Running homebrew_ds.nds status",
      20000
    );
    pass(`ROM status: ${runningStatus}`);

    await waitForValue(
      cdp,
      `Number(document.getElementById("frameCount")?.textContent ?? "0")`,
      (value) => typeof value === "number" && value > 0,
      "frameCount > 0",
      15000
    );
    const frameCount = await evaluate(
      cdp,
      `Number(document.getElementById("frameCount")?.textContent ?? "0")`
    );
    pass(`frameCount advanced to ${frameCount}`);

    await evaluate(cdp, `document.getElementById("saveStateBtn").click(); true`);
    const savedStatus = await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Saved DS state"),
      "Saved DS state status",
      15000
    );
    pass(`save state status: ${savedStatus}`);

    await waitForValue(
      cdp,
      `!document.getElementById("loadStateBtn")?.disabled`,
      (value) => value === true,
      "load state button enabled after save",
      5000
    );
    await evaluate(cdp, `document.getElementById("loadStateBtn").click(); true`);
    const loadedStatus = await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Loaded DS state"),
      "Loaded DS state status",
      15000
    );
    pass(`load state status: ${loadedStatus}`);

    // Click Screenshot and verify the downloaded PNG signature.
    try {
      await cdp.send("Page.setDownloadBehavior", {
        behavior: "allow",
        downloadPath: downloadDir,
      });
    } catch (pageErr) {
      browserCdp = new CdpClient(browserWsUrl);
      await browserCdp.connect();
      await browserCdp.send("Browser.setDownloadBehavior", {
        behavior: "allow",
        downloadPath: downloadDir,
      });
      pass(`download behavior set via browser target (${pageErr.message})`);
    }
    await evaluate(cdp, `document.getElementById("screenshotBtn").click(); true`);
    const screenshotStatus = await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Saved screenshot to "),
      "Saved screenshot status",
      15000
    );
    pass(`screenshot status: ${screenshotStatus}`);

    let pngFile = null;
    let pngBytes = null;
    const downloadDeadline = Date.now() + 15000;
    while (Date.now() < downloadDeadline) {
      const names = fs
        .readdirSync(downloadDir)
        .filter((name) => name.endsWith(".png"))
        .sort();
      for (const name of names) {
        try {
          const bytes = fs.readFileSync(path.join(downloadDir, name));
          if (bytes.length >= PNG_SIGNATURE.length && bytes.subarray(0, 8).equals(PNG_SIGNATURE)) {
            pngFile = name;
            pngBytes = bytes;
            break;
          }
        } catch {}
      }
      if (pngFile) break;
      await sleep(100);
    }
    if (!pngFile) {
      throw failMessage(
        `no valid PNG downloaded to ${downloadDir}; files=${JSON.stringify(fs.readdirSync(downloadDir))}`
      );
    }
    if (!pngFile.startsWith("dust-homebrew_ds-")) {
      throw failMessage(`unexpected screenshot filename: ${pngFile}`);
    }
    pass(`downloaded ${pngFile} (${pngBytes.length} bytes, valid PNG signature)`);

    // Verify suspended-audio resume retry: bounded wait falls back to gesture listeners
    // without re-arming resume/timers on repeated ROM loads, and listeners are really removed.
    await cdp.send("Page.addScriptToEvaluateOnNewDocument", {
      source: `(() => {
        let failAddModuleOnce = false;
        try {
          failAddModuleOnce = sessionStorage.getItem("__dustFailAddModule") === "1";
          if (failAddModuleOnce) sessionStorage.removeItem("__dustFailAddModule");
        } catch {}
        const state = {
          contexts: [],
          closed: 0,
          addModuleCalls: 0,
          resumes: 0,
          resumePlan: [],
          failAddModuleOnce,
        };
        window.__audioState = state;
        window.__captureListeners = { pointerdown: 0, keydown: 0, touchstart: 0 };
        window.__captureAdds = { pointerdown: 0, keydown: 0, touchstart: 0 };
        window.__captureRemoves = { pointerdown: 0, keydown: 0, touchstart: 0 };
        const isCapture = (opts) =>
          typeof opts === "boolean" ? opts : !!(opts && opts.capture);
        const rawAdd = window.addEventListener.bind(window);
        const rawRemove = window.removeEventListener.bind(window);
        window.addEventListener = (type, fn, opts) => {
          if (isCapture(opts) && type in window.__captureListeners) {
            window.__captureListeners[type] += 1;
            window.__captureAdds[type] += 1;
          }
          return rawAdd(type, fn, opts);
        };
        window.removeEventListener = (type, fn, opts) => {
          if (isCapture(opts) && type in window.__captureListeners) {
            window.__captureListeners[type] -= 1;
            window.__captureRemoves[type] += 1;
          }
          return rawRemove(type, fn, opts);
        };
        window.__audioProbe = () => {
          const ctx = state.contexts[state.contexts.length - 1] || null;
          return {
            state: ctx ? ctx.state : null,
            resumes: state.resumes,
            addModuleCalls: state.addModuleCalls,
            closed: state.closed,
            contexts: state.contexts.map((c) => ({
              state: c.state,
              closed: c.closed,
              resumes: c.resumes,
            })),
            ctxResumes: ctx ? ctx.resumes : 0,
            capture: { ...window.__captureListeners },
            adds: { ...window.__captureAdds },
            removes: { ...window.__captureRemoves },
          };
        };
        class FakeAudioContext {
          constructor() {
            this.state = "suspended";
            this.sampleRate = 48000;
            this.destination = {};
            this.closed = false;
            this.resumes = 0;
            this.audioWorklet = {
              addModule: async () => {
                state.addModuleCalls += 1;
                if (state.failAddModuleOnce) {
                  state.failAddModuleOnce = false;
                  throw new Error("fake addModule failure");
                }
              },
            };
            state.contexts.push(this);
          }
          resume() {
            state.resumes += 1;
            this.resumes += 1;
            const plan = state.resumePlan.shift() || "pending";
            if (plan === "resolve") {
              this.state = "running";
              return Promise.resolve();
            }
            if (plan === "reject") {
              return Promise.reject(new Error("fake resume rejected"));
            }
            return new Promise(() => {});
          }
          close() {
            this.closed = true;
            this.state = "closed";
            state.closed += 1;
            return Promise.resolve();
          }
        }
        class FakeAudioWorkletNode {
          constructor() {
            this.port = { postMessage() {} };
          }
          connect() {}
        }
        window.AudioContext = FakeAudioContext;
        window.AudioWorkletNode = FakeAudioWorkletNode;
      })();`,
    });
    const audioLoadEvent = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        off();
        reject(failMessage("timed out waiting for audio stub reload load event"));
      }, 20000);
      const off = cdp.on("Page.loadEventFired", () => {
        clearTimeout(timer);
        off();
        resolve();
      });
    });
    await cdp.send("Page.reload", { ignoreCache: true });
    await audioLoadEvent;
    await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Ready"),
      "audio stub reload Ready status",
      30000
    );
    const injectAudioRom = () =>
      evaluate(
        cdp,
        `(() => {
          const raw = atob(${JSON.stringify(romBase64)});
          const bytes = new Uint8Array(raw.length);
          for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
          const file = new File([bytes], "homebrew_ds.nds", { type: "application/octet-stream" });
          const dt = new DataTransfer();
          dt.items.add(file);
          const input = document.getElementById("romInput");
          input.files = dt.files;
          input.dispatchEvent(new Event("change", { bubbles: true }));
          return input.files.length;
        })()`,
        30000
      );
    const injectAudioRomAndWait = async (label) => {
      await evaluate(
        cdp,
        `document.getElementById("status").textContent = "injecting-audio"; true`
      );
      await injectAudioRom();
      return await waitForValue(
        cdp,
        `document.getElementById("status")?.textContent ?? ""`,
        (value) => typeof value === "string" && value.startsWith("Running homebrew_ds.nds"),
        label,
        20000
      );
    };
    const audioProbe = () => evaluate(cdp, `window.__audioProbe()`);
    const listenerCounts = (n) => ({ pointerdown: n, keydown: n, touchstart: n });
    const expectAudio = (probe, expected, label) => {
      for (const [field, want] of Object.entries(expected)) {
        const actual = probe ? probe[field] : undefined;
        const ok =
          want && typeof want === "object"
            ? JSON.stringify(actual) === JSON.stringify(want)
            : actual === want;
        if (!ok) {
          throw failMessage(
            `${label}: expected ${field}=${JSON.stringify(want)}, got ${JSON.stringify(actual)} (probe=${JSON.stringify(probe)})`
          );
        }
      }
      return probe;
    };

    await evaluate(cdp, `window.__audioState.resumePlan = ["pending", "resolve"]; true`);
    await injectAudioRomAndWait("audio stub initial Running status");
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "suspended" &&
        p.resumes === 1 &&
        p.capture.pointerdown === 1 &&
        p.capture.keydown === 1 &&
        p.capture.touchstart === 1,
      "initial suspended audio gesture listeners",
      5000
    );
    expectAudio(
      await audioProbe(),
      {
        state: "suspended",
        resumes: 1,
        capture: listenerCounts(1),
        contexts: [{ state: "suspended", closed: false, resumes: 1 }],
      },
      "initial suspended audio"
    );
    await injectAudioRomAndWait("audio stub second Running status");
    await sleep(100);
    expectAudio(
      await audioProbe(),
      { state: "suspended", resumes: 1, capture: listenerCounts(1), addModuleCalls: 1 },
      "repeated ROM load"
    );
    await evaluate(cdp, `window.dispatchEvent(new Event("pointerdown")); true`);
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "running" &&
        p.resumes === 2 &&
        p.capture.pointerdown === 0 &&
        p.capture.keydown === 0 &&
        p.capture.touchstart === 0,
      "audio resume from pointerdown gesture",
      5000
    );
    expectAudio(
      await audioProbe(),
      {
        state: "running",
        resumes: 2,
        capture: listenerCounts(0),
        adds: listenerCounts(1),
        removes: listenerCounts(1),
      },
      "gesture listeners actually removed"
    );
    await evaluate(
      cdp,
      `(() => {
        window.__audioState.contexts[0].state = "suspended";
        window.dispatchEvent(new Event("pointerdown"));
        window.dispatchEvent(new Event("keydown"));
        window.dispatchEvent(new Event("touchstart"));
        return true;
      })()`
    );
    await sleep(100);
    expectAudio(
      await audioProbe(),
      { state: "suspended", resumes: 2, capture: listenerCounts(0) },
      "removed listeners stay silent when suspended"
    );

    // A gesture resume() that never settles must not wedge future gestures forever.
    await evaluate(cdp, `window.__audioState.resumePlan = ["pending", "pending", "resolve"]; true`);
    await injectAudioRomAndWait("audio stub pending wedge Running status");
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "suspended" &&
        p.resumes === 3 &&
        p.capture.pointerdown === 1 &&
        p.capture.keydown === 1 &&
        p.capture.touchstart === 1,
      "pending wedge gesture listeners installed",
      5000
    );
    await evaluate(cdp, `window.dispatchEvent(new Event("pointerdown")); true`);
    await sleep(700);
    expectAudio(
      await audioProbe(),
      { state: "suspended", resumes: 4, capture: listenerCounts(1) },
      "pending gesture times out and resets"
    );
    await evaluate(cdp, `window.dispatchEvent(new Event("keydown")); true`);
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "running" &&
        p.resumes === 5 &&
        p.capture.pointerdown === 0 &&
        p.capture.keydown === 0 &&
        p.capture.touchstart === 0,
      "pending gesture retry succeeds",
      5000
    );
    expectAudio(
      await audioProbe(),
      { state: "running", resumes: 5, capture: listenerCounts(0) },
      "pending gesture retry removed listeners"
    );

    // A rejected resume() must fall back to gesture listeners without wedging or throwing.
    await evaluate(
      cdp,
      `(() => {
        window.__audioState.contexts[0].state = "suspended";
        window.__audioState.resumePlan = ["reject", "resolve"];
        return true;
      })()`
    );
    await injectAudioRomAndWait("audio stub rejection Running status");
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "suspended" &&
        p.resumes === 6 &&
        p.capture.pointerdown === 1 &&
        p.capture.keydown === 1 &&
        p.capture.touchstart === 1,
      "resume rejection falls back to gesture listeners",
      5000
    );
    expectAudio(
      await audioProbe(),
      { state: "suspended", resumes: 6, capture: listenerCounts(1) },
      "resume rejection fallback"
    );
    await injectAudioRomAndWait("audio stub rejection retry skip Running status");
    await sleep(100);
    expectAudio(
      await audioProbe(),
      { state: "suspended", resumes: 6, capture: listenerCounts(1) },
      "rejected resume does not re-arm on ROM load"
    );
    await evaluate(cdp, `window.dispatchEvent(new Event("touchstart")); true`);
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "running" &&
        p.resumes === 7 &&
        p.capture.pointerdown === 0 &&
        p.capture.keydown === 0 &&
        p.capture.touchstart === 0,
      "gesture after rejection resumes",
      5000
    );
    expectAudio(
      await audioProbe(),
      { state: "running", resumes: 7, capture: listenerCounts(0) },
      "gesture after rejection removed listeners"
    );

    // addModule failure closes/resets the broken context and a later ROM load retries cleanly.
    await evaluate(cdp, `sessionStorage.setItem("__dustFailAddModule", "1"); true`);
    const failureLoadEvent = new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        off();
        reject(failMessage("timed out waiting for addModule failure reload load event"));
      }, 20000);
      const off = cdp.on("Page.loadEventFired", () => {
        clearTimeout(timer);
        off();
        resolve();
      });
    });
    await cdp.send("Page.reload", { ignoreCache: true });
    await failureLoadEvent;
    await waitForValue(
      cdp,
      `document.getElementById("status")?.textContent ?? ""`,
      (value) => typeof value === "string" && value.startsWith("Ready"),
      "audio addModule failure reload Ready status",
      30000
    );
    await evaluate(cdp, `window.__audioState.resumePlan = ["resolve"]; true`);
    await injectAudioRomAndWait("audio addModule failure Running status");
    expectAudio(
      await audioProbe(),
      {
        state: "closed",
        resumes: 0,
        addModuleCalls: 1,
        closed: 1,
        capture: listenerCounts(0),
        contexts: [{ state: "closed", closed: true, resumes: 0 }],
      },
      "addModule failure closes and resets context"
    );
    await injectAudioRomAndWait("audio addModule retry Running status");
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) => p && p.state === "running" && p.resumes === 1 && p.contexts.length === 2,
      "audio context retry after addModule failure",
      5000
    );
    expectAudio(
      await audioProbe(),
      {
        state: "running",
        resumes: 1,
        addModuleCalls: 2,
        closed: 1,
        capture: listenerCounts(0),
        contexts: [
          { state: "closed", closed: true, resumes: 0 },
          { state: "running", closed: false, resumes: 1 },
        ],
      },
      "addModule retry creates fresh context"
    );

    // Overlapping ROM loads while the first bounded resume is pending must share one
    // resume entry/timer and one ctx.resume() call, then fall back once to gesture listeners.
    await evaluate(
      cdp,
      `(() => {
        const state = window.__audioState;
        const ctx = state.contexts[state.contexts.length - 1];
        ctx.state = "suspended";
        state.resumePlan = ["pending", "resolve"];
        const status = document.getElementById("status");
        status.textContent = "injecting-overlap";
        window.__overlapStatusLog = [];
        window.__overlapObserver?.disconnect();
        const observer = new MutationObserver((records) => {
          for (const record of records) {
            let text = null;
            for (const node of record.addedNodes) {
              if (node.nodeType === 1 || node.nodeType === 3) text = node.textContent;
            }
            if (text === null && record.type === "characterData") text = record.target.textContent;
            if (text === null) continue;
            window.__overlapStatusLog.push({
              text,
              capture: { ...window.__captureListeners },
              resumes: state.resumes,
              state: ctx.state,
            });
          }
        });
        observer.observe(status, { childList: true, characterData: true, subtree: true });
        window.__overlapObserver = observer;
        return true;
      })()`
    );
    await evaluate(
      cdp,
      `(() => {
        const raw = atob(${JSON.stringify(romBase64)});
        const bytes = new Uint8Array(raw.length);
        for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
        const input = document.getElementById("romInput");
        for (const name of ["overlap_a.nds", "overlap_b.nds"]) {
          const file = new File([bytes], name, { type: "application/octet-stream" });
          const dt = new DataTransfer();
          dt.items.add(file);
          input.files = dt.files;
          input.dispatchEvent(new Event("change", { bubbles: true }));
        }
        return true;
      })()`,
      30000
    );
    const overlapLog = await waitForValue(
      cdp,
      `window.__overlapStatusLog`,
      (log) =>
        Array.isArray(log) &&
        ["overlap_a.nds", "overlap_b.nds"].every((name) =>
          log.some((entry) => typeof entry.text === "string" && entry.text.startsWith(`Running ${name} `))
        ),
      "both overlapping loads report Running after shared pending resume",
      10000
    );
    const overlapRunning = overlapLog.filter(
      (entry) => typeof entry.text === "string" && entry.text.startsWith("Running ")
    );
    if (overlapRunning.length !== 2) {
      throw failMessage(
        `overlapping loads expected two Running transitions, got ${JSON.stringify(overlapRunning)}`
      );
    }
    for (const entry of overlapRunning) {
      if (
        entry.capture.pointerdown !== 1 ||
        entry.capture.keydown !== 1 ||
        entry.capture.touchstart !== 1
      ) {
        throw failMessage(
          `overlapping Running transition did not occur after gesture listeners installed: ${JSON.stringify(overlapRunning)}`
        );
      }
      if (entry.resumes !== 2 || entry.state !== "suspended") {
        throw failMessage(
          `overlapping Running transition did not wait on shared pending resume: ${JSON.stringify(overlapRunning)}`
        );
      }
    }
    await evaluate(
      cdp,
      `(() => {
        window.__overlapObserver?.disconnect();
        delete window.__overlapStatusLog;
        delete window.__overlapObserver;
        return true;
      })()`
    );
    expectAudio(
      await audioProbe(),
      {
        state: "suspended",
        resumes: 2,
        addModuleCalls: 2,
        capture: listenerCounts(1),
        contexts: [
          { state: "closed", closed: true, resumes: 0 },
          { state: "suspended", closed: false, resumes: 2 },
        ],
      },
      "overlapping loads share one pending resume and gesture fallback"
    );
    await evaluate(cdp, `window.dispatchEvent(new Event("pointerdown")); true`);
    await waitForValue(
      cdp,
      `window.__audioProbe()`,
      (p) =>
        p &&
        p.state === "running" &&
        p.resumes === 3 &&
        p.capture.pointerdown === 0 &&
        p.capture.keydown === 0 &&
        p.capture.touchstart === 0,
      "overlapping loads gesture resumes shared context",
      5000
    );
    expectAudio(
      await audioProbe(),
      {
        state: "running",
        resumes: 3,
        addModuleCalls: 2,
        capture: listenerCounts(0),
        adds: listenerCounts(1),
        removes: listenerCounts(1),
        contexts: [
          { state: "closed", closed: true, resumes: 0 },
          { state: "running", closed: false, resumes: 3 },
        ],
      },
      "overlapping loads gesture cleans listeners"
    );

    pass(
      "suspended audio waits once, skips repeated loads, rejects/resumes safely, removes listeners, retries addModule failure, dedups overlapping loads"
    );

    if (uncaught.length > 0) {
      throw failMessage(`uncaught Runtime.exceptionThrown: ${uncaught.join(" | ")}`);
    }
    pass("no uncaught Runtime.exceptionThrown events");

    console.log("\nPASS: real browser CDP E2E passed");
  } catch (err) {
    console.error(`FAIL: ${err?.message ?? err}`);
    if (serverOutput.trim()) {
      console.error(`--- server output (tail) ---\n${tail(serverOutput.trim())}`);
    }
    if (browserOutput.trim()) {
      console.error(`--- browser output (tail) ---\n${tail(browserOutput.trim())}`);
    }
    return 1;
  } finally {
    await runCleanup();
    process.off("SIGINT", onSigint);
    process.off("SIGTERM", onSigterm);
    if (signalExitCode !== null) process.exit(signalExitCode);
  }
  return 0;
}

main()
  .then((code) => process.exit(code))
  .catch((err) => {
    console.error(`FAIL: unexpected error: ${err?.stack ?? err}`);
    process.exit(1);
  });
