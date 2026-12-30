#!/usr/bin/env node
// Offline GUI screenshot generator for the v0.5.0 KoStacon Wallet.
//
// It starts the real `kostacond` (local testnet node) and the real
// `kostacon-wallet-gui` (loopback server), drives a headless Chromium/Edge via
// the DevTools protocol, and captures real screenshots of the embedded SPA.
// Everything runs on 127.0.0.1 with throw-away testnet data; no network,
// telemetry, real seed or real funds are involved.
//
// Requirements:
//   * built binaries: target/debug/kostacond[.exe] and
//     target/debug/kostacon-wallet-gui[.exe]
//   * Node.js >= 22 (global WebSocket + fetch)
//   * Microsoft Edge or Google Chrome installed
//
// Usage from the repository root:
//   node scripts/gui_screenshots.mjs --out docs/screenshots
//
// Optional: --browser <path> --width 1440 --height 960 --keep-open
// The demo password is deliberately public and used only for the temporary
// testnet wallet created in the OS temp directory.

import { spawn } from 'node:child_process';
import {
  closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync,
} from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import process from 'node:process';

const ROOT = process.cwd();
const args = process.argv.slice(2);
function argValue(name, fallback) {
  const i = args.indexOf(name);
  return i >= 0 && i + 1 < args.length ? args[i + 1] : fallback;
}
const hasFlag = (name) => args.includes(name);
const OUT = path.resolve(argValue('--out', 'docs/screenshots'));
const WIDTH = Number(argValue('--width', '1440'));
const HEIGHT = Number(argValue('--height', '960'));
const KEEP_OPEN = hasFlag('--keep-open');
const DEMO_PASSWORD = 'Correct-Horse-Battery-Staple-42!';
const NODE_PASSWORD = 'Demo-Node-Wallet-Passphrase-77!';

const exe = process.platform === 'win32' ? '.exe' : '';
const NODE_BIN = process.env.KOSTACOND_BIN || path.join(ROOT, 'target', 'debug', `kostacond${exe}`);
const GUI_BIN = process.env.KOSTACON_GUI_BIN || path.join(ROOT, 'target', 'debug', `kostacon-wallet-gui${exe}`);
const BROWSER_CANDIDATES = [
  argValue('--browser', ''),
  process.env.BROWSER_PATH || '',
  'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
  'C:/Program Files/Google/Chrome/Application/chrome.exe',
  'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
  '/usr/bin/google-chrome',
  '/usr/bin/chromium',
  '/usr/bin/chromium-browser',
  '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
  '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
].filter(Boolean);

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const children = new Set();
const tempDirs = [];

function fail(message) {
  console.error(`gui_screenshots: ${message}`);
  process.exitCode = 1;
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

function startProcess(name, bin, argv, env, capture) {
  if (!existsSync(bin)) throw new Error(`missing binary ${bin} — build it first (cargo build --offline --locked -p ...)`);
  // Use regular files, not pipes, for child stdio. This works in confined
  // environments where opening anonymous pipes is not permitted, and keeps a
  // readable log for diagnostics without a live pipe reader.
  const logStem = path.join(os.tmpdir(), `kostacon-gui-shots-${name}-${process.pid}-${Date.now()}-${Math.floor(Math.random() * 1e6)}`);
  const outPath = `${logStem}.out.log`;
  const errPath = `${logStem}.err.log`;
  const outFd = openSync(outPath, 'a');
  const errFd = openSync(errPath, 'a');
  const child = spawn(bin, argv, {
    cwd: ROOT,
    env: { ...process.env, ...env },
    stdio: ['ignore', outFd, errFd],
    windowsHide: true,
  });
  closeSync(outFd);
  closeSync(errFd);
  children.add(child);
  const readLog = (file) => {
    try { return readFileSync(file, 'utf8'); } catch { return ''; }
  };
  child.on('exit', (code, signal) => {
    children.delete(child);
    if (capture && code && !keepAlive.has(child)) {
      console.error(`[${name}] exited code=${code} signal=${signal}\n${readLog(errPath).slice(-1500)}`);
    }
  });
  keepAlive.add(child);
  return {
    child,
    getStdout: () => readLog(outPath).slice(-200000),
    getStderr: () => readLog(errPath).slice(-200000),
  };
}

const keepAlive = new Set();

async function waitForHttp(url, timeoutMs = 30000) {
  const start = Date.now();
  let lastError = '';
  while (Date.now() - start < timeoutMs) {
    try {
      const response = await fetch(url);
      if (response.ok) return response;
      lastError = `HTTP ${response.status}`;
    } catch (error) {
      lastError = String(error);
    }
    await sleep(100);
  }
  throw new Error(`timed out waiting for ${url}: ${lastError}`);
}

async function rpc(port, method, params = []) {
  const response = await fetch(`http://127.0.0.1:${port}/`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }),
  });
  const json = await response.json();
  if (json.error) throw new Error(`node RPC ${method}: ${json.error.message}`);
  return json.result;
}

class CdpPage {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 1;
    this.pending = new Map();
    ws.addEventListener('message', (event) => {
      let message;
      try { message = JSON.parse(event.data); } catch { return; }
      if (message.id && this.pending.has(message.id)) {
        const { resolve, reject } = this.pending.get(message.id);
        this.pending.delete(message.id);
        if (message.error) reject(new Error(`${message.error.message}`));
        else resolve(message.result);
      }
    });
    ws.addEventListener('close', () => {
      for (const { reject } of this.pending.values()) reject(new Error('CDP socket closed'));
      this.pending.clear();
    });
  }
  send(method, params = {}) {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  async evaluate(expression) {
    const result = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (result.exceptionDetails) {
      throw new Error(`page evaluate failed: ${result.exceptionDetails.text || JSON.stringify(result.exceptionDetails)}`);
    }
    return result.result?.value;
  }
  async waitFor(expression, timeoutMs = 20000, label = expression) {
    const start = Date.now();
    let lastError = '';
    while (Date.now() - start < timeoutMs) {
      try {
        if (await this.evaluate(expression)) return;
      } catch (error) {
        lastError = String(error);
      }
      await sleep(150);
    }
    throw new Error(`timed out waiting for page condition: ${label} ${lastError}`);
  }
  async navigate(url) {
    await this.send('Page.navigate', { url });
    await this.waitFor('document.readyState === "complete"', 15000, 'document ready');
    await sleep(500);
  }
  async reload() {
    await this.send('Page.reload', { ignoreCache: true });
    await sleep(300);
    await this.waitFor('document.readyState === "complete"', 15000, 'reload complete');
    await sleep(600);
  }
  async click(selector) {
    const ok = await this.evaluate(`(() => { const el = document.querySelector(${JSON.stringify(selector)}); if (!el) return false; el.click(); return true; })()`);
    if (!ok) throw new Error(`selector not found: ${selector}`);
  }
  async setInput(selector, value) {
    const ok = await this.evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return false;
      const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
      const setter = Object.getOwnPropertyDescriptor(proto, 'value').set;
      setter.call(el, ${JSON.stringify(value)});
      el.dispatchEvent(new Event('input', { bubbles: true }));
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    if (!ok) throw new Error(`input not found: ${selector}`);
  }
  async screenshot(file) {
    // Give CSS transitions and fetches a moment to settle, then capture the
    // visible viewport exactly as a user would see it.
    await sleep(900);
    const shot = await this.send('Page.captureScreenshot', { format: 'png', fromSurface: true });
    writeFileSync(file, Buffer.from(shot.data, 'base64'));
    console.log(`captured ${path.relative(ROOT, file)}`);
  }
}

async function main() {
  mkdirSync(OUT, { recursive: true });
  const browser = BROWSER_CANDIDATES.find((candidate) => existsSync(candidate));
  if (!browser) throw new Error('no Chromium/Edge/Chrome browser found; pass --browser <path>');

  // Keep disposable data under the repository's build directory: child
  // processes (node/GUI/browser) can always write there in sandboxed dev
  // environments where the OS temp directory may have a restrictive ACL.
  const targetDir = path.join(ROOT, 'target');
  mkdirSync(targetDir, { recursive: true });
  const temp = mkdtempSync(path.join(targetDir, 'gui-shots-'));
  tempDirs.push(temp);
  const nodeData = path.join(temp, 'node-data');
  const walletData = path.join(temp, 'wallet-data');
  const browserData = path.join(temp, 'browser-data');
  const rpcPort = await freePort();
  const debugPort = await freePort();

  // Never inherit proxy/token/password variables from the caller. The cookies
  // and token-var names used by dev shells are intentionally not forwarded.
  const baseEnv = { ...process.env };
  for (const key of Object.keys(baseEnv)) {
    if (/^(KOSTACON|KOSTACOND|HTTP_PROXY|HTTPS_PROXY|ALL_PROXY|NO_PROXY|npm_)/i.test(key)) delete baseEnv[key];
  }
  const nodeProc = startProcess(
    'kostacond',
    NODE_BIN,
    ['--datadir', nodeData, '--listen', '127.0.0.1:0', '--rpc', `127.0.0.1:${rpcPort}`],
    { ...baseEnv, KOSTACOND_WALLET_PASSWORD: NODE_PASSWORD },
    true,
  );
  let guiProc;
  let page;
  let browserProc;
  try {
    // The node's wallet password is only in its process environment. Give it
    // time to create the genesis DB and bind RPC.
    await waitForHttp(`http://127.0.0.1:${rpcPort}/health`, 60000).catch(async (error) => {
      // Some nodes expose only POST /; fall back to a JSON-RPC probe.
      const start = Date.now();
      while (Date.now() - start < 60000) {
        try { await rpc(rpcPort, 'getblockcount'); return; } catch { await sleep(200); }
      }
      throw new Error(`${error}\nnode stderr:\n${nodeProc.getStderr().slice(-3000)}`);
    });
    console.log(`node RPC on 127.0.0.1:${rpcPort}`);
    if ((await rpc(rpcPort, 'getblockcount')) !== 0) throw new Error('demo node is not at a fresh genesis');

    guiProc = startProcess(
      'gui',
      GUI_BIN,
      ['--home', walletData, '--node', `http://127.0.0.1:${rpcPort}`, '--port', '0', '--no-open'],
      { ...baseEnv, KOSTACON_RPC_TOKEN: '' },
      true,
    );
    const start = Date.now();
    let guiUrl = '';
    while (Date.now() - start < 30000) {
      const match = guiProc.getStdout().match(/URL:\s*(http:\/\/127\.0\.0\.1:\d+\/?)/);
      if (match) { guiUrl = match[1]; break; }
      if (guiProc.getStdout().includes('error')) break;
      await sleep(100);
    }
    if (!guiUrl) throw new Error(`GUI did not print a URL\nstdout:\n${guiProc.getStdout()}\nstderr:\n${guiProc.getStderr()}`);
    const base = new URL(guiUrl);
    if (base.hostname !== '127.0.0.1') throw new Error(`GUI bound unexpected host ${base.hostname}`);
    console.log(`GUI at ${base.href} (token stays in-process)`);

    const html = await (await fetch(base.href)).text();
    const tokenMatch = html.match(/<meta name="kostacon-token" content="([0-9a-f]+)">/i);
    if (!tokenMatch) throw new Error('GUI HTML did not contain the session-token bootstrap meta tag');
    const token = tokenMatch[1];
    const api = async (pathname, method = 'GET', body) => {
      const response = await fetch(new URL(pathname, base), {
        method,
        headers: {
          'X-Kostacon-Token': token,
          ...(body === undefined ? {} : { 'Content-Type': 'application/json' }),
        },
        body: body === undefined ? undefined : JSON.stringify(body),
      });
      const json = await response.json().catch(() => ({}));
      if (!json.ok) throw new Error(`API ${method} ${pathname} failed: HTTP ${response.status} ${JSON.stringify(json.error || json)}`);
      return json.data;
    };

    // Headless browser with remote debugging; create one tab via CDP.
    browserProc = startProcess(
      'browser',
      browser,
      [
        '--headless=new', '--disable-gpu', '--hide-scrollbars', '--no-first-run',
        '--no-default-browser-check', '--disable-extensions', '--disable-background-networking',
        '--disable-component-update', '--disable-sync', '--metrics-recording-only',
        '--force-device-scale-factor=1', `--window-size=${WIDTH},${HEIGHT}`,
        `--user-data-dir=${browserData}`, `--remote-debugging-port=${debugPort}`, 'about:blank',
      ],
      { ...baseEnv, NO_PROXY: '127.0.0.1,localhost', no_proxy: '127.0.0.1,localhost' },
      false,
    );
    await waitForHttp(`http://127.0.0.1:${debugPort}/json/version`, 30000);
    const tabResponse = await fetch(`http://127.0.0.1:${debugPort}/json/new?${encodeURIComponent('about:blank')}`, { method: 'PUT' });
    const tab = await tabResponse.json();
    if (!tab.webSocketDebuggerUrl) throw new Error(`could not create browser tab: ${JSON.stringify(tab)}`);
    const ws = new WebSocket(tab.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener('open', resolve, { once: true });
      ws.addEventListener('error', () => reject(new Error('CDP WebSocket connection failed')), { once: true });
    });
    page = new CdpPage(ws);
    await page.send('Page.enable');
    await page.send('Runtime.enable');
    await page.send('Emulation.setDeviceMetricsOverride', { width: WIDTH, height: HEIGHT, deviceScaleFactor: 1, mobile: false });
    await page.send('Emulation.setEmulatedMedia', { features: [{ name: 'prefers-color-scheme', value: 'dark' }] });

    // 1) Onboarding (empty data directory).
    await page.navigate(base.href);
    await page.waitFor('!!document.querySelector(".onboard")', 20000, 'onboarding welcome');
    await page.screenshot(path.join(OUT, 'gui-onboarding.png'));
    await page.click('[data-action="onboarding-open"][data-mode="create"]');
    await page.waitFor('!!document.querySelector("#onboard-password")', 10000, 'create form');
    await page.setInput('#onboard-name', 'main');
    await page.setInput('#onboard-password', DEMO_PASSWORD);
    await page.setInput('#onboard-password2', DEMO_PASSWORD);
    await sleep(900);
    await page.screenshot(path.join(OUT, 'gui-onboarding-create.png'));

    // 2) Create a real wallet via the API on the same server, fund it from the
    // real node, and sync. (The browser onboarding state is discarded by reload.)
    await api('/api/wallets/create', 'POST', { name: 'main', password: DEMO_PASSWORD });
    const current = await api('/api/address/current');
    const mainAddress = current.address.address;
    const mined = await rpc(rpcPort, 'generateblocks', [20, mainAddress]);
    if (!Array.isArray(mined) || mined.length !== 20) throw new Error('generateblocks did not return 20 hashes');
    const synced = await api('/api/sync', 'POST', {});
    if (!synced) throw new Error('sync returned no data');
    const summary = await api('/api/balance');
    console.log(`demo wallet funded: ${mainAddress.slice(0, 18)}… total=${JSON.stringify(summary.balance?.total ?? summary.total)}`);

    // Add a contact and a second subaddress through the real endpoints so the
    // Contacts/Subaddresses/Send screens show populated data.
    const newAddress = await api('/api/address/new', 'POST', {});
    await api('/api/contacts/add', 'POST', {
      name: 'Alice',
      address: newAddress.address.address,
      note: 'Rent — May',
    });
    // Send-screen contact picker may show Bob; add a second contact with a
    // different deterministic address from a throwaway wallet on the node is
    // unnecessary — Alice and a note are enough for the address-book capture.
    // Settings for theme tests stay at defaults until the final screenshots.

    // 3) Dashboard after reload.
    await page.navigate(base.href);
    await page.waitFor('!!document.querySelector(".sidebar")', 20000, 'dashboard sidebar');
    await page.waitFor('document.body.innerText.includes("Total balance") || document.body.innerText.includes("Your private balance")', 20000, 'dashboard content');
    await sleep(1800);
    await page.screenshot(path.join(OUT, 'gui-dashboard.png'));

    // 4) Receive (QR is fetched from /api/qr and drawn on a canvas).
    await page.click('.nav [data-screen="receive"]');
    await page.waitFor('!!document.querySelector("canvas")', 15000, 'receive QR canvas');
    await sleep(1200);
    await page.screenshot(path.join(OUT, 'gui-receive.png'));

    // 5) Send form (empty, showing available balance and validation hints).
    await page.click('.nav [data-screen="send"]');
    await page.waitFor('document.body.innerText.includes("Recipient address")', 15000, 'send form');
    await sleep(900);
    await page.screenshot(path.join(OUT, 'gui-send.png'));

    // 6) History with the mined coinbases.
    await page.click('.nav [data-screen="history"]');
    await page.waitFor('document.body.innerText.includes("History") || document.body.innerText.includes("Transactions")', 15000, 'history');
    await sleep(1500);
    await page.screenshot(path.join(OUT, 'gui-history.png'));

    // 7) Contacts populated via the API.
    await page.click('.nav [data-screen="contacts"]');
    await page.waitFor('document.body.innerText.includes("Alice")', 15000, 'contacts row');
    await sleep(900);
    await page.screenshot(path.join(OUT, 'gui-contacts.png'));

    // 8) Settings in Russian + light theme, persisted through wallet-core.
    await api('/api/settings', 'PATCH', { theme: 'light', language: 'ru', autolock_secs: 120 });
    await page.reload();
    await page.waitFor('!!document.querySelector(".sidebar")', 20000, 'Russian dashboard');
    await page.click('.nav [data-screen="settings"]');
    await page.waitFor('document.body.innerText.includes("Настройки")', 15000, 'Russian settings');
    await sleep(1200);
    await page.screenshot(path.join(OUT, 'gui-settings-light-ru.png'));

    // Reset the demo UI prefs so the next run of the script starts predictable.
    await api('/api/settings', 'PATCH', { theme: 'dark', language: 'en', autolock_secs: 300 });
    console.log(`done: ${OUT}`);
    if (KEEP_OPEN) {
      console.log(`--keep-open: browser left running at ${base.href}; press Ctrl+C to stop.`);
      await new Promise(() => {});
    }
  } finally {
    try { page?.ws?.close(); } catch { /* ignore */ }
    for (const child of [...children]) {
      try { child.kill(); } catch { /* ignore */ }
    }
    await sleep(200);
    // Browser starts helper processes; the direct child exit normally reaps
    // them. Remove only our private temp directory after a short delay.
    setTimeout(() => {
      for (const dir of tempDirs) {
        try { rmSync(dir, { recursive: true, force: true }); } catch { /* best effort */ }
      }
    }, 100);
  }
}

main().catch((error) => {
  fail(error?.stack || String(error));
  // Let finally-cleanup in main run; if the error happened before it was
  // entered, kill children here.
  for (const child of [...children]) {
    try { child.kill(); } catch { /* ignore */ }
  }
  process.exitCode = 1;
});
