// Independent execution oracle, not a compiler or part of the bootstrap proof.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync, openSync, closeSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { WASI } from 'node:wasi';

const [wasmPath, wasiPath, out] = process.argv.slice(2);
assert(wasmPath && wasiPath && out, 'usage: node verify-alloc-oom.mjs WASM WASI NEW_OUT');
mkdirSync(out); // Never overwrite another run's evidence.
const page = 65536;

function u32(bytes, cursor) {
  let value = 0;
  for (let shift = 0; shift < 35; shift += 7) {
    assert(cursor.pos < bytes.length, 'truncated ULEB');
    const byte = bytes[cursor.pos++];
    assert(shift !== 28 || byte < 16, 'u32 overflow');
    value += (byte & 127) * 2 ** shift;
    if (byte < 128) return value;
  }
  assert.fail('invalid ULEB');
}

function leb(value) {
  const bytes = [];
  do {
    const byte = value % 128;
    value = Math.floor(value / 128);
    bytes.push(byte | (value ? 128 : 0));
  } while (value);
  return Buffer.from(bytes);
}

// Lower only the declared memory maximum. Code/data/globals remain unchanged.
// Reject unexpected layouts rather than silently testing a different module.
function cappedMemory(path, extraPages) {
  const bytes = readFileSync(path);
  assert(WebAssembly.validate(bytes), 'invalid original module');
  const cursor = { pos: 8 };
  const sections = [bytes.subarray(0, 8)];
  let initialPages;
  while (cursor.pos < bytes.length) {
    const start = cursor.pos;
    const id = bytes[cursor.pos++];
    const size = u32(bytes, cursor);
    const end = cursor.pos + size;
    assert(end <= bytes.length, 'truncated section');
    if (id === 5) {
      assert.equal(initialPages, undefined, 'duplicate memory section');
      const body = bytes.subarray(cursor.pos, end);
      const memory = { pos: 0 };
      assert.equal(u32(body, memory), 1, 'expected exactly one memory');
      assert.equal(u32(body, memory), 1, 'expected bounded wasm32 memory');
      initialPages = u32(body, memory);
      const originalMax = u32(body, memory);
      assert.equal(memory.pos, body.length);
      assert(initialPages > 0 && initialPages + extraPages <= 32, 'test memory bound');
      assert(initialPages + extraPages <= originalMax);
      const replacement = Buffer.concat([
        leb(1), leb(1), leb(initialPages), leb(initialPages + extraPages),
      ]);
      sections.push(Buffer.from([5]), leb(replacement.length), replacement);
    } else {
      sections.push(bytes.subarray(start, end));
    }
    cursor.pos = end;
  }
  assert.notEqual(initialPages, undefined, 'missing memory section');
  const capped = Buffer.concat(sections);
  assert(WebAssembly.validate(capped), 'invalid capped module');
  return { bytes: capped, module: new WebAssembly.Module(capped), initialPages };
}

const fixed = cappedMemory(wasmPath, 0);
const growing = cappedMemory(wasmPath, 1);
const wasiFixed = cappedMemory(wasiPath, 0);
for (const [name, artifact] of [['fixed.wasm', fixed], ['growing.wasm', growing], ['fixed.wasi.wasm', wasiFixed]]) {
  writeFileSync(join(out, name), artifact.bytes, { flag: 'wx' });
}
const instantiate = (artifact = fixed) => new WebAssembly.Instance(artifact.module).exports;
const results = [];
function test(name, run) {
  try {
    run();
    results.push({ name, passed: true });
    console.log(`PASS ${name}`);
  } catch (error) {
    results.push({ name, passed: false, error: error.stack });
    console.error(`FAIL ${name}: ${error.message}`);
  }
}
function traps(run) {
  assert.throws(run, error => error instanceof WebAssembly.RuntimeError && /unreachable/.test(error.message),
    'allocation must trap explicitly (not return zero, exit, or hit an incidental bounds trap)');
}

for (const size of [-(1n << 63n), -1n, 0n, 1n, 7n, 8n, 9n, 64n]) {
  test(`wasm aligned zeroed allocation ${size}`, () => {
    const e = instantiate();
    const p = e.alloc(size);
    const aligned = Number(size <= 0n ? 8n : (size + 7n) & -8n);
    assert(p > 0n && p % 8n === 0n);
    assert(new Uint8Array(e.memory.buffer, Number(p), aligned).every(byte => byte === 0));
    assert.equal(e.alloc(8n), p + BigInt(aligned));
  });
}

test('wasm grows exactly one page and zeroes the complete allocation', () => {
  const e = instantiate(growing);
  const n = growing.initialPages * page;
  const p = e.alloc(BigInt(n));
  assert(p > 0n);
  assert.equal(e.memory.buffer.byteLength, n + page);
  assert(new Uint8Array(e.memory.buffer, Number(p), n).every(byte => byte === 0));
});

test('wasm exact-page fit succeeds; exhaustion repeatedly traps', () => {
  const e = instantiate();
  const p = e.alloc(8n);
  const remaining = BigInt(e.memory.buffer.byteLength) - p - 8n;
  assert.equal(e.alloc(remaining), p + 8n);
  traps(() => e.alloc(8n));
  traps(() => e.alloc(8n));
});

test('wasm failed growth preserves cursor, existing data and the null-page sentinel', () => {
  const e = instantiate();
  const p = e.alloc(8n);
  const sentinel = Buffer.alloc(32, 0xa5); // Below bare-WASM rodata, which begins at 48.
  new Uint8Array(e.memory.buffer).set(sentinel, 0);
  new Uint8Array(e.memory.buffer)[Number(p)] = 93;
  traps(() => e.alloc(BigInt(fixed.initialPages * page)));
  traps(() => e.alloc(BigInt(fixed.initialPages * page)));
  assert.equal(new Uint8Array(e.memory.buffer)[Number(p)], 93);
  assert.deepEqual(Buffer.from(e.memory.buffer, 0, sentinel.length), sentinel);
  assert.equal(e.alloc(8n), p + 8n);
  assert(e.allocate(64n) > 0n, 'next valid exported user invocation must succeed');
  assert.equal(e.memory.buffer.byteLength, fixed.initialPages * page);
});

// Covers signed-i32 alignment, truncation, end-pointer and page-rounding hazards.
const oversized = [0x7ffffff8n, 0x7ffffff9n, 0x7fffffffn, 0x80000000n,
  0xffff0000n, 0xfffffff8n, 0xfffffff9n, 0x100000000n, 0x100000001n, 0x7fffffffffffffffn];
for (const size of oversized) {
  test(`wasm oversized allocation ${size} explicitly traps`, () => traps(() => instantiate().alloc(size)));
}

test('wasm bytes_new propagates allocation failure', () => {
  const e = instantiate();
  traps(() => e.make_bytes(BigInt(fixed.initialPages * page)));
});

test('wasm repeated exported user calls cannot silently return null', () => {
  const e = instantiate();
  let successes = 0;
  let exhausted = false;
  for (let i = 0; i < 16; i++) {
    let p;
    try {
      p = e.allocate(131072n);
    } catch (error) {
      assert(error instanceof WebAssembly.RuntimeError && /unreachable/.test(error.message));
      exhausted = true;
      break;
    }
    assert(p > 0n, 'normal return with null allocation');
    successes++;
  }
  assert(successes > 0 && exhausted, 'expected bounded exhaustion');
  traps(() => e.allocate(131072n));
});

function withWasi(size, run) {
  const output = join(out, `wasi-${size}.stdout`);
  const fd = openSync(output, 'wx');
  try {
    const wasi = new WASI({ version: 'preview1', args: ['alloc-oom', String(size)],
      env: {}, preopens: {}, stdout: fd, stderr: fd, returnOnExit: true });
    const instance = new WebAssembly.Instance(wasiFixed.module, wasi.getImportObject());
    run(() => wasi.start(instance), () => instance.exports._start(), () => readFileSync(output, 'utf8'));
  } finally {
    closeSync(fd);
  }
}

test('wasi successful startup and repeated exported invocation', () => {
  withWasi(64n, (start, again, stdout) => {
    assert.equal(start(), 0);
    again();
    assert.equal(stdout(), 'allocated\nallocated\n');
  });
});
for (const size of [BigInt(wasiFixed.initialPages * page), ...oversized]) {
  test(`wasi allocation ${size} traps before completion, including retry`, () => {
    withWasi(size, (start, again, stdout) => {
      traps(start);
      assert.equal(stdout(), '');
      traps(again);
      assert.equal(stdout(), '');
    });
  });
}

test('wasi valid invocation succeeds on the same instance after allocation traps', () => {
  const largeSize = String(wasiFixed.initialPages * page);
  const output = join(out, 'wasi-recovery.stdout');
  const fd = openSync(output, 'wx');
  try {
    const wasi = new WASI({ version: 'preview1', args: ['alloc-oom', largeSize],
      env: {}, preopens: {}, stdout: fd, stderr: fd, returnOnExit: true });
    const imports = wasi.getImportObject();
    const nativeArgsGet = imports.wasi_snapshot_preview1.args_get;
    let useSmallSize = false;
    // Keep real WASI behavior; change only the selected argv[1] contents after
    // args_get. Equal-width text preserves its actual allocation/layout.
    imports.wasi_snapshot_preview1.args_get = (argv, data) => {
      const rc = nativeArgsGet(argv, data);
      if (rc === 0 && useSmallSize) {
        const memory = instance.exports.memory.buffer;
        const argument = new DataView(memory).getUint32(argv + 4, true);
        const replacement = Buffer.from('64'.padStart(largeSize.length, '0'));
        assert.equal(replacement.length, largeSize.length);
        new Uint8Array(memory).set(replacement, argument);
      }
      return rc;
    };
    const instance = new WebAssembly.Instance(wasiFixed.module, imports);
    traps(() => wasi.start(instance));
    traps(() => instance.exports._start());
    assert.equal(readFileSync(output, 'utf8'), '');
    useSmallSize = true;
    instance.exports._start();
    instance.exports._start();
    assert.equal(readFileSync(output, 'utf8'), 'allocated\nallocated\n');
    assert.equal(instance.exports.memory.buffer.byteLength, wasiFixed.initialPages * page);
  } finally {
    closeSync(fd);
  }
});

writeFileSync(join(out, 'results.json'), JSON.stringify({
  oracle: 'Node WebAssembly and node:wasi preview1', node: process.version,
  originalInputs: { wasmPath, wasiPath },
  memoryBoundPages: { wasm: fixed.initialPages + 1, wasi: wasiFixed.initialPages },
  results,
}, null, 2), { flag: 'wx' });
console.log(`${results.filter(r => r.passed).length}/${results.length} passed`);
if (results.some(r => !r.passed)) process.exitCode = 1;
