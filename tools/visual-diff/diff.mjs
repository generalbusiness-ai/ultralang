#!/usr/bin/env node
// Pure-Node (zero dependencies) PNG Visual Diff & Heat-Map Harness
// Usage:
//   node tools/visual-diff/diff.mjs <a.png> <b.png> [--tol 3] [--max-diff-pct 0] [--out diff.png] [--json]
//   node tools/visual-diff/diff.mjs --stats <a.png> [--json]

import fs from "node:fs";
import zlib from "node:zlib";
import { pathToFileURL } from "node:url";

// ---- Minimal standard BLAKE3 (exact match with UltraLang crypto/blake3) ----
const IV = new Uint32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
  0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);
const MSG_PERM = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const CHUNK_START = 1, CHUNK_END = 2, PARENT = 4, ROOT = 8;

function rotr(x, n) { return ((x >>> n) | (x << (32 - n))) >>> 0; }
function g(s, a, b, c, d, mx, my) {
  s[a] = (s[a] + s[b] + mx) >>> 0; s[d] = rotr(s[d] ^ s[a], 16);
  s[c] = (s[c] + s[d]) >>> 0;      s[b] = rotr(s[b] ^ s[c], 12);
  s[a] = (s[a] + s[b] + my) >>> 0; s[d] = rotr(s[d] ^ s[a], 8);
  s[c] = (s[c] + s[d]) >>> 0;      s[b] = rotr(s[b] ^ s[c], 7);
}
function compress(cv, blockWords, counter, blockLen, flags) {
  const s = new Uint32Array([
    cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
    IV[0], IV[1], IV[2], IV[3], counter >>> 0, Math.floor(counter / 4294967296) >>> 0, blockLen >>> 0, flags >>> 0,
  ]);
  let m = new Uint32Array(blockWords);
  for (let r = 0; r < 7; r++) {
    g(s, 0, 4, 8, 12, m[0], m[1]);  g(s, 1, 5, 9, 13, m[2], m[3]);
    g(s, 2, 6, 10, 14, m[4], m[5]); g(s, 3, 7, 11, 15, m[6], m[7]);
    g(s, 0, 5, 10, 15, m[8], m[9]); g(s, 1, 6, 11, 12, m[10], m[11]);
    g(s, 2, 7, 8, 13, m[12], m[13]); g(s, 3, 4, 9, 14, m[14], m[15]);
    if (r < 6) {
      const nm = new Uint32Array(16);
      for (let i = 0; i < 16; i++) nm[i] = m[MSG_PERM[i]];
      m = nm;
    }
  }
  for (let i = 0; i < 8; i++) { s[i] ^= s[i + 8]; s[i + 8] ^= cv[i]; }
  return s;
}
function bytesToWords(buf, off, len) {
  const w = new Uint32Array(16);
  for (let i = 0; i < len; i++) w[i >> 2] |= buf[off + i] << ((i & 3) * 8);
  return w;
}
export function blake3Hex(buf) {
  const stack = [];
  let chunkCounter = 0;
  let pos = 0;
  const total = buf.length;
  const pushCv = (cv, cnt) => {
    let cur = cv;
    let tc = cnt;
    while ((tc & 1) === 0) {
      const left = stack.pop();
      const bw = new Uint32Array(16);
      bw.set(left, 0); bw.set(cur, 8);
      cur = compress(IV, bw, 0, 64, PARENT).subarray(0, 8);
      tc = Math.floor(tc / 2);
    }
    stack.push(cur);
  };
  let lastOut = null;
  do {
    const chunkEnd = Math.min(pos + 1024, total);
    const isLastChunk = chunkEnd === total;
    let cv = new Uint32Array(IV);
    let bpos = pos;
    let bidx = 0;
    do {
      const bend = Math.min(bpos + 64, chunkEnd);
      const blen = bend - bpos;
      const bw = bytesToWords(buf, bpos, blen);
      let fl = 0;
      if (bidx === 0) fl |= CHUNK_START;
      if (bend === chunkEnd) fl |= CHUNK_END;
      if (isLastChunk && bend === chunkEnd && stack.length === 0) {
        lastOut = compress(cv, bw, chunkCounter, blen, fl | ROOT);
      } else {
        cv = compress(cv, bw, chunkCounter, blen, fl).subarray(0, 8);
      }
      bpos = bend; bidx++;
    } while (bpos < chunkEnd);
    if (!isLastChunk) {
      chunkCounter++;
      pushCv(cv, chunkCounter);
    } else if (!lastOut) {
      let cur = cv;
      while (stack.length > 0) {
        const left = stack.pop();
        const bw = new Uint32Array(16);
        bw.set(left, 0); bw.set(cur, 8);
        const fl = PARENT | (stack.length === 0 ? ROOT : 0);
        const out = compress(IV, bw, 0, 64, fl);
        if (stack.length === 0) { lastOut = out; break; }
        cur = out.subarray(0, 8);
      }
    }
    pos = chunkEnd;
  } while (pos < total);
  const outBytes = Buffer.alloc(32);
  for (let i = 0; i < 8; i++) outBytes.writeUInt32LE(lastOut[i] >>> 0, i * 4);
  return outBytes.toString("hex");
}

// ---- Minimal PNG Decoder (RGBA/RGB, filters 0..4) & Encoder (RGBA, filter 0) ----
const CRC_TABLE = new Uint32Array(256);
for (let n = 0; n < 256; n++) {
  let c = n;
  for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
  CRC_TABLE[n] = c >>> 0;
}
function crc32(buf) {
  let c = 0xffffffff;
  for (let i = 0; i < buf.length; i++) c = CRC_TABLE[(c ^ buf[i]) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
}
function paeth(a, b, c) {
  const p = a + b - c;
  const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
  return (pa <= pb && pa <= pc) ? a : (pb <= pc ? b : c);
}
export function readPng(filePath) {
  const data = fs.readFileSync(filePath);
  if (data.length < 24 || data[0] !== 137 || data[1] !== 80 || data[2] !== 78 || data[3] !== 71) {
    throw new Error(`Invalid PNG signature: ${filePath}`);
  }
  let pos = 8, width = 0, height = 0, bitDepth = 0, colorType = 0;
  const idatChunks = [];
  while (pos + 12 <= data.length) {
    const len = data.readUInt32BE(pos);
    const typ = data.toString("ascii", pos + 4, pos + 8);
    const body = data.subarray(pos + 8, pos + 8 + len);
    pos += 12 + len;
    if (typ === "IHDR") {
      width = body.readUInt32BE(0);
      height = body.readUInt32BE(4);
      bitDepth = body[8];
      colorType = body[9];
    } else if (typ === "IDAT") {
      idatChunks.push(body);
    } else if (typ === "IEND") {
      break;
    }
  }
  if (bitDepth !== 8 || (colorType !== 6 && colorType !== 2)) {
    throw new Error(`Unsupported PNG format (bitDepth=${bitDepth}, colorType=${colorType}) in ${filePath}`);
  }
  const bpp = colorType === 6 ? 4 : 3;
  const stride = width * bpp;
  const raw = zlib.inflateSync(Buffer.concat(idatChunks));
  const rgba = Buffer.alloc(width * height * 4);
  const prev = new Uint8Array(stride);
  const cur = new Uint8Array(stride);
  let rpos = 0;
  for (let y = 0; y < height; y++) {
    const flt = raw[rpos++];
    for (let x = 0; x < stride; x++) {
      const v = raw[rpos++];
      const a = x >= bpp ? cur[x - bpp] : 0;
      const b = prev[x];
      const c = x >= bpp ? prev[x - bpp] : 0;
      let u = v;
      if (flt === 1) u = (v + a) & 255;
      else if (flt === 2) u = (v + b) & 255;
      else if (flt === 3) u = (v + ((a + b) >> 1)) & 255;
      else if (flt === 4) u = (v + paeth(a, b, c)) & 255;
      cur[x] = u;
    }
    const rowOff = y * width * 4;
    if (bpp === 4) {
      rgba.set(cur, rowOff);
    } else {
      for (let x = 0; x < width; x++) {
        rgba[rowOff + x * 4] = cur[x * 3];
        rgba[rowOff + x * 4 + 1] = cur[x * 3 + 1];
        rgba[rowOff + x * 4 + 2] = cur[x * 3 + 2];
        rgba[rowOff + x * 4 + 3] = 255;
      }
    }
    prev.set(cur);
  }
  return { width, height, rgba, pngBytes: data };
}

export function writePng(filePath, width, height, rgba) {
  const chunk = (typ, body) => {
    const t = Buffer.from(typ, "ascii");
    const len = Buffer.alloc(4); len.writeUInt32BE(body.length, 0);
    const crc = Buffer.alloc(4); crc.writeUInt32BE(crc32(Buffer.concat([t, body])), 0);
    return Buffer.concat([len, t, body, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(width, 0); ihdr.writeUInt32BE(height, 4);
  ihdr[8] = 8; ihdr[9] = 6; ihdr[10] = 0; ihdr[11] = 0; ihdr[12] = 0;
  const stride = width * 4;
  const raw = Buffer.alloc(height * (stride + 1));
  for (let y = 0; y < height; y++) {
    raw[y * (stride + 1)] = 0;
    rgba.copy(raw, y * (stride + 1) + 1, y * stride, (y + 1) * stride);
  }
  const sig = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  const out = Buffer.concat([sig, chunk("IHDR", ihdr), chunk("IDAT", zlib.deflateSync(raw, { level: 6 })), chunk("IEND", Buffer.alloc(0))]);
  fs.writeFileSync(filePath, out);
}

export function meanLum(rgba) {
  const tot = rgba.length / 4;
  let sum = 0;
  for (let i = 0; i < rgba.length; i += 4) {
    sum += 0.2126 * rgba[i] + 0.7152 * rgba[i + 1] + 0.0722 * rgba[i + 2];
  }
  return sum / Math.max(tot, 1);
}

export function compareImages(imgA, imgB, tol = 3, outPath = null) {
  if (imgA.width !== imgB.width || imgA.height !== imgB.height) {
    return {
      ok: false,
      error: `dimension mismatch: ${imgA.width}x${imgA.height} vs ${imgB.width}x${imgB.height}`,
      widthA: imgA.width, heightA: imgA.height,
      widthB: imgB.width, heightB: imgB.height,
    };
  }
  const w = imgA.width, h = imgA.height, tot = w * h;
  const a = imgA.rgba, b = imgB.rgba;
  const heat = outPath ? Buffer.alloc(tot * 4) : null;
  let exact = 0, withinTol = 0, overTol = 0, maxDelta = 0;
  let bx0 = w, by0 = h, bx1 = -1, by1 = -1;
  let lumA = 0, lumB = 0;

  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const o = (y * w + x) * 4;
      const dr = Math.abs(a[o] - b[o]);
      const dg = Math.abs(a[o + 1] - b[o + 1]);
      const db = Math.abs(a[o + 2] - b[o + 2]);
      const da = Math.abs(a[o + 3] - b[o + 3]);
      const d = Math.max(dr, dg, db, da);
      const la = 0.2126 * a[o] + 0.7152 * a[o + 1] + 0.0722 * a[o + 2];
      const lb = 0.2126 * b[o] + 0.7152 * b[o + 1] + 0.0722 * b[o + 2];
      lumA += la; lumB += lb;
      if (d > maxDelta) maxDelta = d;
      if (d === 0) exact++;
      if (d <= tol) {
        withinTol++;
        if (heat) {
          const g = Math.round(la * 0.28);
          heat[o] = g; heat[o + 1] = g; heat[o + 2] = g; heat[o + 3] = 255;
        }
      } else {
        overTol++;
        if (x < bx0) bx0 = x;
        if (y < by0) by0 = y;
        if (x > bx1) bx1 = x;
        if (y > by1) by1 = y;
        if (heat) {
          // Amplify small deltas so even 4/255 diffs jump out visually
          const t = Math.min(255, 110 + Math.round((d / 255) * 145));
          heat[o] = 255;
          heat[o + 1] = d > 64 ? Math.min(255, d) : 40;
          heat[o + 2] = d <= 64 ? t : 60;
          heat[o + 3] = 255;
        }
      }
    }
  }
  if (heat && bx1 >= bx0 && by1 >= by0) {
    // Draw 1px cyan bbox around diff region
    const x0 = Math.max(0, bx0 - 1), y0 = Math.max(0, by0 - 1);
    const x1 = Math.min(w - 1, bx1 + 1), y1 = Math.min(h - 1, by1 + 1);
    const mark = (xx, yy) => { const o = (yy * w + xx) * 4; heat[o] = 0; heat[o + 1] = 240; heat[o + 2] = 255; heat[o + 3] = 255; };
    for (let x = x0; x <= x1; x++) { mark(x, y0); mark(x, y1); }
    for (let y = y0; y <= y1; y++) { mark(x0, y); mark(x1, y); }
  }
  if (outPath && heat) writePng(outPath, w, h, heat);

  return {
    ok: overTol === 0,
    width: w, height: h, totalPixels: tot,
    tol,
    exactPixels: exact,
    exactPct: Number(((100 * exact) / tot).toFixed(4)),
    withinTolPixels: withinTol,
    withinTolPct: Number(((100 * withinTol) / tot).toFixed(4)),
    diffOverTolPixels: overTol,
    diffOverTolPct: Number(((100 * overTol) / tot).toFixed(4)),
    maxChannelDelta: maxDelta,
    bbox: bx1 >= bx0 ? [bx0, by0, bx1, by1] : null,
    meanLumA: Number((lumA / tot).toFixed(2)),
    meanLumB: Number((lumB / tot).toFixed(2)),
    blake3RgbaA: blake3Hex(a),
    blake3RgbaB: blake3Hex(b),
    blake3PngA: blake3Hex(imgA.pngBytes),
    blake3PngB: blake3Hex(imgB.pngBytes),
    diffImage: outPath || null,
  };
}

// ---- CLI Entry (only when invoked directly, not when imported by report.mjs) ----
const isMain = process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href;
if (isMain) {
const args = process.argv.slice(2);
if (args.length === 0 || args.includes("-h") || args.includes("--help")) {
  console.log(`Usage:
  node tools/visual-diff/diff.mjs <a.png> <b.png> [--tol 3] [--max-diff-pct 0] [--out diff.png] [--json]
  node tools/visual-diff/diff.mjs --stats <a.png> [--json]`);
  process.exit(0);
}

let statsMode = false, tol = 3, maxDiffPct = 0, outPath = null, jsonOut = false;
const positional = [];
for (let i = 0; i < args.length; i++) {
  const a = args[i];
  if (a === "--stats") statsMode = true;
  else if (a === "--tol") tol = Number(args[++i]);
  else if (a === "--max-diff-pct") maxDiffPct = Number(args[++i]);
  else if (a === "--out") outPath = args[++i];
  else if (a === "--json") jsonOut = true;
  else positional.push(a);
}

if (statsMode) {
  if (positional.length < 1) { console.error("Missing <a.png>"); process.exit(2); }
  const img = readPng(positional[0]);
  const res = {
    file: positional[0],
    width: img.width,
    height: img.height,
    meanLum: Number(meanLum(img.rgba).toFixed(2)),
    blake3Rgba: blake3Hex(img.rgba),
    blake3Png: blake3Hex(img.pngBytes),
    bytes: img.pngBytes.length,
  };
  if (jsonOut) console.log(JSON.stringify(res, null, 2));
  else console.log(`${res.file}: ${res.width}x${res.height} lum=${res.meanLum} rgba_b3=${res.blake3Rgba} png_b3=${res.blake3Png}`);
  process.exit(0);
}

if (positional.length < 2) {
  console.error("Usage: diff.mjs <a.png> <b.png> [--tol 3] [--max-diff-pct 0] [--out diff.png] [--json]");
  process.exit(2);
}

try {
  const imgA = readPng(positional[0]);
  const imgB = readPng(positional[1]);
  const res = compareImages(imgA, imgB, tol, outPath);
  const passed = !res.error && res.diffOverTolPct <= maxDiffPct;
  res.passed = passed;
  if (jsonOut) {
    console.log(JSON.stringify(res, null, 2));
  } else if (res.error) {
    console.error(`FAIL: ${res.error}`);
  } else {
    const bboxStr = res.bbox ? `[${res.bbox.join(",")}]` : "none";
    console.log(
      `${passed ? "PASS" : "FAIL"} ${positional[0]} vs ${positional[1]} | ` +
      `${res.width}x${res.height} | exact=${res.exactPct.toFixed(2)}% | ` +
      `within±${tol}=${res.withinTolPct.toFixed(2)}% | diff>${tol}=${res.diffOverTolPixels}px (${res.diffOverTolPct.toFixed(3)}%) | ` +
      `max_delta=${res.maxChannelDelta} | bbox=${bboxStr} | lum=${res.meanLumA}/${res.meanLumB}` +
      (outPath ? ` | heat=${outPath}` : "")
    );
  }
  process.exit(passed ? 0 : 1);
} catch (err) {
  console.error(`ERROR: ${err.message}`);
  process.exit(2);
}
}
