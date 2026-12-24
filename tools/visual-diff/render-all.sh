#!/usr/bin/env bash
# Re-render all deterministic SW reference screenshots (16 scenes across 10 examples,
# plus Wasm Canvas 2D pixel-buffer parity) and diff against `docs/screenshots/reference/`.
#
# Usage:
#   sh tools/visual-diff/render-all.sh [--ultrac <path>] [--tol 0] [--diff-dir <dir>] [--report <dir>] [--update]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
REF_DIR="$REPO_ROOT/docs/screenshots/reference"
MANIFEST="$REF_DIR/reference.json"
DIFF_JS="$SCRIPT_DIR/diff.mjs"
REPORT_JS="$SCRIPT_DIR/report.mjs"

ULTRAC="${ULTRAC:-ultrac}"
TOL=0
UPDATE=0
DIFF_DIR=""
REPORT_DIR=""

while [ $# -gt 0 ]; do
  case "$1" in
    --ultrac)   ULTRAC="$2"; shift 2 ;;
    --tol)      TOL="$2"; shift 2 ;;
    --diff-dir) DIFF_DIR="$2"; shift 2 ;;
    --report)   REPORT_DIR="$2"; shift 2 ;;
    --update)   UPDATE=1; shift ;;
    -h|--help)
      echo "Usage: sh tools/visual-diff/render-all.sh [--ultrac <path>] [--tol 0] [--diff-dir <dir>] [--report <dir>] [--update]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
done

WORK="$(mktemp -d "${TMPDIR:-/tmp}/ultra_vdiff.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/bin" "$WORK/out"

cd "$REPO_ROOT"

# Build all 10 reference examples (native SW + Wasm gallery)
for ex in ui_gallery ui_todo ui_checklist ui_counter ui_motion_lab ui_smoke ui_runner_demo ui_metal_hello ui_studio; do
  "$ULTRAC" build --lib-dir lib -o "$WORK/bin/$ex" "examples/$ex/main.ultra"
done
"$ULTRAC" build --lib-dir lib -o "$WORK/bin/ui_web_gallery" examples/ui_web/gallery.ultra
"$ULTRAC" build --target wasm --lib-dir lib -o "$WORK/bin/ui_web_gallery.wasm" examples/ui_web/gallery.ultra

# Render all 16 deterministic SW reference PNGs
"$WORK/bin/ui_gallery" --headless-render "$WORK/out/ui_gallery" >/dev/null
mv "$WORK/out/ui_gallery_dark.png"  "$WORK/out/ui_gallery-dark-sw-1x.png"
mv "$WORK/out/ui_gallery_light.png" "$WORK/out/ui_gallery-light-sw-1x.png"

"$WORK/bin/ui_gallery" --kit2 --headless-render "$WORK/out/ui_gallery_kit2" >/dev/null
mv "$WORK/out/ui_gallery_kit2_dark.png"  "$WORK/out/ui_gallery_kit2-dark-sw-1x.png"
mv "$WORK/out/ui_gallery_kit2_light.png" "$WORK/out/ui_gallery_kit2-light-sw-1x.png"

"$WORK/bin/ui_gallery" --kit2 --palette --headless-render "$WORK/out/ui_gallery_kit2p" >/dev/null
mv "$WORK/out/ui_gallery_kit2p_dark.png" "$WORK/out/ui_gallery_kit2_palette-dark-sw-1x.png"
rm -f "$WORK/out/ui_gallery_kit2p_light.png"

"$WORK/bin/ui_studio" --theme dark  --headless-render "$WORK/out/ui_studio-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_studio" --theme light --headless-render "$WORK/out/ui_studio-light-sw-1x.png" >/dev/null

"$WORK/bin/ui_web_gallery" --headless-render "$WORK/out/ui_web_gallery-dark-sw-1x.png" >/dev/null

"$WORK/bin/ui_todo"        --headless-render "$WORK/out/ui_todo-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_checklist"   --headless-render "$WORK/out/ui_checklist-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_counter"     --headless-render "$WORK/out/ui_counter-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_motion_lab"  --headless-render "$WORK/out/ui_motion_lab-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_smoke"       --headless-render "$WORK/out/ui_smoke-dark-sw-1x.png" >/dev/null

"$WORK/bin/ui_runner_demo" --headless-render "$WORK/out/ui_runner_demo" >/dev/null
mv "$WORK/out/ui_runner_demo_win1.png" "$WORK/out/ui_runner_demo_win1-dark-sw-1x.png"
mv "$WORK/out/ui_runner_demo_win2.png" "$WORK/out/ui_runner_demo_win2-dark-sw-1x.png"

"$WORK/bin/ui_metal_hello" --headless-render "$WORK/out/ui_metal_hello-dark-sw-1x.png" >/dev/null

# Verify zero-import Wasm Canvas 2D pixel buffer matches native SW ui_web_gallery-dark-sw-1x.png bit-for-bit
node - "$WORK/bin/ui_web_gallery.wasm" "$WORK/out/ui_web_gallery-dark-sw-1x.png" "$DIFF_JS" <<'NODE'
import fs from "node:fs";
import { pathToFileURL } from "node:url";

const [wasmPath, natPng, diffJs] = process.argv.slice(2);
const { readPng, compareImages } = await import(pathToFileURL(diffJs).href);
const wasmBytes = fs.readFileSync(wasmPath);
if (!WebAssembly.validate(wasmBytes)) { console.error("FAIL: invalid wasm"); process.exit(1); }
const mod = new WebAssembly.Module(wasmBytes);
if (WebAssembly.Module.imports(mod).length !== 0) { console.error("FAIL: non-zero wasm imports"); process.exit(1); }
const ex = new WebAssembly.Instance(mod, {}).exports;
const ptr = Number(ex.ui_web_init(640n, 460n));
const w = Number(ex.ui_web_width()), h = Number(ex.ui_web_height());
const ptr1 = Number(ex.ui_web_frame(0n));
const rgba = Buffer.from(new Uint8Array(ex.memory.buffer).subarray(ptr1, ptr1 + w * h * 4));
const cmp = compareImages(readPng(natPng), { width: w, height: h, rgba, pngBytes: Buffer.alloc(0) }, 0);
if (!cmp.ok) {
  console.error(`FAIL: Wasm ui_web_frame(0) diverged from native SW: exact=${cmp.exactPct}% max_delta=${cmp.maxChannelDelta}`);
  process.exit(1);
}
console.log(`PASS wasm ui_web_gallery (0 imports, ${w}x${h}) == native SW | exact=100.00% | b3=${cmp.blake3RgbaB.slice(0, 16)}`);
NODE

if [ "$UPDATE" -eq 1 ]; then
  mkdir -p "$REF_DIR"
  cp "$WORK"/out/*.png "$REF_DIR/"
  node - "$REF_DIR" "$MANIFEST" "$DIFF_JS" <<'NODE'
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const [refDir, manifestPath, diffJs] = process.argv.slice(2);
const specs = [
  { name: "ui_gallery-dark-sw-1x",              example: "examples/ui_gallery/main.ultra",     theme: "dark",  cmd: "ui_gallery --headless-render <prefix> -> <prefix>_dark.png" },
  { name: "ui_gallery-light-sw-1x",             example: "examples/ui_gallery/main.ultra",     theme: "light", cmd: "ui_gallery --headless-render <prefix> -> <prefix>_light.png" },
  { name: "ui_gallery_kit2-dark-sw-1x",         example: "examples/ui_gallery/main.ultra",     theme: "dark",  cmd: "ui_gallery --kit2 --headless-render <prefix> -> <prefix>_dark.png" },
  { name: "ui_gallery_kit2-light-sw-1x",        example: "examples/ui_gallery/main.ultra",     theme: "light", cmd: "ui_gallery --kit2 --headless-render <prefix> -> <prefix>_light.png" },
  { name: "ui_gallery_kit2_palette-dark-sw-1x", example: "examples/ui_gallery/main.ultra",     theme: "dark",  cmd: "ui_gallery --kit2 --palette --headless-render <prefix> -> <prefix>_dark.png" },
  { name: "ui_studio-dark-sw-1x",               example: "examples/ui_studio/main.ultra",      theme: "dark",  cmd: "ui_studio --theme dark --headless-render <out.png>" },
  { name: "ui_studio-light-sw-1x",              example: "examples/ui_studio/main.ultra",      theme: "light", cmd: "ui_studio --theme light --headless-render <out.png>" },
  { name: "ui_web_gallery-dark-sw-1x",          example: "examples/ui_web/gallery.ultra",      theme: "dark",  cmd: "ui_web_gallery --headless-render <out.png> (matches wasm ui_web_frame(0))" },
  { name: "ui_todo-dark-sw-1x",                 example: "examples/ui_todo/main.ultra",        theme: "dark",  cmd: "ui_todo --headless-render <out.png>" },
  { name: "ui_checklist-dark-sw-1x",            example: "examples/ui_checklist/main.ultra",   theme: "dark",  cmd: "ui_checklist --headless-render <out.png>" },
  { name: "ui_counter-dark-sw-1x",              example: "examples/ui_counter/main.ultra",     theme: "dark",  cmd: "ui_counter --headless-render <out.png>" },
  { name: "ui_motion_lab-dark-sw-1x",           example: "examples/ui_motion_lab/main.ultra",  theme: "dark",  cmd: "ui_motion_lab --headless-render <out.png>" },
  { name: "ui_smoke-dark-sw-1x",                example: "examples/ui_smoke/main.ultra",       theme: "dark",  cmd: "ui_smoke --headless-render <out.png>" },
  { name: "ui_runner_demo_win1-dark-sw-1x",     example: "examples/ui_runner_demo/main.ultra", theme: "dark",  cmd: "ui_runner_demo --headless-render <prefix> -> <prefix>_win1.png" },
  { name: "ui_runner_demo_win2-dark-sw-1x",     example: "examples/ui_runner_demo/main.ultra", theme: "dark",  cmd: "ui_runner_demo --headless-render <prefix> -> <prefix>_win2.png" },
  { name: "ui_metal_hello-dark-sw-1x",          example: "examples/ui_metal_hello/main.ultra", theme: "dark",  cmd: "ui_metal_hello --headless-render <out.png>" },
];

const entries = specs.map((s) => {
  const file = `${s.name}.png`;
  const raw = execFileSync(process.execPath, [diffJs, "--stats", path.join(refDir, file), "--json"], { encoding: "utf8" });
  const st = JSON.parse(raw);
  return {
    name: s.name,
    file,
    example: s.example,
    theme: s.theme,
    width: st.width,
    height: st.height,
    blake3: st.blake3Rgba,
    blake3_png: st.blake3Png,
    mean_lum: st.meanLum,
    bytes: st.bytes,
    command: s.cmd,
  };
});

fs.writeFileSync(manifestPath, JSON.stringify({ version: 1, backend: "sw", scale: 1, entries }, null, 2) + "\n");
console.log(`Updated ${entries.length} reference PNGs and ${manifestPath}`);
NODE
  exit 0
fi

if [ ! -f "$MANIFEST" ]; then
  echo "FAIL: missing manifest $MANIFEST (run with --update first)" >&2
  exit 1
fi

if [ -n "$REPORT_DIR" ]; then
  node "$REPORT_JS" --ref-dir "$REF_DIR" --actual-dir "$WORK/out" --out-dir "$REPORT_DIR" --tol "$TOL"
  exit $?
fi

FAILS=0
TOTAL=0
if [ -n "$DIFF_DIR" ]; then mkdir -p "$DIFF_DIR"; fi

for ref_png in "$REF_DIR"/*.png; do
  base="$(basename "$ref_png")"
  cur_png="$WORK/out/$base"
  TOTAL=$((TOTAL + 1))
  if [ ! -f "$cur_png" ]; then
    echo "FAIL: missing rendered output for $base" >&2
    FAILS=$((FAILS + 1))
    continue
  fi
  if [ -n "$DIFF_DIR" ]; then
    if ! node "$DIFF_JS" "$ref_png" "$cur_png" --tol "$TOL" --out "$DIFF_DIR/${base%.png}-diff.png"; then
      FAILS=$((FAILS + 1))
    else
      rm -f "$DIFF_DIR/${base%.png}-diff.png"
    fi
  else
    if ! node "$DIFF_JS" "$ref_png" "$cur_png" --tol "$TOL"; then
      FAILS=$((FAILS + 1))
    fi
  fi
done

if [ "$FAILS" -gt 0 ]; then
  echo "VISUAL DIFF FAILED: $FAILS/$TOTAL reference(s) exceeded tolerance (±$TOL/255)" >&2
  exit 1
fi
echo "VISUAL DIFF PASSED: $TOTAL/$TOTAL references matched within ±$TOL/255"
