// Independent TEST-TIME oracle only. Never imported or invoked by ultraboot.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { spawnSync } from 'node:child_process';
import { gunzipSync, gzipSync, constants } from 'node:zlib';

const [root, adapter] = process.argv.slice(2);
assert(root && adapter);
const archive = fs.readFileSync(path.join(root, 'bundle.tar.gz'));
const raw = gunzipSync(archive);
assert.equal(archive.readUInt32LE(4), 0, 'deterministic gzip mtime');
assert(raw.subarray(-1024).every(x => x === 0), 'two tar EOF blocks');
const octal = (buf, off, size) => parseInt(buf.subarray(off, off + size).toString().replaceAll('\0', '').trim(), 8);
const field = (buf, off, len) => buf.subarray(off, off + len).toString().split('\0')[0];
let records = 0;
for (let off = 0; off < raw.length - 1024;) {
  const header = raw.subarray(off, off + 512);
  assert.equal(field(header, 257, 6), 'ustar');
  assert.equal(field(header, 263, 2), '00');
  assert.equal(octal(header, 108, 8), 0);
  assert.equal(octal(header, 116, 8), 0);
  assert.equal(octal(header, 136, 12), 0);
  let sum = 0;
  for (let i = 0; i < 512; i++) sum += i >= 148 && i < 156 ? 32 : header[i];
  assert.equal(octal(header, 148, 8), sum);
  const size = octal(header, 124, 12);
  assert([420, 493].includes(octal(header, 100, 8)));
  const prefix = field(header, 345, 155);
  const relative = (prefix ? `${prefix}/` : '') + field(header, 0, 100);
  if (header[156] === 48) {
    const data = raw.subarray(off + 512, off + 512 + size);
    assert.deepEqual(fs.readFileSync(path.join(root, 'good', relative)), data);
  }
  records++;
  off += 512 + Math.ceil(size / 512) * 512;
}
assert.equal(records, 4);
let trials = 0;
function trial(name, gzip, want = 1) {
  const file = path.join(root, `${name}.gz`);
  const dest = path.join(root, `interop-${name}`);
  fs.writeFileSync(file, gzip);
  const r = spawnSync(adapter, [file, dest, String(want)], { env: { PATH: '' }, encoding: 'utf8' });
  assert.equal(r.status, 0, `${name}: ${r.error ?? ''}${r.stderr}`);
  trials++;
}
for (const [name, options, type] of [
  ['stored', { level: 0 }, 0],
  ['fixed', { strategy: constants.Z_FIXED }, 1],
  ['dynamic', { level: 9 }, 2],
]) {
  const gzip = gzipSync(raw, options);
  assert.equal((gzip[10] >>> 1) & 3, type, `${name} block coverage`);
  trial(name, gzip);
}
// Binary data, block/page boundaries, multi-block streams, long LZ77 history.
function makeTar(name, data) {
  const h = Buffer.from(raw.subarray(512, 1024));
  h.fill(0, 0, 100);
  h.fill(0, 345, 500);
  h.write(name, 0);
  h.write(data.length.toString(8).padStart(11, '0') + '\0', 124);
  recheck(h);
  return Buffer.concat([h, data, Buffer.alloc((512 - data.length % 512) % 512 + 1024)]);
}
let state = 0x85b19af3;
for (const size of [0, 1, 511, 512, 513, 32768, 65535, 65536, 131073]) {
  const data = Buffer.alloc(size);
  for (let i = 0; i < size; i++) {
    state ^= state << 13; state ^= state >>> 17; state ^= state << 5;
    data[i] = state & 255;
  }
  for (const [kind, options] of [['stored', { level: 0 }], ['fixed', { strategy: constants.Z_FIXED }], ['dynamic', { level: 9 }]]) {
    const name = `binary-${kind}-${size}`;
    trial(name, gzipSync(makeTar('binary', data), options));
    assert.deepEqual(fs.readFileSync(path.join(root, `interop-${name}`, 'binary')), data);
  }
}
const repetitive = Buffer.alloc(196613);
for (let i = 0; i < repetitive.length; i++) repetitive[i] = i % 251;
trial('long-history', gzipSync(makeTar('binary', repetitive), { level: 9 }));
assert.deepEqual(fs.readFileSync(path.join(root, 'interop-long-history', 'binary')), repetitive);

// Header FEXTRA/FNAME/FCOMMENT/FHCRC interoperability.
function crc32(bytes) {
  let crc = 0xffffffff;
  for (const c of bytes) {
    crc ^= c;
    for (let i = 0; i < 8; i++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
  }
  return (crc ^ 0xffffffff) >>> 0;
}
const compressed = gzipSync(raw);
const header = Buffer.concat([
  Buffer.from([31, 139, 8, 30, 0, 0, 0, 0, 0, 3]),
  Buffer.from([3, 0, 0x61, 0x62, 0x63]),
  Buffer.from('original.tar\0comment\0'),
]);
const crc = crc32(header) & 65535;
const optional = Buffer.concat([header, Buffer.from([crc & 255, crc >>> 8]), compressed.subarray(10)]);
trial('optional', optional);
const badHeader = Buffer.from(optional);
badHeader[header.length] ^= 1;
trial('bad-header-crc', badHeader, 0);
const tooBig = Buffer.from(compressed);
tooBig.writeUInt32LE(134217729, tooBig.length - 4);
trial('oversize', tooBig, 0);
const reserved = Buffer.from(compressed);
reserved[3] |= 32;
trial('reserved-flags', reserved, 0);
const badDeflate = Buffer.from(compressed);
badDeflate[10] = 7; // BFINAL=1, BTYPE=3 reserved
trial('reserved-block', badDeflate, 0);
// False small ISIZE must stop before expanding a deflate bomb.
const bomb = gzipSync(Buffer.alloc(8 * 1024 * 1024, 65));
bomb.writeUInt32LE(1, bomb.length - 4);
trial('bounded-bomb', bomb, 0);
// Add header-valid security cases and ensure NO destination is created.
function recheck(b, off = 0) {
  b.fill(32, off + 148, off + 156);
  let sum = 0;
  for (let i = off; i < off + 512; i++) sum += b[i];
  b.write(sum.toString(8).padStart(6, '0') + '\0 ', off + 148, 'ascii');
}
function tarMutation(name, mutate) {
  const b = Buffer.from(raw);
  mutate(b);
  recheck(b);
  trial(name, gzipSync(b), 0);
}
for (const [name, entry] of [
  ['dotdot', 'a/../x'], ['dot', './x'], ['drive', 'C:x'],
  ['backslash', 'a\\b'], ['empty-component', 'a//b'],
  ['nul-device', 'NUL.txt'], ['com-device', 'com1'], ['trailing-dot', 'x.'],
]) tarMutation(name, b => { b.fill(0, 0, 100); b.write(entry, 0); });
tarMutation('nonempty-directory', b => b.write('00000000001\0', 124));
tarMutation('nonempty-linkname', b => b[157] = 120);
tarMutation('setuid-mode', b => b.write('0004755\0', 100));
tarMutation('invalid-octal', b => b[100] = 57);
tarMutation('ustar-version', b => b[263] = 49);
tarMutation('unsupported-directory-mode', b => b.write('0000644\0', 100));
for (const [name, digits] of [['private-file', '0000600\0'], ['executable-source', '0000755\0']]) {
  const b = Buffer.from(raw);
  b.write(digits, 512 + 100);
  recheck(b, 512);
  trial(name, gzipSync(b), 0);
}
// Native magic policy: only Mach-O64, Universal Mach-O and ELF get0755.
for (const [name, magic, mode] of [
  ['macho', [0xcf, 0xfa, 0xed, 0xfe], 493],
  ['universal', [0xca, 0xfe, 0xba, 0xbe], 493],
  ['elf', [0x7f, 0x45, 0x4c, 0x46], 493],
  ['pe', [0x4d, 0x5a, 0x90, 0], 420],
  ['wasm', [0, 0x61, 0x73, 0x6d], 420],
]) {
  // These are permission-policy probes, NOT valid executable/equivalence fixtures.
  const data = Buffer.from([...magic, 1, 2, 3, 4]);
  const b = makeTar('payload', data);
  b.write(mode.toString(8).padStart(7, '0') + '\0', 100);
  recheck(b);
  trial(`mode-${name}`, gzipSync(b));
  const extracted = path.join(root, `interop-mode-${name}`, 'payload');
  assert.deepEqual(fs.readFileSync(extracted), data);
  assert.equal(fs.statSync(extracted).mode & 511, mode);
  b.write((mode === 493 ? 420 : 493).toString(8).padStart(7, '0') + '\0', 100);
  recheck(b);
  trial(`mode-mismatch-${name}`, gzipSync(b), 0);
}
assert.equal(fs.statSync(path.join(root, 'good')).mode & 511, 493);
assert.equal(fs.statSync(path.join(root, 'good', 'lib')).mode & 511, 493);
assert.equal(fs.statSync(path.join(root, 'good', 'lib', 'a.ultra')).mode & 511, 420);

// Filesystem boundary: no following an existing destination or ancestor symlink.
const outside = path.join(root, 'outside');
fs.mkdirSync(outside);
fs.symlinkSync(outside, path.join(root, 'dest-link'));
let result = spawnSync(adapter, [path.join(root, 'bundle.tar.gz'), path.join(root, 'dest-link'), '0'], { env: { PATH: '' } });
// Adapter expects rejected destination absent, so status 3 proves extraction rejected
// but cannot serve as our oracle when the deliberately pre-existing path exists.
assert.equal(result.status, 3);
assert.deepEqual(fs.readdirSync(outside), []);
fs.symlinkSync(outside, path.join(root, 'ancestor-link'));
result = spawnSync(adapter, [path.join(root, 'bundle.tar.gz'), path.join(root, 'ancestor-link', 'new'), '0'], { env: { PATH: '' } });
assert.equal(result.status, 0);
assert.deepEqual(fs.readdirSync(outside), []);
console.log(`archive independent oracle: ${records} USTAR entries, ${trials} gzip/security fixtures, symlink boundaries PASS`);
