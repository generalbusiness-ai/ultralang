#!/usr/bin/env node
// UltraLang Web UI End-to-End Headless Chrome Harness (zero external deps).
// Serves `examples/ui_web/` over a local HTTP server, drives real headless Chrome via CDP
// with the verified macOS Metal / Linux SwiftShader WebGPU flags, validates console health,
// renderer selection, frame/submit timings, idle damage gating, dirty-tile upload skipping,
// ARIA roles/labels, and captures DPR=1 & DPR=2 screenshots.

import { spawn, execFileSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..', '..');
const UI_WEB_DIR = path.join(REPO_ROOT, 'examples', 'ui_web');

const MIME = {
  '.html': 'text/html; charset=utf-8',
  '.js':   'text/javascript; charset=utf-8',
  '.mjs':  'text/javascript; charset=utf-8',
  '.wasm': 'application/wasm',
  '.css':  'text/css; charset=utf-8',
  '.png':  'image/png',
};

function parseArgs(argv) {
  const opts = {
    chrome: process.env.CHROME_BIN || '',
    wasmDir: UI_WEB_DIR,
    ultrac: '',
    outDir: '',
    scenario: 'all',
    frames: 30,
    idleMs: 1200,
    json: false,
    list: false,
  };
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--chrome' && i + 1 < argv.length) opts.chrome = argv[++i];
    else if (a === '--wasm-dir' && i + 1 < argv.length) opts.wasmDir = path.resolve(argv[++i]);
    else if (a === '--ultrac' && i + 1 < argv.length) opts.ultrac = path.resolve(argv[++i]);
    else if (a === '--out' && i + 1 < argv.length) opts.outDir = path.resolve(argv[++i]);
    else if (a === '--scenario' && i + 1 < argv.length) opts.scenario = argv[++i];
    else if (a === '--frames' && i + 1 < argv.length) opts.frames = Math.max(5, Number(argv[++i]) || 30);
    else if (a === '--idle-ms' && i + 1 < argv.length) opts.idleMs = Math.max(200, Number(argv[++i]) || 1200);
    else if (a === '--json') opts.json = true;
    else if (a === '--list') opts.list = true;
    else if (a === '-h' || a === '--help') {
      console.log(`Usage: node tools/web-e2e/run-chrome.mjs [options]
  --chrome <path>      Chrome/Chromium binary (or CHROME_BIN env; auto-detected)
  --wasm-dir <dir>     Directory holding gallery.wasm & ui_web.wasm (default: examples/ui_web)
  --ultrac <path>      Compile gallery.wasm & ui_web.wasm into a temp dir first
  --scenario <name>    Scenario name, comma-separated list, or 'all' (default: all)
  --frames <N>         Measured active frames for steady-state runs (default: 30)
  --idle-ms <ms>       Idle observation window for damage==0 check (default: 1200)
  --out <dir>          Save DPR=1 & DPR=2 PNG screenshots to <dir>
  --json               Emit machine-readable JSON summary to stdout
  --list               List available scenarios`);
      process.exit(0);
    }
  }
  return opts;
}

function detectChrome(explicit) {
  if (explicit && fs.existsSync(explicit)) return explicit;
  const candidates = process.platform === 'darwin'
    ? [
        '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
        '/Applications/Chromium.app/Contents/MacOS/Chromium',
        '/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary',
      ]
    : [
        '/usr/bin/google-chrome',
        '/usr/bin/google-chrome-stable',
        '/usr/bin/chromium',
        '/usr/bin/chromium-browser',
      ];
  for (const c of candidates) {
    if (fs.existsSync(c)) return c;
  }
  throw new Error('Chrome binary not found; pass --chrome <path> or set CHROME_BIN');
}

function webgpuChromeFlags() {
  if (process.platform === 'darwin') {
    return ['--enable-unsafe-webgpu', '--use-angle=metal', '--disable-gpu-sandbox'];
  }
  return [
    '--enable-unsafe-webgpu',
    '--enable-features=Vulkan',
    '--use-angle=swiftshader',
    '--enable-unsafe-swiftshader',
    '--disable-gpu-sandbox',
  ];
}

// Script coordinates (640x460 gallery):
//   Theme switch (Gallery): (44, 120)
//   Dialog button (Gallery): (128, 92)
//   Kit 2.0 tab (Gallery): (144, 180)
//   Kit 2.0 controls: Theme switch (290, 23), Palette btn (352, 23),
//     DataTable 'Widget' header (162, 63), Row 2 checkbox (33, 126),
//     Tree 'render' collapse chevron (50, 310), then 'kit' expand chevron (50, 364),
//     Combobox input (459, 276)
const KIT2_INTERACT = 'click:144,180;click:162,63;click:33,126;click:50,310;click:50,364;click:459,276;type:Web';
const KIT2_LIGHT_INTERACT = 'click:144,180;click:290,23;click:162,63;click:33,126;click:50,310;click:50,364;click:459,276;type:Web';
const KIT2_PALETTE_DARK = 'click:144,180;click:352,23';
const KIT2_PALETTE_LIGHT = 'click:144,180;click:290,23;click:352,23';

const SCENARIOS = [
  {
    name: 'gallery-dark-webgpu',
    query: 'app=gallery&renderer=webgpu',
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [1, 2],
    measure: true,
    minA11y: 33,
    expectRoles: ['button', 'switch', 'checkbox', 'slider', 'tab', 'textbox'],
    expectLabels: ['UI Kit 25-Widget Gallery', 'Primary', 'Dialog', 'DARK'],
  },
  {
    name: 'gallery-light-webgpu',
    query: 'app=gallery&renderer=webgpu&script=click:44,120',
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: false,
    minA11y: 33,
    expectRoles: ['button', 'switch', 'checkbox'],
    expectLabels: ['LIGHT'],
  },
  {
    name: 'gallery-dark-canvas2d',
    query: 'app=gallery&renderer=canvas2d',
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: true,
    minA11y: 33,
    expectRoles: ['button', 'switch', 'checkbox', 'slider'],
    expectLabels: ['UI Kit 25-Widget Gallery', 'DARK'],
  },
  {
    name: 'gallery-light-canvas2d',
    query: 'app=gallery&renderer=canvas2d&script=click:44,120',
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: false,
    minA11y: 33,
    expectRoles: ['button', 'switch'],
    expectLabels: ['LIGHT'],
  },
  {
    name: 'gallery-dark-auto',
    query: 'app=gallery&renderer=auto',
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: false,
    minA11y: 33,
    expectRoles: ['button', 'tab'],
    expectLabels: ['DARK'],
  },
  {
    name: 'gallery-auto-fallback',
    query: 'app=gallery&renderer=auto',
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: false,
    minA11y: 33,
    expectRoles: ['button', 'tab'],
    expectLabels: ['DARK'],
  },
  {
    name: 'modal-glass-webgpu',
    query: 'app=gallery&renderer=webgpu&script=click:128,92',
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: false,
    minA11y: 36,
    expectRoles: ['dialog', 'button'],
    expectLabels: ['Gallery Modal', 'OK', 'Cancel'],
    expectGlass: 1,
  },
  {
    name: 'kit2-dark-webgpu',
    query: `app=gallery&renderer=webgpu&script=${encodeURIComponent(KIT2_INTERACT)}`,
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: true,
    minA11y: 40,
    expectRoles: ['table', 'columnheader', 'row', 'tree', 'treeitem', 'combobox', 'listbox', 'option'],
    expectLabels: ['UI Kit 2.0 Workspace', 'Widget', 'table.ultra', 'WebGPU Metal', 'WebGL2 Texture'],
    expectGlass: 0,
  },
  {
    name: 'kit2-light-webgpu',
    query: `app=gallery&renderer=webgpu&script=${encodeURIComponent(KIT2_LIGHT_INTERACT)}`,
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: false,
    minA11y: 40,
    expectRoles: ['table', 'tree', 'combobox', 'listbox', 'option'],
    expectLabels: ['LIGHT', 'table.ultra', 'WebGPU Metal'],
    expectGlass: 0,
  },
  {
    name: 'kit2-dark-canvas2d',
    query: `app=gallery&renderer=canvas2d&script=${encodeURIComponent(KIT2_INTERACT)}`,
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: false,
    minA11y: 40,
    expectRoles: ['table', 'tree', 'combobox', 'listbox', 'option'],
    expectLabels: ['DARK', 'table.ultra', 'WebGPU Metal'],
  },
  {
    name: 'kit2-light-canvas2d',
    query: `app=gallery&renderer=canvas2d&script=${encodeURIComponent(KIT2_LIGHT_INTERACT)}`,
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: false,
    minA11y: 40,
    expectRoles: ['table', 'tree', 'combobox', 'listbox', 'option'],
    expectLabels: ['LIGHT', 'table.ultra', 'WebGPU Metal'],
  },
  {
    name: 'kit2-palette-glass-dark-webgpu',
    query: `app=gallery&renderer=webgpu&script=${encodeURIComponent(KIT2_PALETTE_DARK)}`,
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: true,
    minA11y: 44,
    expectRoles: ['table', 'tree', 'dialog', 'listbox', 'option'],
    expectLabels: ['Command Palette', 'Toggle Dark/Light Theme', 'Sort Data Table'],
    expectGlass: 1,
  },
  {
    name: 'kit2-palette-glass-light-webgpu',
    query: `app=gallery&renderer=webgpu&script=${encodeURIComponent(KIT2_PALETTE_LIGHT)}`,
    flags: 'webgpu',
    expectRenderer: 'WebGPU',
    dprs: [2],
    measure: false,
    minA11y: 44,
    expectRoles: ['dialog', 'listbox', 'option'],
    expectLabels: ['LIGHT', 'Command Palette', 'Toggle Dark/Light Theme'],
    expectGlass: 1,
  },
  {
    name: 'kit2-palette-dark-canvas2d',
    query: `app=gallery&renderer=canvas2d&script=${encodeURIComponent(KIT2_PALETTE_DARK)}`,
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: false,
    minA11y: 44,
    expectRoles: ['dialog', 'listbox', 'option'],
    expectLabels: ['DARK', 'Command Palette'],
  },
  {
    name: 'kit2-palette-light-canvas2d',
    query: `app=gallery&renderer=canvas2d&script=${encodeURIComponent(KIT2_PALETTE_LIGHT)}`,
    flags: 'cpu',
    expectRenderer: 'Canvas 2D',
    dprs: [2],
    measure: false,
    minA11y: 44,
    expectRoles: ['dialog', 'listbox', 'option'],
    expectLabels: ['LIGHT', 'Command Palette'],
  },
];

function startServer(wasmDir) {
  return new Promise((resolve, reject) => {
    const srv = http.createServer((req, res) => {
      const urlPath = decodeURIComponent((req.url || '/').split('?')[0]);
      const rel = urlPath === '/' ? 'index.html' : urlPath.replace(/^\/+/, '');
      if (rel === 'favicon.ico') {
        res.writeHead(204);
        res.end();
        return;
      }
      if (rel.includes('..')) {
        res.writeHead(403);
        res.end('Forbidden');
        return;
      }
      const primary = rel.endsWith('.wasm') ? path.join(wasmDir, rel) : path.join(UI_WEB_DIR, rel);
      const fallback = path.join(UI_WEB_DIR, rel);
      const target = fs.existsSync(primary) ? primary : fallback;
      if (!fs.existsSync(target) || fs.statSync(target).isDirectory()) {
        res.writeHead(404);
        res.end('Not Found');
        return;
      }
      const ext = path.extname(target);
      res.writeHead(200, { 'Content-Type': MIME[ext] || 'application/octet-stream' });
      fs.createReadStream(target).pipe(res);
    });
    srv.on('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      resolve({ server: srv, port: addr.port });
    });
  });
}

async function openCdpSession(chromeBin, flags) {
  const port = 19100 + Math.floor(Math.random() * 800);
  const udir = fs.mkdtempSync(path.join(os.tmpdir(), 'ultra-e2e-prof-'));
  const proc = spawn(chromeBin, [
    '--headless=new',
    '--no-sandbox',
    '--no-proxy-server',
    `--remote-debugging-port=${port}`,
    `--user-data-dir=${udir}`,
    '--window-size=720,620',
    ...flags,
    'about:blank',
  ], { stdio: 'ignore' });

  let wsUrl = null;
  for (let i = 0; i < 60; i++) {
    await new Promise((r) => setTimeout(r, 120));
    try {
      const list = await new Promise((res, rej) => {
        http.get(`http://127.0.0.1:${port}/json`, (resp) => {
          let d = '';
          resp.on('data', (c) => d += c);
          resp.on('end', () => res(JSON.parse(d)));
        }).on('error', rej);
      });
      const page = list.find((t) => t.type === 'page');
      if (page) { wsUrl = page.webSocketDebuggerUrl; break; }
    } catch {}
  }
  if (!wsUrl) {
    proc.kill('SIGKILL');
    fs.rmSync(udir, { recursive: true, force: true });
    throw new Error('Headless Chrome CDP failed to start');
  }

  const ws = new WebSocket(wsUrl);
  await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
  let id = 1;
  const pending = new Map();
  let consoleIssues = [];

  ws.onmessage = (ev) => {
    const m = JSON.parse(ev.data);
    if (m.method === 'Runtime.consoleAPICalled') {
      const t = m.params.type;
      if (t === 'error' || t === 'warning') {
        const txt = m.params.args.map((a) => a.value ?? a.description ?? '').join(' ');
        // Allow intentional fallback notice only when testing ?renderer=auto fallback
        consoleIssues.push(`console.${t}: ${txt}`);
      }
    } else if (m.method === 'Runtime.exceptionThrown') {
      consoleIssues.push(`exception: ${m.params.exceptionDetails?.text || 'unknown'}`);
    } else if (m.method === 'Log.entryAdded') {
      const e = m.params.entry;
      if (e.level === 'error' || e.level === 'warning') {
        consoleIssues.push(`log.${e.level}: ${e.text}`);
      }
    }
    if (m.id && pending.has(m.id)) {
      const { res, rej } = pending.get(m.id);
      pending.delete(m.id);
      if (m.error) rej(new Error(m.error.message));
      else res(m.result);
    }
  };

  const send = (method, params = {}) => new Promise((res, rej) => {
    const mid = id++;
    pending.set(mid, { res, rej });
    ws.send(JSON.stringify({ id: mid, method, params }));
  });

  await send('Page.enable');
  await send('Runtime.enable');
  await send('Log.enable');

  return {
    send,
    clearIssues() { consoleIssues = []; },
    getIssues() { return [...consoleIssues]; },
    close() {
      try { ws.close(); } catch {}
      try { proc.kill('SIGKILL'); } catch {}
      try { fs.rmSync(udir, { recursive: true, force: true, maxRetries: 5, retryDelay: 50 }); } catch {}
    },
  };
}

function pngHasNonBlankPixels(buf) {
  // Quick sanity: PNG signature + reasonable compressed size (> 2 KB for a 640x460 UI canvas;
  // an all-black 1280x920 PNG compresses to ~1.5 KB or less).
  if (buf.length < 8) return false;
  return buf[0] === 137 && buf[1] === 80 && buf[2] === 78 && buf[3] === 71 && buf.length > 4000;
}

async function runScenario(cdp, baseUrl, sc, opts) {
  const results = [];
  const hasScript = sc.query.includes('script=');

  for (const dpr of sc.dprs) {
    cdp.clearIssues();
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: 720,
      height: 620,
      deviceScaleFactor: dpr,
      mobile: false,
    });

    const url = `${baseUrl}/index.html?${sc.query}`;
    const tNav = performance.now();
    await cdp.send('Page.navigate', { url });

    // Wait for __ultraUiReady (and __ultraUiScriptDone when script= is set)
    let ready = false;
    for (let i = 0; i < 80; i++) {
      await new Promise((r) => setTimeout(r, 100));
      const r = await cdp.send('Runtime.evaluate', {
        expression: `Boolean(window.__ultraUiReady && (!${hasScript} || window.__ultraUiScriptDone))`,
        returnByValue: true,
      });
      if (r.result?.value === true) { ready = true; break; }
    }
    const navReadyMs = +(performance.now() - tNav).toFixed(1);
    if (!ready) throw new Error(`[${sc.name} dpr=${dpr}] Timed out waiting for __ultraUiReady`);

    await new Promise((r) => setTimeout(r, 150));

    // Read UI state + ARIA tree + glass count
    const evalRes = await cdp.send('Runtime.evaluate', {
      expression: `JSON.stringify({
        state: window.__ultraUiState || null,
        status: document.getElementById('ultra-status')?.textContent || '',
        rect: document.getElementById('ultra-canvas')?.getBoundingClientRect()?.toJSON() || null,
        canvasW: document.getElementById('ultra-canvas')?.width || 0,
        canvasH: document.getElementById('ultra-canvas')?.height || 0,
        a11y: Array.from(document.querySelectorAll('#ultra-a11y > *')).map((el) => ({
          role: el.getAttribute('role') || el.tagName.toLowerCase(),
          label: el.getAttribute('aria-label') || '',
          val: el.getAttribute('aria-valuetext') || el.value || '',
          selected: el.getAttribute('aria-selected') === 'true',
          expanded: el.getAttribute('aria-expanded') === 'true',
        })),
      })`,
      returnByValue: true,
    });
    const snap = JSON.parse(evalRes.result.value);

    // Optional steady-state + idle rAF measurement
    let perf = null;
    if (sc.measure && dpr === sc.dprs[sc.dprs.length - 1]) {
      const mRes = await cdp.send('Runtime.evaluate', {
        expression: `(async () => JSON.stringify(await window.__ultraUiMeasure({ frames: ${opts.frames}, idleMs: ${opts.idleMs} })))()`,
        awaitPromise: true,
        returnByValue: true,
      });
      perf = JSON.parse(mRes.result.value);
    }

    // Capture canvas screenshot
    let shotPath = null;
    let shotBytes = 0;
    if (snap.rect) {
      const shot = await cdp.send('Page.captureScreenshot', {
        format: 'png',
        clip: {
          x: snap.rect.x,
          y: snap.rect.y,
          width: snap.rect.width,
          height: snap.rect.height,
          scale: 1,
        },
      });
      const buf = Buffer.from(shot.data, 'base64');
      shotBytes = buf.length;
      if (!pngHasNonBlankPixels(buf)) {
        throw new Error(`[${sc.name} dpr=${dpr}] Captured canvas PNG appears blank (${buf.length} bytes)`);
      }
      if (opts.outDir) {
        fs.mkdirSync(opts.outDir, { recursive: true });
        shotPath = path.join(opts.outDir, `${sc.name}_dpr${dpr}.png`);
        fs.writeFileSync(shotPath, buf);
      }
    }

    // Assertions
    const failures = [];
    const issues = cdp.getIssues().filter((msg) => {
      // Allow expected GPU unavailable warning only on deliberate --disable-gpu fallback test
      if (sc.flags === 'cpu' && /WebGPU|GPU|adapter/i.test(msg)) return false;
      return true;
    });
    if (issues.length > 0) failures.push(`console issues: ${issues.join(' | ')}`);
    if (!snap.state) failures.push('missing window.__ultraUiState');
    else if (snap.state.renderer !== sc.expectRenderer) {
      failures.push(`renderer=${snap.state.renderer}, expected=${sc.expectRenderer}`);
    }
    if (snap.a11y.length < sc.minA11y) {
      failures.push(`a11y count=${snap.a11y.length}, expected >= ${sc.minA11y}`);
    }
    const roles = new Set(snap.a11y.map((n) => n.role));
    for (const r of sc.expectRoles || []) {
      if (!roles.has(r)) failures.push(`missing ARIA role "${r}"`);
    }
    const labels = snap.a11y.map((n) => n.label);
    for (const l of sc.expectLabels || []) {
      if (!labels.some((x) => x.includes(l))) failures.push(`missing ARIA label "${l}"`);
    }
    if (perf) {
      if (perf.idlePresentsDelta !== 0) failures.push(`idlePresentsDelta=${perf.idlePresentsDelta}, expected 0`);
      if (perf.idleStartDamage !== 0) failures.push(`idleStartDamage=${perf.idleStartDamage}, expected 0`);
      if (sc.expectRenderer === 'WebGPU' && (!perf.gpuStats || perf.gpuStats.skippedUploads <= 0)) {
        failures.push(`expected WebGPU skippedUploads > 0, got ${JSON.stringify(perf.gpuStats)}`);
      }
    }

    results.push({
      scenario: sc.name,
      dpr,
      ok: failures.length === 0,
      failures,
      navReadyMs,
      renderer: snap.state?.renderer || null,
      gpuProbeMs: snap.state?.gpuProbeMs ?? null,
      canvas: `${snap.canvasW}x${snap.canvasH}`,
      a11yCount: snap.a11y.length,
      perf: perf ? {
        frames: perf.frames,
        wasmMedianMs: perf.wasmMedianMs,
        totalMedianMs: perf.totalMedianMs,
        idlePresentsDelta: perf.idlePresentsDelta,
        idleRafCpuUs: perf.idleRafCpuUs,
        skippedUploads: perf.gpuStats?.skippedUploads ?? null,
      } : null,
      shotBytes,
      shotPath,
    });
  }
  return results;
}

async function main() {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.list) {
    for (const s of SCENARIOS) console.log(`${s.name}\t[${s.flags}]\t?${s.query}`);
    return;
  }

  let wasmDir = opts.wasmDir;
  let tmpWasmDir = null;
  if (opts.ultrac) {
    tmpWasmDir = fs.mkdtempSync(path.join(os.tmpdir(), 'ultra-e2e-wasm-'));
    const libDir = path.join(REPO_ROOT, 'lib');
    execFileSync(opts.ultrac, ['build', '--target', 'wasm', path.join(UI_WEB_DIR, 'gallery.ultra'), '--lib-dir', libDir, '-o', path.join(tmpWasmDir, 'gallery.wasm')], { stdio: 'inherit' });
    execFileSync(opts.ultrac, ['build', '--target', 'wasm', path.join(UI_WEB_DIR, 'main.ultra'), '--lib-dir', libDir, '-o', path.join(tmpWasmDir, 'ui_web.wasm')], { stdio: 'inherit' });
    wasmDir = tmpWasmDir;
  }
  if (!fs.existsSync(path.join(wasmDir, 'gallery.wasm'))) {
    throw new Error(`Missing ${path.join(wasmDir, 'gallery.wasm')}. Pass --wasm-dir <dir> or --ultrac <path>.`);
  }

  const chromeBin = detectChrome(opts.chrome);
  const selected = opts.scenario === 'all'
    ? SCENARIOS
    : SCENARIOS.filter((s) => opts.scenario.split(',').includes(s.name));
  if (selected.length === 0) throw new Error(`No matching scenarios for "${opts.scenario}"`);

  const { server, port } = await startServer(wasmDir);
  const baseUrl = `http://127.0.0.1:${port}`;
  const allResults = [];

  try {
    // Group by Chrome flag profile to minimize cold launches while keeping GPU vs CPU strictly isolated
    const gpuScenarios = selected.filter((s) => s.flags === 'webgpu');
    const cpuScenarios = selected.filter((s) => s.flags === 'cpu');

    if (gpuScenarios.length > 0) {
      const cdp = await openCdpSession(chromeBin, webgpuChromeFlags());
      try {
        for (const sc of gpuScenarios) {
          allResults.push(...(await runScenario(cdp, baseUrl, sc, opts)));
        }
      } finally {
        cdp.close();
      }
    }
    if (cpuScenarios.length > 0) {
      const cdp = await openCdpSession(chromeBin, ['--disable-gpu']);
      try {
        for (const sc of cpuScenarios) {
          allResults.push(...(await runScenario(cdp, baseUrl, sc, opts)));
        }
      } finally {
        cdp.close();
      }
    }
  } finally {
    server.close();
    if (tmpWasmDir) fs.rmSync(tmpWasmDir, { recursive: true, force: true });
  }

  const passed = allResults.filter((r) => r.ok).length;
  const failed = allResults.length - passed;

  if (opts.json) {
    console.log(JSON.stringify({ chromeBin, platform: process.platform, passed, failed, total: allResults.length, results: allResults }, null, 2));
  } else {
    console.log(`Web E2E Summary (${process.platform}, ${passed}/${allResults.length} passed):`);
    for (const r of allResults) {
      const p = r.perf
        ? `wasm=${r.perf.wasmMedianMs}ms submit=${r.perf.totalMedianMs}ms idle=${r.perf.idlePresentsDelta} idle_raf=${r.perf.idleRafCpuUs}us skips=${r.perf.skippedUploads}`
        : `probe=${r.gpuProbeMs}ms`;
      const mark = r.ok ? 'PASS' : 'FAIL';
      console.log(`  [${mark}] ${r.scenario} (dpr=${r.dpr}) ${r.renderer} ${r.canvas} a11y=${r.a11yCount} ${p}`);
      for (const f of r.failures) console.log(`         -> ${f}`);
    }
  }

  if (failed > 0) process.exit(1);
}

main().catch((err) => {
  console.error(err?.stack || String(err));
  process.exit(1);
});
