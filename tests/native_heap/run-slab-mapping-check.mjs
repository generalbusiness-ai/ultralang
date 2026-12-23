// Independent macOS ARM64 OS oracle, never a compiler or compiler subprocess.
// Usage: node run-slab-mapping-check.mjs ABS_BINARY ABS_SB ABS_NEW_OUT LABEL COMPILER_SHA
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { spawn, execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { isAbsolute, join } from 'node:path';
import { createInterface } from 'node:readline';

function inputs(args) {
  assert.equal(args.length, 5, 'expected binary, profile, new output, label, compiler SHA');
  const [binary, profile, out, label, compilerSourceHead] = args;
  for (const path of [binary, profile, out]) assert(isAbsolute(path), 'paths must be absolute');
  assert(/^[a-zA-Z0-9][a-zA-Z0-9._-]*$/.test(label), 'invalid run label');
  assert(/^[0-9a-f]{40}$/.test(compilerSourceHead), 'expected full compiler source commit');
  assert.equal(process.platform, 'darwin', 'this adapter requires macOS Seatbelt');
  assert.equal(process.arch, 'arm64', 'native ARM64 only; no foreign/emulated execution');
  assert(statSync(binary).isFile() && statSync(binary).size <= 16 * 1024 * 1024);
  assert(statSync(profile).isFile() && statSync(profile).size <= 65536);
  const binaryBytes = readFileSync(binary);
  assert(binaryBytes.length >= 32);
  assert.equal(binaryBytes.readUInt32LE(0), 0xfeedfacf, 'expected 64-bit Mach-O');
  assert.equal(binaryBytes.readUInt32LE(4), 0x0100000c, 'expected ARM64 Mach-O');
  return { binary, profile, out, label, compilerSourceHead, binaryBytes,
    profileBytes: readFileSync(profile) };
}

const run = inputs(process.argv.slice(2));
mkdirSync(run.out); // Never overwrite another run, including a failed run.
const sha256 = bytes => createHash('sha256').update(bytes).digest('hex');
const result = {
  schemaVersion: 1, generatedAt: new Date().toISOString(), label: run.label,
  compilerSourceHead: run.compilerSourceHead, host: 'macos-arm64', node: process.version,
  binary: { path: run.binary, sizeBytes: run.binaryBytes.length, sha256: sha256(run.binaryBytes) },
  profile: { path: run.profile, sha256: sha256(run.profileBytes) },
  configuration: { warmupCalls: 1, measuredCalls: 6, payloadBytes: 67108864,
    payloadsPerCall: 2, cpuLimitSeconds: 15, wallLimitSeconds: 15, logLimitBytes: 65536 },
  method: 'Own process ps VSZ in KiB at stdin barriers; exact zero net growth after warmup. Not RSS, throughput, or a universal lifetime bound.',
  samples: [], passed: false,
};
writeFileSync(join(run.out, 'confinement.sb'), run.profileBytes, { flag: 'wx' });
function receipt() {
  writeFileSync(join(run.out, 'progress.json'), JSON.stringify(result, null, 2));
}
receipt();

// Positional paths are quoted; no caller-supplied shell source is evaluated.
const argv = ['/bin/sh', '-c',
  'ulimit -t 15; exec /usr/bin/env -i PATH= /usr/bin/sandbox-exec -f "$1" "$2"',
  'native-slab-oracle', run.profile, run.binary];
result.launchArgv = argv;
const child = spawn(argv[0], argv.slice(1), { env: { PATH: '' }, stdio: ['pipe', 'pipe', 'pipe'] });
const stdout = [];
const stderr = [];
let logBytes = 0;
let launchError;
child.on('error', error => { launchError = error; });
child.stdin.on('error', error => { launchError ??= error; });
for (const [stream, chunks] of [[child.stdout, stdout], [child.stderr, stderr]]) {
  stream.on('data', chunk => {
    logBytes += chunk.length;
    if (logBytes <= result.configuration.logLimitBytes) chunks.push(chunk);
    else {
      result.logsTruncated = true;
      child.kill('SIGKILL');
    }
  });
}
const exited = new Promise(resolve => child.once('close', (code, signal) => resolve({ code, signal })));
const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
const timer = setTimeout(() => child.kill('SIGKILL'), 15000);

async function barrier(expected) {
  const line = await lines.next();
  assert(!line.done && line.value === expected, `expected fixture barrier ${expected}`);
}
function sample(phase) {
  const argv = ['/bin/ps', '-o', 'vsz=', '-p', String(child.pid)];
  const raw = execFileSync(argv[0], argv.slice(1), { env: { PATH: '' }, timeout: 2000 }).toString();
  const value = raw.trim();
  assert(/^\d+$/.test(value), 'invalid ps VSZ value');
  const virtualKiB = Number(value);
  assert(Number.isSafeInteger(virtualKiB) && virtualKiB > 0);
  result.samples.push({ phase, argv, raw, virtualKiB, observedAt: new Date().toISOString() });
  receipt();
  return virtualKiB;
}

try {
  await barrier('ready');
  const before = sample('before');
  child.stdin.write('1');
  await barrier('returned');
  const after = sample('after');
  result.netVirtualKiB = after - before;
  child.stdin.end('1');
  result.exit = await exited;
  if (launchError) throw launchError;
  assert.equal(result.exit.code, 0, 'fixture scalar, cursor, zeroing or live-handle check failed');
  assert.equal(Buffer.concat(stdout).toString(), 'ready\nreturned\ndone\n');
  assert.equal(Buffer.concat(stderr).length, 0, 'unexpected fixture/confinement diagnostics');
  assert.equal(result.netVirtualKiB, 0, 'call-local overflow mappings remained live');
  result.passed = true;
} catch (error) {
  result.error = error.stack;
  process.exitCode = 1;
} finally {
  if (child.exitCode === null && child.signalCode === null) child.kill('SIGKILL');
  result.exit ??= await exited;
  clearTimeout(timer);
  writeFileSync(join(run.out, 'stdout.log'), Buffer.concat(stdout), { flag: 'wx' });
  writeFileSync(join(run.out, 'stderr.log'), Buffer.concat(stderr), { flag: 'wx' });
  writeFileSync(join(run.out, 'results.json'), JSON.stringify(result, null, 2), { flag: 'wx' });
  console.log(JSON.stringify({ label: run.label, passed: result.passed,
    netVirtualKiB: result.netVirtualKiB, exit: result.exit }));
}
