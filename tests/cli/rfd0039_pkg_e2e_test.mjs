#!/usr/bin/env node
// End-to-end CLI tests for RFD0039 package manager commands against a local loopback mock HTTP proxy.
// Tests:
//   - Cold-cache `ultra run hello.ultra` fails closed (exit 4) with `ultra setup` hint
//   - `ultra setup --no-std` (exit 0), `ultra setup --offline` on empty cache (exit 4)
//   - `ultra setup --proxy http://127.0.0.1:<port>/pkg --cache-dir <dir>` (cold vs warm timing)
//   - Warm-cache offline `ultra run hello.ultra --cache-dir <dir>` (exit 0)
//   - Tampered cached `std` -> `ultra run` & `ultra mod verify` exit 5; `--archive` restores it
//   - `ultra mod init`, `ultra get <mod>@<ver>` (with MVS transitive dep), offline `ultra run`
//   - `ultra get <mod>` (@latest), `ultra get <script.ultra>` (inline @ver)
//   - Corrupted proxy tarball (mismatched h1/sha256) -> exit 5, cache stays clean
//   - `ultra mod verify` (ok=0, tampered=5), `ultra mod vendor` + `--vendor` offline run
//   - `ultra mod download --frozen` (ok=0, drift=5), `ultra mod tidy`, `ultra mod graph`, `ultra mod cache-gc`
import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import zlib from 'node:zlib';

const ultraBin = process.argv[2] || process.env.ULTRA_BIN;
assert.ok(ultraBin, 'usage: node tests/cli/rfd0039_pkg_e2e_test.mjs <path-to-ultra-binary>');

// Go sumdb / RFD0039 compatible h1: dirhash over a `{ relPath: Buffer|string }` map.
function computeDirhashH1(filesMap) {
  const names = Object.keys(filesMap).sort();
  let summary = '';
  for (const name of names) {
    const data = Buffer.isBuffer(filesMap[name]) ? filesMap[name] : Buffer.from(filesMap[name], 'utf8');
    const fileHash = crypto.createHash('sha256').update(data).digest('hex');
    summary += `${fileHash}  ${name}\n`;
  }
  const digest = crypto.createHash('sha256').update(summary, 'utf8').digest();
  return {
    h1: `h1:${digest.toString('base64')}`,
    hex: digest.toString('hex'),
  };
}

// Build a POSIX USTAR `.tar.gz` archive with optional top-level wrapper directory.
function buildTarGz(filesMap, wrapperDir = '') {
  const blocks = [];
  const names = Object.keys(filesMap).sort();
  for (const rel of names) {
    const fullName = wrapperDir ? `${wrapperDir}/${rel}` : rel;
    const data = Buffer.isBuffer(filesMap[rel]) ? filesMap[rel] : Buffer.from(filesMap[rel], 'utf8');
    const hdr = Buffer.alloc(512, 0);
    hdr.write(fullName, 0, Math.min(100, Buffer.byteLength(fullName)), 'utf8');
    hdr.write('0000644\0', 100, 8, 'ascii');
    hdr.write('0000000\0', 108, 8, 'ascii');
    hdr.write('0000000\0', 116, 8, 'ascii');
    hdr.write(data.length.toString(8).padStart(11, '0') + '\0', 124, 12, 'ascii');
    hdr.write('00000000000\0', 136, 12, 'ascii');
    hdr.fill(0x20, 148, 156); // checksum field spaces
    hdr[156] = 0x30; // '0' regular file
    hdr.write('ustar\0', 257, 6, 'ascii');
    hdr.write('00', 263, 2, 'ascii');
    let csum = 0;
    for (let i = 0; i < 512; i++) csum += hdr[i];
    hdr.write(csum.toString(8).padStart(6, '0') + '\0 ', 148, 8, 'ascii');
    blocks.push(hdr);
    if (data.length > 0) {
      blocks.push(data);
      const rem = data.length % 512;
      if (rem !== 0) blocks.push(Buffer.alloc(512 - rem, 0));
    }
  }
  blocks.push(Buffer.alloc(1024, 0)); // two zero end-of-archive blocks
  return zlib.gzipSync(Buffer.concat(blocks));
}

function runUltra(args, opts = {}) {
  return new Promise((resolve, reject) => {
    const t0 = performance.now();
    const child = spawn(ultraBin, args, {
      cwd: opts.cwd,
      env: {
        PATH: process.env.PATH || '/usr/bin:/bin',
        HOME: opts.home || process.env.HOME || os.tmpdir(),
      },
    });
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (c) => { stdout += c.toString('utf8'); });
    child.stderr.on('data', (c) => { stderr += c.toString('utf8'); });
    child.on('error', reject);
    child.on('close', (status) => {
      resolve({ status, stdout, stderr, ms: performance.now() - t0 });
    });
  });
}

// Package fixtures
const stdFiles = {
  'std/math.ultra': 'fn abs_i64 (x) -> i64 effects(pure)\n  if x < 0 then 0 - x else x end\nend\n',
  'std/lib.ultra': 'use std/math\n',
};
const stdHash = computeDirhashH1(stdFiles);
const stdTgz = buildTarGz(stdFiles, 'ultra-std-v0.89');
const stdSha = crypto.createHash('sha256').update(stdTgz).digest('hex');

const fmtFiles = {
  'ultra.json': JSON.stringify({ name: 'github.com/acme/fmt', version: '1.2.0' }) + '\n',
  'lib.ultra': 'fn fmt_mul (x) -> i64 effects(pure)\n  x * 10\nend\n',
};
const fmtHash = computeDirhashH1(fmtFiles);
const fmtTgz = buildTarGz(fmtFiles, 'acme-fmt-v1.2.0');
const fmtSha = crypto.createHash('sha256').update(fmtTgz).digest('hex');

const greetFiles = {
  'ultra.json': JSON.stringify({
    name: 'github.com/acme/greet',
    version: '1.0.0',
    requires: { 'github.com/acme/fmt': 'v1.2.0' },
  }) + '\n',
  'lib.ultra': 'use github.com/acme/fmt\nfn greet_num (x) -> i64 effects(pure)\n  fmt_mul x + 2\nend\n',
};
const greetHash = computeDirhashH1(greetFiles);
const greetTgz = buildTarGz(greetFiles, 'acme-greet-v1.0.0');
const greetSha = crypto.createHash('sha256').update(greetTgz).digest('hex');

const evilFiles = {
  'ultra.json': JSON.stringify({ name: 'github.com/acme/tampered', version: '1.0.0' }) + '\n',
  'lib.ultra': 'fn x () -> i64 effects(pure)\n  1\nend\n',
};
const evilTgz = buildTarGz(evilFiles, 'evil-v1.0.0');

const routes = new Map([
  ['/pkg/std/@v/v0.89.info', { type: 'application/json', body: Buffer.from(JSON.stringify({ version: 'v0.89', h1: stdHash.h1, tar_sha256: stdSha })) }],
  ['/pkg/std/@v/v0.89.tar.gz', { type: 'application/gzip', body: stdTgz }],
  ['/pkg/github.com/acme/fmt/@v/v1.2.0.info', { type: 'application/json', body: Buffer.from(JSON.stringify({ version: 'v1.2.0', h1: fmtHash.h1, tar_sha256: fmtSha })) }],
  ['/pkg/github.com/acme/fmt/@v/v1.2.0.tar.gz', { type: 'application/gzip', body: fmtTgz }],
  ['/pkg/github.com/acme/greet/@latest', { type: 'application/json', body: Buffer.from(JSON.stringify({ version: 'v1.0.0' })) }],
  ['/pkg/github.com/acme/greet/@v/list', { type: 'text/plain', body: Buffer.from('v0.9.0\nv1.0.0\n') }],
  ['/pkg/github.com/acme/greet/@v/v1.0.0.info', { type: 'application/json', body: Buffer.from(JSON.stringify({ version: 'v1.0.0', h1: greetHash.h1, tar_sha256: greetSha })) }],
  ['/pkg/github.com/acme/greet/@v/v1.0.0.tar.gz', { type: 'application/gzip', body: greetTgz }],
  // Corrupted integrity route (wrong h1 in .info)
  ['/pkg/github.com/acme/tampered/@v/v1.0.0.info', { type: 'application/json', body: Buffer.from(JSON.stringify({ version: 'v1.0.0', h1: 'h1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=', tar_sha256: '0'.repeat(64) })) }],
  ['/pkg/github.com/acme/tampered/@v/v1.0.0.tar.gz', { type: 'application/gzip', body: evilTgz }],
]);

let requestCount = 0;
const server = http.createServer((req, res) => {
  requestCount++;
  const entry = routes.get(req.url);
  if (!entry) {
    res.writeHead(404, { 'Content-Type': 'text/plain', 'Connection': 'close' });
    res.end('not found');
    return;
  }
  res.writeHead(200, {
    'Content-Type': entry.type,
    'Content-Length': String(entry.body.length),
    'Connection': 'close',
  });
  res.end(entry.body);
});

await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const { port } = server.address();
const proxyUrl = `http://127.0.0.1:${port}/pkg`;

const tmpRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'ultra-rfd0039-e2e-'));
const cacheDir = path.join(tmpRoot, 'cache');
const appDir = path.join(tmpRoot, 'app');
const helloDir = path.join(tmpRoot, 'hello');
fs.mkdirSync(appDir, { recursive: true });
fs.mkdirSync(helloDir, { recursive: true });

try {
  // 1. Cold-cache `ultra run hello.ultra` fails closed with exit 4 + `ultra setup` hint
  const helloPath = path.join(helloDir, 'hello.ultra');
  fs.writeFileSync(helloPath, 'use std/math\nfn main () effects(read,write,alloc,io)\n  println (abs_i64 (-42))\nend\n');
  const coldRun = await runUltra(['run', helloPath, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(coldRun.status, 4, `expected exit 4 on cold std cache, got ${coldRun.status}: ${coldRun.stderr}`);
  assert.match(coldRun.stderr, /ultra setup/, `expected 'ultra setup' hint in stderr: ${coldRun.stderr}`);
  assert.equal(requestCount, 0, 'ultra run must make zero network requests');

  // 2. `ultra setup --no-std` and `ultra setup --offline`
  const noStd = await runUltra(['setup', '--no-std', '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(noStd.status, 0, `setup --no-std failed: ${noStd.stderr}`);
  const offSetup = await runUltra(['setup', '--offline', '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(offSetup.status, 4, `setup --offline on empty cache must exit 4, got ${offSetup.status}`);

  // 3. `ultra setup` cold fetch vs warm cache hit
  const setupCold = await runUltra(['setup', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(setupCold.status, 0, `setup cold failed: ${setupCold.stderr}`);
  assert.match(setupCold.stdout, new RegExp(stdHash.h1.replace(/[+/=]/g, '\\$&')));
  const reqAfterColdSetup = requestCount;
  assert.ok(reqAfterColdSetup >= 1, 'cold setup should hit mock proxy');

  const setupWarm = await runUltra(['setup', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(setupWarm.status, 0, `setup warm failed: ${setupWarm.stderr}`);
  assert.equal(requestCount, reqAfterColdSetup, 'warm setup must not hit network');

  // 4. Warm-cache offline `ultra run hello.ultra` succeeds with zero network
  const warmRun = await runUltra(['run', helloPath, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(warmRun.status, 0, `warm run failed: ${warmRun.stderr}`);
  assert.equal(warmRun.stdout.trim(), '42');
  assert.equal(requestCount, reqAfterColdSetup, 'warm ultra run must make zero network requests');

  // 5. Tamper cached std -> `ultra run` & `ultra mod verify` exit 5; `--archive` restores
  const cachedMath = path.join(cacheDir, 'src', 'h1', stdHash.hex, 'std', 'math.ultra');
  fs.writeFileSync(cachedMath, 'fn abs_i64 (x) -> i64 effects(pure)\n  999\nend\n');
  const tamperRun = await runUltra(['run', helloPath, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(tamperRun.status, 5, `tampered cached std must exit 5, got ${tamperRun.status}: ${tamperRun.stderr}`);
  const tamperVerify = await runUltra(['mod', 'verify', '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(tamperVerify.status, 5, `mod verify on tampered std must exit 5, got ${tamperVerify.status}`);

  // Restore clean std via air-gapped `--archive`
  fs.rmSync(path.join(cacheDir, 'src', 'h1', stdHash.hex), { recursive: true, force: true });
  const archivePath = path.join(tmpRoot, 'ultra-std-v0.89.tar.gz');
  fs.writeFileSync(archivePath, stdTgz);
  const archSetup = await runUltra(['setup', '--archive', archivePath, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(archSetup.status, 0, `setup --archive failed: ${archSetup.stderr}`);
  const afterRestore = await runUltra(['run', helloPath, '--cache-dir', cacheDir], { cwd: helloDir });
  assert.equal(afterRestore.status, 0, `run after --archive restore failed: ${afterRestore.stderr}`);
  assert.equal(afterRestore.stdout.trim(), '42');

  // 6. Corrupted proxy response -> exit 5 (integrity mismatch)
  const badGet = await runUltra(['get', 'github.com/acme/tampered@v1.0.0', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(badGet.status, 5, `corrupted tarball must exit 5, got ${badGet.status}: ${badGet.stderr}`);

  // 7. `ultra mod init` + `ultra get github.com/acme/greet` (@latest + MVS transitive fmt@v1.2.0)
  const initRes = await runUltra(['mod', 'init', 'github.com/test/app'], { cwd: appDir });
  assert.equal(initRes.status, 0, `mod init failed: ${initRes.stderr}`);
  assert.ok(fs.existsSync(path.join(appDir, 'ultra.json')));

  const getCold = await runUltra(['get', 'github.com/acme/greet', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(getCold.status, 0, `ultra get failed: ${getCold.stderr}`);
  const lockJson = JSON.parse(fs.readFileSync(path.join(appDir, 'ultra.lock'), 'utf8'));
  assert.equal(lockJson.packages['github.com/acme/greet@v1.0.0'].h1, greetHash.h1);
  assert.equal(lockJson.packages['github.com/acme/fmt@v1.2.0'].h1, fmtHash.h1);

  const reqAfterGet = requestCount;
  const getWarm = await runUltra(['get', 'github.com/acme/greet@v1.0.0', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(getWarm.status, 0, `ultra get warm failed: ${getWarm.stderr}`);
  assert.equal(requestCount, reqAfterGet, 'warm ultra get must hit cache with 0 network requests');

  // 8. Run app importing remote module + transitive dep + std (100% offline!)
  fs.writeFileSync(
    path.join(appDir, 'main.ultra'),
    'use std/math\nuse github.com/acme/greet as g\nfn main () effects(read,write,alloc,io)\n  println (g.greet_num (abs_i64 (-4)))\nend\n'
  );
  const appRun = await runUltra(['run', 'main.ultra', '--frozen', '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(appRun.status, 0, `offline remote app run failed: ${appRun.stderr}`);
  assert.equal(appRun.stdout.trim(), '42');
  assert.equal(requestCount, reqAfterGet, 'ultra run must never touch network');

  // 9. `ultra mod verify` + `ultra mod graph`
  const verOk = await runUltra(['mod', 'verify', '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(verOk.status, 0, `mod verify failed: ${verOk.stderr}`);
  const graphRes = await runUltra(['mod', 'graph', '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(graphRes.status, 0, `mod graph failed: ${graphRes.stderr}`);
  assert.match(graphRes.stdout, /github\.com\/acme\/greet@v1\.0\.0 github\.com\/acme\/fmt@v1\.2\.0/);

  // 10. `ultra mod vendor --include-std` + offline run with `--vendor` against an empty cache!
  const vendorRes = await runUltra(['mod', 'vendor', '--include-std', '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(vendorRes.status, 0, `mod vendor failed: ${vendorRes.stderr}`);
  const emptyCache = path.join(tmpRoot, 'empty-cache');
  const vendorRun = await runUltra(['run', 'main.ultra', '--vendor', '--cache-dir', emptyCache], { cwd: appDir });
  assert.equal(vendorRun.status, 0, `vendored offline run failed: ${vendorRun.stderr}`);
  assert.equal(vendorRun.stdout.trim(), '42');
  const verVendor = await runUltra(['mod', 'verify', '--vendor', '--cache-dir', emptyCache], { cwd: appDir });
  assert.equal(verVendor.status, 0, `mod verify --vendor failed: ${verVendor.stderr}`);
  fs.rmSync(path.join(appDir, 'vendor'), { recursive: true, force: true });

  // 11. `ultra mod download --frozen` into a fresh cache + drift check (exit 5)
  const freshCache = path.join(tmpRoot, 'fresh-cache');
  const dlRes = await runUltra(['mod', 'download', '--frozen', '--proxy', proxyUrl, '--cache-dir', freshCache], { cwd: appDir });
  assert.equal(dlRes.status, 0, `mod download --frozen failed: ${dlRes.stderr}`);
  const origMan = fs.readFileSync(path.join(appDir, 'ultra.json'), 'utf8');
  fs.writeFileSync(path.join(appDir, 'ultra.json'), JSON.stringify({ name: 'github.com/test/app', version: '0.1.0', requires: { 'github.com/acme/greet': 'v9.9.9' } }) + '\n');
  const driftRes = await runUltra(['mod', 'download', '--frozen', '--proxy', proxyUrl, '--cache-dir', freshCache], { cwd: appDir });
  assert.equal(driftRes.status, 5, `mod download --frozen drift must exit 5, got ${driftRes.status}`);
  fs.writeFileSync(path.join(appDir, 'ultra.json'), origMan);

  // 12. `ultra mod tidy` + `ultra mod cache-gc --dry-run` + `ultra mod cache-gc`
  const tidyRes = await runUltra(['mod', 'tidy', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(tidyRes.status, 0, `mod tidy failed: ${tidyRes.stderr}`);
  // A package that only another target imports stays; one that nothing imports goes.
  const appMain = path.join(appDir, 'main.ultra');
  const kept = ['main.ultra', 'ultra.json', 'ultra.lock'].map((name) => [path.join(appDir, name), fs.readFileSync(path.join(appDir, name))]);
  for (const [header, stays] of [['@target(wasm)\nuse github.com/acme/greet as g\n\n@target(wasi)\nuse github.com/acme/greet as g\n\n', true], ['', false]]) {
    fs.writeFileSync(appMain, `${header}fn main () effects(io)\n  println 1\nend\n`);
    const res = await runUltra(['mod', 'tidy', '--proxy', proxyUrl, '--cache-dir', cacheDir], { cwd: appDir });
    assert.equal(res.status, 0, `mod tidy with ${JSON.stringify(header)} failed: ${res.stderr}`);
    assert.equal('github.com/acme/greet' in (JSON.parse(fs.readFileSync(path.join(appDir, 'ultra.json'), 'utf8')).requires || {}), stays);
    assert.equal('github.com/acme/greet@v1.0.0' in JSON.parse(fs.readFileSync(path.join(appDir, 'ultra.lock'), 'utf8')).packages, stays);
  }
  for (const [name, data] of kept) fs.writeFileSync(name, data);
  const gcDry = await runUltra(['mod', 'cache-gc', '--dry-run', '--cache-dir', cacheDir], { cwd: cacheDir });
  assert.equal(gcDry.status, 0, `mod cache-gc --dry-run failed: ${gcDry.stderr}`);
  const gcRun = await runUltra(['mod', 'cache-gc', '--cache-dir', cacheDir], { cwd: appDir });
  assert.equal(gcRun.status, 0, `mod cache-gc failed: ${gcRun.stderr}`);

  // 13. Manifest-free script `ultra get script.ultra` + `ultra run script.ultra`
  const scrDir = path.join(tmpRoot, 'script');
  fs.mkdirSync(scrDir, { recursive: true });
  const scrPath = path.join(scrDir, 'onefile.ultra');
  fs.writeFileSync(scrPath, 'use github.com/acme/fmt@v1.2.0\nfn main () effects(read,write,alloc,io)\n  println (fmt_mul 7)\nend\n');
  const scrGet = await runUltra(['get', scrPath, '--proxy', proxyUrl, '--cache-dir', freshCache], { cwd: scrDir });
  assert.equal(scrGet.status, 0, `ultra get script.ultra failed: ${scrGet.stderr}`);
  const scrRun = await runUltra(['run', scrPath, '--cache-dir', freshCache], { cwd: scrDir });
  assert.equal(scrRun.status, 0, `ultra run script.ultra failed: ${scrRun.stderr}`);
  assert.equal(scrRun.stdout.trim(), '70');

  console.log(JSON.stringify({
    status: 'PASS',
    checks: 13,
    timings_ms: {
      setup_cold_ms: Number(setupCold.ms.toFixed(2)),
      setup_warm_ms: Number(setupWarm.ms.toFixed(2)),
      get_cold_ms: Number(getCold.ms.toFixed(2)),
      get_warm_ms: Number(getWarm.ms.toFixed(2)),
      run_cold_fail_ms: Number(coldRun.ms.toFixed(2)),
      run_warm_std_ms: Number(warmRun.ms.toFixed(2)),
      run_remote_offline_ms: Number(appRun.ms.toFixed(2)),
    },
  }, null, 2));
} finally {
  server.close();
  fs.rmSync(tmpRoot, { recursive: true, force: true });
}
