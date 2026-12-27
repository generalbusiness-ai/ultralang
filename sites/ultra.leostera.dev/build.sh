#!/usr/bin/env bash
set -euo pipefail

# Deterministic Pure-UltraLang build for https://ultra.leostera.dev
# Zero `cc`, zero Node build tools — uses zero-`cc` self-hosted `ultrac` only.
#
# Usage:
#   bash sites/ultra.leostera.dev/build.sh [--ultrac <path>] [--lib-dir <dir>] [--all]

SITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SITE_DIR/../.." && pwd)"
ULTRAC_ARG=""
LIB_DIR_ARG=""
REBUILD_ALL=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --ultrac)  ULTRAC_ARG="${2:-}"; shift 2 ;;
    --lib-dir) LIB_DIR_ARG="${2:-}"; shift 2 ;;
    --all)     REBUILD_ALL=1; shift ;;
    -h|--help)
      echo "Usage: bash sites/ultra.leostera.dev/build.sh [--ultrac <path>] [--lib-dir <dir>] [--all]"
      exit 0
      ;;
    *)
      echo "error: unknown option '$1' (expected --ultrac, --lib-dir, --all)" >&2
      exit 2
      ;;
  esac
done

if [[ -n "$LIB_DIR_ARG" && -d "$LIB_DIR_ARG" ]]; then
  LIB_DIR="$LIB_DIR_ARG"
elif [[ -n "${ULTRA_LIB_DIR:-}" && -d "$ULTRA_LIB_DIR" ]]; then
  LIB_DIR="$ULTRA_LIB_DIR"
elif [[ -d "$REPO_ROOT/lib" ]]; then
  LIB_DIR="$REPO_ROOT/lib"
else
  echo "error: UltraLang lib/ directory not found (pass --lib-dir <dir>)" >&2
  exit 1
fi
WASM_DIR="$SITE_DIR/wasm"
mkdir -p "$WASM_DIR"

# Select an explicitly verified ultraboot S3 or an explicitly installed ultrac.
# Never silently pick an old temporary compiler or a retired build directory.
ULTRAC="${ULTRAC_ARG:-${ULTRAC_BIN:-$(command -v ultrac 2>/dev/null || true)}}"

if [[ -z "$ULTRAC" || ! -x "$ULTRAC" ]]; then
  echo "error: zero-cc self-hosted 'ultrac' binary not found (pass --ultrac <path>)" >&2
  exit 1
fi

# Run from the repo so guide excerpts resolve against the exact sources
# and the embedded module headers are independent of the checkout path.
if [[ "$ULTRAC" != /* ]]; then ULTRAC="$PWD/$ULTRAC"; fi
LIB_DIR=$(cd "$LIB_DIR" && pwd)
cd "$REPO_ROOT"
WASM_LIB="$LIB_DIR"
if [[ "$LIB_DIR" == "$REPO_ROOT/lib" ]]; then WASM_LIB=lib; fi

echo "==> Using zero-cc ultrac: $ULTRAC"
echo "==> Using lib dir: $LIB_DIR"

echo "==> [1/6] Formally verifying src/app.ultra, src/metrics_io.ultra, src/bench_gen.ultra, src/changelog_gen.ultra & src/examples_gen.ultra (exhaustive:true, ext:0)"
METRICS_JSON="$SITE_DIR/metrics.json"
if [[ ! -f "$METRICS_JSON" ]]; then
  echo "error: missing $METRICS_JSON (generate via: bun tools/release/surfaces.ts --apply --metrics <release-metrics.json>)" >&2
  exit 1
fi
"$ULTRAC" check "$SITE_DIR/src/app.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/packages_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/metrics_io.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/bench_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/changelog_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check --deny-legacy-ptrs "$SITE_DIR/src/examples_gen.ultra" --lib-dir "$LIB_DIR"

# Refresh browser sources before reading their excerpts.
bash "$SITE_DIR/build-graphics.sh" --ultrac "$ULTRAC" --lib-dir "$LIB_DIR"

echo "==> [2/6] Running zero-cc native inline tests on site_gen.ultra, bench_gen.ultra, changelog_gen.ultra, examples_gen.ultra & app.ultra"
"$ULTRAC" test --native "$SITE_DIR/src/site_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/bench_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/changelog_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native --deny-legacy-ptrs "$SITE_DIR/src/examples_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/app.ultra" --lib-dir "$LIB_DIR"

echo "==> [3/6] Generating index.html via pure-UltraLang src/site_gen.ultra (use web/html + metrics.json)"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/ultra_site.XXXXXX")"
GEN_BIN="$SCRATCH/site_gen"
BENCH_GEN_BIN="$SCRATCH/bench_gen"
CHANGELOG_GEN_BIN="$SCRATCH/changelog_gen"
EXAMPLES_GEN_BIN="$SCRATCH/examples_gen"
trap 'rm -rf "$SCRATCH"' EXIT
"$ULTRAC" build --native "$SITE_DIR/src/site_gen.ultra" -o "$GEN_BIN" --lib-dir "$LIB_DIR"
"$GEN_BIN" "$SITE_DIR/index.html" "$METRICS_JSON" "$REPO_ROOT/bench/results/current.json"
mkdir -p "$SITE_DIR/packages"
"$ULTRAC" test --native "$SITE_DIR/src/packages_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" build --native "$SITE_DIR/src/packages_gen.ultra" -o "$SCRATCH/packages_gen" --lib-dir "$LIB_DIR"
"$SCRATCH/packages_gen" "$SITE_DIR/packages/index.html"

echo "==> [4/6] Generating /benchmark, /benchmarks & /changelog via pure-UltraLang generators"
mkdir -p "$SITE_DIR/benchmark" "$SITE_DIR/benchmarks" "$SITE_DIR/changelog"
"$ULTRAC" build --native "$SITE_DIR/src/bench_gen.ultra" -o "$BENCH_GEN_BIN" --lib-dir "$LIB_DIR"
"$BENCH_GEN_BIN" "$SITE_DIR/benchmark/index.html" "$METRICS_JSON" "$REPO_ROOT/bench/results/current.json"
cp "$SITE_DIR/benchmark/index.html" "$SITE_DIR/benchmarks/index.html"

CL_FILES=()
while IFS= read -r cl_file; do
  [[ -n "$cl_file" ]] && CL_FILES+=("$cl_file")
done < <(find "$SITE_DIR/src/changelog" -maxdepth 1 -type f -name 'v*.md' | LC_ALL=C sort -V -r)
if [[ ${#CL_FILES[@]} -eq 0 ]]; then
  echo "error: no release markdown files found under $SITE_DIR/src/changelog/v*.md" >&2
  exit 1
fi
for cl_file in "${CL_FILES[@]}"; do
  cl_ver="$(basename "$cl_file" .md)"
  mkdir -p "$SITE_DIR/changelog/$cl_ver"
done
"$ULTRAC" build --native "$SITE_DIR/src/changelog_gen.ultra" -o "$CHANGELOG_GEN_BIN" --lib-dir "$LIB_DIR"
"$CHANGELOG_GEN_BIN" "$SITE_DIR/changelog" "${CL_FILES[@]}"

echo "==> [5/6] Generating /examples & all subpages via pure-UltraLang src/examples_gen.ultra (use web/html)"
mkdir -p "$SITE_DIR/examples"
labs=(
  ultraswarm ultrabreach ultraburrow ultrasiege ultraorbit ultrafoundry ultravault ultrapulse ultracolony
  ultrarift ultraputt
  ultrascope ultrapixel ultramesh ultrareplay
  ultraafterlight ultraglass ultraember ultraocean ultracity
  ultradrift ultradusk ultrasilk ultralensing ultraflux
)
for slug in \
  ultrac ultra ultraboot \
  ultragrep ultrashasum ultrawc ultragzip ultratar ultrajq ultraawk ultrafind ultrased ultrasort ultradiff ultracsv \
  ultradb ultrasql ultragit ultramake \
  ultrahttp_actors ultrakv_otp \
  "${labs[@]}" ultraray ultramodel ashfall galaga doomlike asteroids snake synth_seq life_studio \
  microgpt; do
  mkdir -p "$SITE_DIR/examples/$slug"
done
# The public copy and the downloadable example use the same Ultra sources.
RAY="$REPO_ROOT/examples/ultraray"
RAY_OUT="$SITE_DIR/examples/ultraray"
# Both projects import encoding/zlib. Include it so the extracted examples
# build outside a checkout, without a preconfigured library path.
# Preserve the migrated typed-pointer site copy until S0 `lib/encoding/zlib.ultra` finishes migrating (554ad981).
ZLIB_SRC="$LIB_DIR/encoding/zlib.ultra"
if [[ -f "$RAY_OUT/zlib.ultra" ]] && grep -qE '\b(ptr_read_|ptr_write_|bytes_ptr)\b' "$ZLIB_SRC" && ! grep -qE '\b(ptr_read_|ptr_write_|bytes_ptr)\b' "$RAY_OUT/zlib.ultra"; then
  ZLIB_SRC="$RAY_OUT/zlib.ultra"
fi
cp "$RAY/"*.ultra "$RAY/"*.bin "$RAY_OUT/"
if [[ "$ZLIB_SRC" != "$RAY_OUT/zlib.ultra" ]]; then
  cp "$ZLIB_SRC" "$RAY_OUT/zlib.ultra"
fi
mkdir -p "$SCRATCH/ultraray/tools" "$SCRATCH/lib/encoding"
cp "$ZLIB_SRC" "$SCRATCH/lib/encoding/zlib.ultra"
cp "$RAY/"*.ultra "$RAY/README.md" "$SCRATCH/ultraray/"
cp "$RAY/tools/pack.ultra" "$SCRATCH/ultraray/tools/"
"$ULTRAC" test --native --deny-legacy-ptrs "$SCRATCH/ultraray/tests.ultra" --lib-dir "$SCRATCH/lib"
"$ULTRAC" build --native --deny-legacy-ptrs "$SCRATCH/ultraray/main.ultra" --lib-dir "$SCRATCH/lib" -o "$SCRATCH/ray"
"$SCRATCH/ray" unpack "$SCRATCH/ultraray/hat.scene" "$RAY/hat.bin"
(
  cd "$SCRATCH"
  export TZ=UTC
  files=(ultraray/*.ultra ultraray/*.md ultraray/hat.scene ultraray/tools/*.ultra lib/encoding/zlib.ultra)
  touch -t 200001010000 "${files[@]}"
  zip -q -X -9 ultraray.zip "${files[@]}"
)
cp "$SCRATCH/ultraray.zip" "$RAY_OUT/"

# Keep the relative imports from UltraModel to UltraRayTrace intact in the ZIP.
MODEL="$REPO_ROOT/examples/ultramodel"
MODEL_OUT="$SITE_DIR/examples/ultramodel"
MODEL_ZIP="$SCRATCH/model-source"
mkdir -p "$MODEL_ZIP/ultramodel" "$MODEL_ZIP/ultraray" "$MODEL_ZIP/lib/encoding"
cp "$MODEL/"*.ultra "$MODEL_OUT/"
cp "$MODEL/"*.ultra "$MODEL/README.md" "$MODEL_ZIP/ultramodel/"
cp "$RAY/"{geometry,render,trace,png}.ultra "$MODEL_ZIP/ultraray/"
cp "$ZLIB_SRC" "$MODEL_ZIP/lib/encoding/zlib.ultra"
"$ULTRAC" test --native --deny-legacy-ptrs "$MODEL_ZIP/ultramodel/tests.ultra" --lib-dir "$MODEL_ZIP/lib"
(
  cd "$MODEL_ZIP"
  export TZ=UTC
  files=(ultramodel/*.ultra ultramodel/README.md ultraray/*.ultra lib/encoding/zlib.ultra)
  touch -t 200001010000 "${files[@]}"
  zip -q -X -9 ultramodel.zip "${files[@]}"
)
cp "$MODEL_ZIP/ultramodel.zip" "$MODEL_OUT/"

"$ULTRAC" test --native --deny-legacy-ptrs "$REPO_ROOT/examples/ashfall/main.ultra" --lib-dir "$LIB_DIR"
cp "$REPO_ROOT/examples/ashfall/main.ultra" "$SITE_DIR/examples/ashfall/main.ultra"
"$ULTRAC" build --native --deny-legacy-ptrs "$SITE_DIR/src/examples_gen.ultra" -o "$EXAMPLES_GEN_BIN" --lib-dir "$LIB_DIR"
mkdir -p "$SITE_DIR/examples/ultravesper" "$SITE_DIR/examples/ashfall-classic"
"$EXAMPLES_GEN_BIN" "$SITE_DIR/examples"

for slug in "${labs[@]}"; do
  src="examples/$slug/main.ultra"
  "$ULTRAC" test --native --deny-legacy-ptrs "$src" --lib-dir "$WASM_LIB"
  "$ULTRAC" build --native --target wasm --strip --deny-legacy-ptrs "$src" --lib-dir "$WASM_LIB" -o "$SCRATCH/$slug.wasm"
  cp "$src" "$SITE_DIR/examples/$slug/main.ultra"
  cp "$SCRATCH/$slug.wasm" "$WASM_DIR/examples/"
done

echo "==> [6/6] Compiling src/app.ultra -> wasm/app.wasm (zero-cc WebAssembly 1.0)"
"$ULTRAC" build --native --target wasm sites/ultra.leostera.dev/src/app.ultra -o "$WASM_DIR/app.wasm" --lib-dir "$WASM_LIB"

if [[ "$REBUILD_ALL" -eq 1 || ! -f "$WASM_DIR/checker.wasm" ]]; then
  echo "==> Rebuilding wasm/checker.wasm"
  (cd "$LIB_DIR" && "$ULTRAC" build --native --target wasm "std/checker.ultra" -o "$WASM_DIR/checker.wasm" --lib-dir .)
fi
if [[ "$REBUILD_ALL" -eq 1 || ! -f "$WASM_DIR/ultrac_compiler.wasm" ]]; then
  echo "==> Rebuilding wasm/ultrac_compiler.wasm"
  (cd "$LIB_DIR" && "$ULTRAC" build --native --target wasm "compiler/lib.ultra" -o "$WASM_DIR/ultrac_compiler.wasm" --lib-dir .)
fi

echo "==> Building the live WebAssembly examples"
mkdir -p "$WASM_DIR/examples"
# Non-S0-lib coreutils enforce --deny-legacy-ptrs directly; the remaining 8 import
# S0 lib/{fmt,encoding/zlib,std/utf8} and graduate once 554ad981 migrates S0 lib/**.
for slug in ultragrep ultrawc ultraawk ultrased ultrasort ultradb ultrasql ultramake; do
  "$ULTRAC" build --native --target wasi --strip --deny-legacy-ptrs "$REPO_ROOT/examples/$slug" --lib-dir "$LIB_DIR" -o "$SCRATCH/$slug.wasm"
  cp "$SCRATCH/$slug.wasm" "$WASM_DIR/examples/"
done
"$ULTRAC" build --native --target wasi --strip --deny-legacy-ptrs "$REPO_ROOT/examples/microgpt/main.ultra" --lib-dir "$LIB_DIR" -o "$SCRATCH/microgpt.wasm"
cp "$SCRATCH/microgpt.wasm" "$WASM_DIR/examples/"
for slug in ultrashasum ultragzip ultratar ultrajq ultrafind ultradiff ultracsv ultragit; do
  "$ULTRAC" build --native --target wasi --strip "$REPO_ROOT/examples/$slug" --lib-dir "$LIB_DIR" -o "$SCRATCH/$slug.wasm"
  cp "$SCRATCH/$slug.wasm" "$WASM_DIR/examples/"
done
bash "$SITE_DIR/build-tools.sh" --ultrac "$ULTRAC" --lib-dir "$LIB_DIR"
"$ULTRAC" build --native --target wasm --deny-legacy-ptrs examples/ashfall/main.ultra --lib-dir "$WASM_LIB" -o "$SCRATCH/ashfall.wasm"
cp "$SCRATCH/ashfall.wasm" "$WASM_DIR/examples/"
ARENA_EXPORTS=arena_web_start,arena_web_step,arena_web_tick,arena_web_resize,arena_web_result,arena_web_status,arena_web_status_len,arena_web_plan
for scene in fps rpg; do
  name=ultravesper
  if [[ "$scene" == rpg ]]; then name=ashfall-3d; fi
  "$ULTRAC" build --native --target wasm --strip --deny-legacy-ptrs --lib-dir "$LIB_DIR" \
    --wasm-exports "$ARENA_EXPORTS" "bench/showcases/native/$scene/web.ultra" -o "$SCRATCH/$name.wasm"
  cp "$SCRATCH/$name.wasm" "$WASM_DIR/examples/"
done
# Shaders are committed like the native replay films. Check regeneration
# when the optional offline shader compiler is present.
if [[ -n "${SLANGC:-}" ]]; then ULTRAC="$ULTRAC" bash bench/showcases/native/build-web.sh --check; fi
(cd "$SCRATCH" && "$ULTRAC" build --native --target wasm --deny-legacy-ptrs "ultraray/web.ultra" --lib-dir lib -o "$SCRATCH/ultraray.wasm")
cp "$SCRATCH/ultraray.wasm" "$WASM_DIR/examples/"
(cd "$MODEL_ZIP" && "$ULTRAC" build --native --target wasm --deny-legacy-ptrs "ultramodel/web.ultra" --lib-dir lib -o "$SCRATCH/ultramodel.wasm")
cp "$SCRATCH/ultramodel.wasm" "$WASM_DIR/examples/"

echo "==> Validating WebAssembly 1.0 artifacts (bun + node)"
for runtime in bun node; do
  if command -v "$runtime" >/dev/null 2>&1; then
    "$runtime" -e '
      const fs = require("node:fs");
      const directory = process.argv[1] + "/../examples";
      const examples = fs.readdirSync(directory, {withFileTypes:true}).filter(d=>d.isDirectory()).map(d=>"examples/"+d.name+".wasm");
      // Preserve the original 2D game and its historical asset path.
      const modules = examples.map(name => ({
        "examples/ashfall.wasm":"examples/ashfall-3d.wasm",
        "examples/ashfall-classic.wasm":"examples/ashfall.wasm"
      })[name] || name);
      if (examples.length !== 58 || new Set(modules).size !== examples.length) throw Error("Expected a module per example page");
      // Keep the browser boundary auditable. Standalone examples need no
      // host functions. CLI modules can only ask for the WASI calls we serve.
      const wasi = new Set([
        "args_sizes_get", "args_get", "environ_sizes_get", "environ_get",
        "fd_write", "fd_read", "fd_close", "fd_filestat_get", "fd_readdir",
        "fd_prestat_get", "fd_prestat_dir_name", "path_open", "path_filestat_get",
        "path_unlink_file", "path_remove_directory", "path_create_directory",
        "path_rename", "clock_time_get", "proc_exit"
      ]);
      const site = process.argv[1] + "/..";
      const directoryHtml = fs.readFileSync(directory + "/index.html", "utf8");
      for (const asset of ["stern.mp4", "poster.jpg"]) {
        if (!fs.statSync(directory + "/ultramodel/" + asset).size) throw Error("Empty UltraModel asset " + asset);
      }
      const displayNames = new Set();
      for (const name of examples) {
        const page = site + "/" + name.slice(0, -5) + "/index.html";
        const html = fs.readFileSync(page, "utf8");
        const label = html.match(/<h1>(Ultra[A-Z][a-zA-Z0-9]*(?: Classic)?)<\/h1>/)?.[1];
        const link = "href=\"/" + name.slice(0, -5) + "/\"><h3>" + label + "</h3>";
        if (!label || displayNames.has(label) || !directoryHtml.includes(link) || !html.includes("<title>" + label + " · ")) {
          throw Error("Missing, inconsistent or duplicate example name on " + page);
        }
        displayNames.add(label);
        const source = html.split("<summary>Browser source</summary>")[1]?.split("</details>")[0];
        if (html.includes("class=\"ex-mount sim\"")) {
          const folder = name.slice(0, -5);
          const input = folder + "/main.ultra";
          const program = fs.readFileSync(input);
          if (!program.equals(fs.readFileSync(site + "/" + input))) throw Error("Stale source " + input);
          const shared = /^use UltraEngine(?:\/|$)/m.test(program.toString());
          if (shared !== source?.includes("https://github.com/leostera/ultralang/tree/main/pkg/UltraEngine")) throw Error("Incorrect engine source link on " + label);
          if (!fs.statSync(site + "/" + folder + "/preview.jpg").size) throw Error("Missing preview " + label);
        }
        if (!source?.includes(".ultra\"")) throw Error("Missing Ultra source for " + page);
        for (const [, path] of source.matchAll(/href="(\/[^"]+)"/g)) {
          if (!fs.existsSync(site + path)) throw Error("Missing " + path + " on " + page);
        }
      }
      for (const f of ["app.wasm", "checker.wasm", "ultrac_compiler.wasm", "examples/console.wasm", ...modules]) {
        const bytes = fs.readFileSync(process.argv[1] + "/" + f);
        if (!WebAssembly.validate(bytes)) { console.error("INVALID WASM:", f); process.exit(1); }
        if (f.startsWith("examples/")) {
          const module = new WebAssembly.Module(bytes);
          const imports = WebAssembly.Module.imports(module);
          if (f === "examples/ultravesper.wasm" || f === "examples/ashfall-3d.wasm") {
            if (imports.length) throw Error(f + " must run without host imports");
            const exports = new Set(WebAssembly.Module.exports(module).map(entry=>entry.name));
            for (const op of ["memory","arena_web_start","arena_web_step","arena_web_status","arena_web_status_len","arena_web_plan"]) {
              if (!exports.has(op)) throw Error("Missing " + op + " for " + f);
            }
            const slug = f === "examples/ultravesper.wasm" ? "ultravesper" : "ashfall";
            for (const asset of ["assets/arena.js","assets/arena-gpu.js","assets/arena.css","assets/arena/display.wgsl","assets/arena/"+slug+".wgsl","examples/"+slug+"/preview.jpg","examples/"+slug+"/replay.mp4"]) {
              if (!fs.statSync(site+"/"+asset).size) throw Error("Empty asset " + asset);
            }
          }
          if (f === "examples/ultramodel.wasm") {
            if (imports.length) throw Error("UltraModel must run without host imports");
            const names = new Set(WebAssembly.Module.exports(module).map(entry=>entry.name));
            for (const name of ["memory", "web_build", "web_render", "web_width", "web_height", "web_pixels", "web_rows", "web_png", "web_png_size"]) {
              if (!names.has(name)) throw Error("Missing UltraModel export " + name);
            }
          }
          for (const host of imports) {
            if (host.kind !== "function" || host.module !== "wasi_snapshot_preview1" || !wasi.has(host.name)) {
              throw Error("Unexpected example import " + f + " " + host.module + "." + host.name);
            }
          }
        }
        console.log("  OK [" + process.argv[2] + "] " + f.padEnd(22) + " " + bytes.length + " bytes");
      }
    ' "$WASM_DIR" "$runtime"
  fi
done

if command -v node >/dev/null 2>&1; then
  node "$SITE_DIR/src/graphics/tests/simulations.mjs"
  node "$SITE_DIR/src/graphics/tests/studio.mjs"
  node "$SITE_DIR/src/graphics/tests/arcade.mjs"
  node "$SITE_DIR/src/graphics/tests/frame-clock.mjs"
fi

CF_ASSETS="$SITE_DIR/.cloudflare/output/v1/workers/default/assets"
if [[ -d "$CF_ASSETS" ]]; then
  echo "==> Syncing prebuilt Cloudflare assets ($CF_ASSETS)"
  rm -f "$CF_ASSETS/cosmic.js"
  rm -rf "$CF_ASSETS/examples" "$CF_ASSETS/changelog" "$CF_ASSETS/assets" "$CF_ASSETS/wasm/examples"
  mkdir -p "$CF_ASSETS/wasm" "$CF_ASSETS/benchmark" "$CF_ASSETS/benchmarks" "$CF_ASSETS/changelog" "$CF_ASSETS/examples"
  cp "$METRICS_JSON" "$SITE_DIR/_headers" "$SITE_DIR/index.html" "$SITE_DIR/styles.css" "$SITE_DIR/boot.js" "$SITE_DIR/install.sh" "$SITE_DIR/install.ps1" "$SITE_DIR/.assetsignore" "$CF_ASSETS/"
  mkdir -p "$CF_ASSETS/packages"
  cp "$SITE_DIR/packages/index.html" "$CF_ASSETS/packages/index.html"
  cp "$SITE_DIR/packages.css" "$SITE_DIR/benchmark.css" "$SITE_DIR/changelog.css" "$SITE_DIR/examples.css" "$SITE_DIR/tools-live.css" "$SITE_DIR/graphics.css" "$CF_ASSETS/"
  mkdir -p "$CF_ASSETS/assets"
  cp -R "$SITE_DIR/assets/." "$CF_ASSETS/assets/"
  cp "$SITE_DIR/benchmark/index.html" "$CF_ASSETS/benchmark/index.html"
  cp "$SITE_DIR/benchmarks/index.html" "$CF_ASSETS/benchmarks/index.html"
  cp -R "$SITE_DIR/changelog/." "$CF_ASSETS/changelog/"
  cp -R "$SITE_DIR/examples/." "$CF_ASSETS/examples/"
  cp -R "$WASM_DIR/examples" "$CF_ASSETS/wasm/"
  cp "$WASM_DIR/app.wasm" "$WASM_DIR/checker.wasm" "$WASM_DIR/ultrac_compiler.wasm" "$CF_ASSETS/wasm/"
fi

echo "==> Done! Pure-UltraLang site built cleanly."
