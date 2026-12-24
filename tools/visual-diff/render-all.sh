#!/usr/bin/env bash
# Re-render all deterministic SW reference screenshots and diff against
# `docs/screenshots/reference/` (or regenerate them with `--update`).
#
# Usage:
#   sh tools/visual-diff/render-all.sh [--ultrac <path>] [--tol 0] [--diff-dir <dir>] [--update]

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
REF_DIR="$REPO_ROOT/docs/screenshots/reference"
MANIFEST="$REF_DIR/reference.json"
DIFF_JS="$SCRIPT_DIR/diff.mjs"

ULTRAC="${ULTRAC:-ultrac}"
TOL=0
UPDATE=0
DIFF_DIR=""

while [ $# -gt 0 ]; do
  case "$1" in
    --ultrac)   ULTRAC="$2"; shift 2 ;;
    --tol)      TOL="$2"; shift 2 ;;
    --diff-dir) DIFF_DIR="$2"; shift 2 ;;
    --update)   UPDATE=1; shift ;;
    -h|--help)
      echo "Usage: sh tools/visual-diff/render-all.sh [--ultrac <path>] [--tol 0] [--diff-dir <dir>] [--update]"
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

# Build all 8 reference examples
for ex in ui_gallery ui_todo ui_checklist ui_counter ui_motion_lab ui_smoke ui_runner_demo ui_metal_hello; do
  "$ULTRAC" build --lib-dir lib -o "$WORK/bin/$ex" "examples/$ex/main.ultra"
done

# Render all 10 deterministic SW reference PNGs
"$WORK/bin/ui_gallery" --headless-render "$WORK/out/ui_gallery" >/dev/null
mv "$WORK/out/ui_gallery_dark.png"  "$WORK/out/ui_gallery-dark-sw-1x.png"
mv "$WORK/out/ui_gallery_light.png" "$WORK/out/ui_gallery-light-sw-1x.png"

"$WORK/bin/ui_todo"        --headless-render "$WORK/out/ui_todo-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_checklist"   --headless-render "$WORK/out/ui_checklist-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_counter"     --headless-render "$WORK/out/ui_counter-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_motion_lab"  --headless-render "$WORK/out/ui_motion_lab-dark-sw-1x.png" >/dev/null
"$WORK/bin/ui_smoke"       --headless-render "$WORK/out/ui_smoke-dark-sw-1x.png" >/dev/null

"$WORK/bin/ui_runner_demo" --headless-render "$WORK/out/ui_runner_demo" >/dev/null
mv "$WORK/out/ui_runner_demo_win1.png" "$WORK/out/ui_runner_demo_win1-dark-sw-1x.png"
mv "$WORK/out/ui_runner_demo_win2.png" "$WORK/out/ui_runner_demo_win2-dark-sw-1x.png"

"$WORK/bin/ui_metal_hello" --headless-render "$WORK/out/ui_metal_hello-dark-sw-1x.png" >/dev/null

if [ "$UPDATE" -eq 1 ]; then
  mkdir -p "$REF_DIR"
  cp "$WORK"/out/*.png "$REF_DIR/"
  node - "$REF_DIR" "$MANIFEST" "$DIFF_JS" <<'NODE'
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const [refDir, manifestPath, diffJs] = process.argv.slice(2);
const specs = [
  { name: "ui_gallery-dark-sw-1x",         example: "examples/ui_gallery/main.ultra",      theme: "dark",  cmd: "ui_gallery --headless-render <prefix> -> <prefix>_dark.png" },
  { name: "ui_gallery-light-sw-1x",        example: "examples/ui_gallery/main.ultra",      theme: "light", cmd: "ui_gallery --headless-render <prefix> -> <prefix>_light.png" },
  { name: "ui_todo-dark-sw-1x",            example: "examples/ui_todo/main.ultra",         theme: "dark",  cmd: "ui_todo --headless-render <out.png>" },
  { name: "ui_checklist-dark-sw-1x",       example: "examples/ui_checklist/main.ultra",    theme: "dark",  cmd: "ui_checklist --headless-render <out.png>" },
  { name: "ui_counter-dark-sw-1x",         example: "examples/ui_counter/main.ultra",      theme: "dark",  cmd: "ui_counter --headless-render <out.png>" },
  { name: "ui_motion_lab-dark-sw-1x",      example: "examples/ui_motion_lab/main.ultra",   theme: "dark",  cmd: "ui_motion_lab --headless-render <out.png>" },
  { name: "ui_smoke-dark-sw-1x",           example: "examples/ui_smoke/main.ultra",        theme: "dark",  cmd: "ui_smoke --headless-render <out.png>" },
  { name: "ui_runner_demo_win1-dark-sw-1x",example: "examples/ui_runner_demo/main.ultra",  theme: "dark",  cmd: "ui_runner_demo --headless-render <prefix> -> <prefix>_win1.png" },
  { name: "ui_runner_demo_win2-dark-sw-1x",example: "examples/ui_runner_demo/main.ultra",  theme: "dark",  cmd: "ui_runner_demo --headless-render <prefix> -> <prefix>_win2.png" },
  { name: "ui_metal_hello-dark-sw-1x",     example: "examples/ui_metal_hello/main.ultra",  theme: "dark",  cmd: "ui_metal_hello --headless-render <out.png>" },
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

const manifest = {
  version: 1,
  backend: "sw",
  scale: 1,
  entries,
};
fs.writeFileSync(manifestPath, JSON.stringify(manifest, null, 2) + "\n");
console.log(`Updated ${entries.length} reference PNGs and ${manifestPath}`);
NODE
  exit 0
fi

# Diff mode against checked-in reference PNGs
if [ ! -f "$MANIFEST" ]; then
  echo "FAIL: missing manifest $MANIFEST (run with --update first)" >&2
  exit 1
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
