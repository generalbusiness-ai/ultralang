#!/usr/bin/env bash
set -euo pipefail

# Deterministic Pure-UltraLang build for https://ultra.leostera.dev
# Zero `cc`, zero Node build tools — uses zero-`cc` self-hosted `ultrac` only.

SITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SITE_DIR/../.." && pwd)"
if [[ -n "${ULTRA_LIB_DIR:-}" && -d "$ULTRA_LIB_DIR" ]]; then
  LIB_DIR="$ULTRA_LIB_DIR"
elif [[ -d "$REPO_ROOT/lib" ]]; then
  LIB_DIR="$REPO_ROOT/lib"
else
  echo "error: UltraLang lib/ directory not found (set ULTRA_LIB_DIR=...)" >&2
  exit 1
fi
WASM_DIR="$SITE_DIR/wasm"
mkdir -p "$WASM_DIR"

# Select an explicitly verified ultraboot S3 or an explicitly installed ultrac.
# Never silently pick an old temporary compiler or a retired build directory.
ULTRAC="${ULTRAC_BIN:-$(command -v ultrac 2>/dev/null || true)}"

if [[ -z "$ULTRAC" || ! -x "$ULTRAC" ]]; then
  echo "error: zero-cc self-hosted 'ultrac' binary not found (set ULTRAC_BIN=...)" >&2
  exit 1
fi

echo "==> Using zero-cc ultrac: $ULTRAC"
echo "==> Using lib dir: $LIB_DIR"

echo "==> [1/6] Formally verifying src/app.ultra, src/bench_gen.ultra & src/examples_gen.ultra (exhaustive:true, ext:0)"
"$ULTRAC" check "$SITE_DIR/src/app.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/bench_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/examples_gen.ultra" --lib-dir "$LIB_DIR"

echo "==> [2/6] Running zero-cc native inline tests on site_gen.ultra, bench_gen.ultra, examples_gen.ultra & app.ultra"
"$ULTRAC" test --native "$SITE_DIR/src/site_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/bench_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/examples_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/app.ultra" --lib-dir "$LIB_DIR"

echo "==> [3/6] Generating index.html via pure-UltraLang src/site_gen.ultra (use web/html)"
SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/ultra_site.XXXXXX")"
GEN_BIN="$SCRATCH/site_gen"
BENCH_GEN_BIN="$SCRATCH/bench_gen"
EXAMPLES_GEN_BIN="$SCRATCH/examples_gen"
trap 'rm -rf "$SCRATCH"' EXIT
"$ULTRAC" build --native "$SITE_DIR/src/site_gen.ultra" -o "$GEN_BIN" --lib-dir "$LIB_DIR"
"$GEN_BIN" "$SITE_DIR/index.html"

echo "==> [4/6] Generating /benchmark & /benchmarks via pure-UltraLang src/bench_gen.ultra (use web/html)"
mkdir -p "$SITE_DIR/benchmark" "$SITE_DIR/benchmarks"
"$ULTRAC" build --native "$SITE_DIR/src/bench_gen.ultra" -o "$BENCH_GEN_BIN" --lib-dir "$LIB_DIR"
"$BENCH_GEN_BIN" "$SITE_DIR/benchmark/index.html"
cp "$SITE_DIR/benchmark/index.html" "$SITE_DIR/benchmarks/index.html"

echo "==> [5/6] Generating /examples & all subpages via pure-UltraLang src/examples_gen.ultra (use web/html)"
mkdir -p "$SITE_DIR/examples"
for slug in \
  ultrac ultra ultraboot \
  ultragrep ultrashasum ultrawc ultragzip ultratar ultrajq ultraawk ultrafind ultrased ultrasort ultradiff ultracsv \
  ultradb ultrasql ultragit ultramake \
  ultrahttp_actors ultrakv_otp \
  ultraray ultramodel ashfall galaga doomlike asteroids tetris snake synth_seq life_studio; do
  mkdir -p "$SITE_DIR/examples/$slug"
done
# The public copy and the downloadable example use the same Ultra sources.
RAY="$REPO_ROOT/examples/ultraray"
RAY_OUT="$SITE_DIR/examples/ultraray"
# Both projects import encoding/zlib. Include it so the extracted examples
# build outside a checkout, without a preconfigured library path.
cp "$RAY/"*.ultra "$RAY/"*.bin "$LIB_DIR/encoding/zlib.ultra" "$RAY_OUT/"
mkdir -p "$SCRATCH/ultraray/tools" "$SCRATCH/lib/encoding"
cp "$LIB_DIR/encoding/zlib.ultra" "$SCRATCH/lib/encoding/"
cp "$RAY/"*.ultra "$RAY/README.md" "$SCRATCH/ultraray/"
cp "$RAY/tools/pack.ultra" "$SCRATCH/ultraray/tools/"
"$ULTRAC" test --native "$SCRATCH/ultraray/tests.ultra" --lib-dir "$SCRATCH/lib"
"$ULTRAC" build --native "$SCRATCH/ultraray/main.ultra" --lib-dir "$SCRATCH/lib" -o "$SCRATCH/ray"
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
cp "$LIB_DIR/encoding/zlib.ultra" "$MODEL_ZIP/lib/encoding/"
"$ULTRAC" test --native "$MODEL_ZIP/ultramodel/tests.ultra" --lib-dir "$MODEL_ZIP/lib"
(
  cd "$MODEL_ZIP"
  export TZ=UTC
  files=(ultramodel/*.ultra ultramodel/README.md ultraray/*.ultra lib/encoding/zlib.ultra)
  touch -t 200001010000 "${files[@]}"
  zip -q -X -9 ultramodel.zip "${files[@]}"
)
cp "$MODEL_ZIP/ultramodel.zip" "$MODEL_OUT/"

"$ULTRAC" test --native "$REPO_ROOT/examples/ashfall/main.ultra" --lib-dir "$LIB_DIR"
cp "$REPO_ROOT/examples/ashfall/main.ultra" "$SITE_DIR/examples/ashfall/main.ultra"
"$ULTRAC" build --native "$SITE_DIR/src/examples_gen.ultra" -o "$EXAMPLES_GEN_BIN" --lib-dir "$LIB_DIR"
"$EXAMPLES_GEN_BIN" "$SITE_DIR/examples"

echo "==> [6/6] Compiling src/app.ultra -> wasm/app.wasm (zero-cc WebAssembly 1.0)"
"$ULTRAC" build --native --target wasm "$SITE_DIR/src/app.ultra" -o "$WASM_DIR/app.wasm" --lib-dir "$LIB_DIR"

if [[ "${1:-}" == "--all" || ! -f "$WASM_DIR/checker.wasm" ]]; then
  echo "==> Rebuilding wasm/checker.wasm"
  "$ULTRAC" build --native --target wasm "$LIB_DIR/std/checker.ultra" -o "$WASM_DIR/checker.wasm" --lib-dir "$LIB_DIR"
fi
if [[ "${1:-}" == "--all" || ! -f "$WASM_DIR/ultrac_compiler.wasm" ]]; then
  echo "==> Rebuilding wasm/ultrac_compiler.wasm"
  "$ULTRAC" build --native --target wasm "$LIB_DIR/compiler/lib.ultra" -o "$WASM_DIR/ultrac_compiler.wasm" --lib-dir "$LIB_DIR"
fi

echo "==> Building the live WebAssembly examples"
mkdir -p "$WASM_DIR/examples"
for slug in ultragrep ultrashasum ultrawc ultragzip ultratar ultrajq ultraawk ultrafind ultrased ultrasort ultradiff ultracsv ultradb ultrasql ultragit ultramake; do
  "$ULTRAC" build --native --target wasi --strip "$REPO_ROOT/examples/$slug" --lib-dir "$LIB_DIR" -o "$SCRATCH/$slug.wasm"
  cp "$SCRATCH/$slug.wasm" "$WASM_DIR/examples/"
done
ULTRAC_BIN="$ULTRAC" ULTRA_LIB_DIR="$LIB_DIR" bash "$SITE_DIR/build-tools.sh"
ULTRAC_BIN="$ULTRAC" ULTRA_LIB_DIR="$LIB_DIR" bash "$SITE_DIR/build-graphics.sh"
"$ULTRAC" build --native --target wasm "$REPO_ROOT/examples/ashfall/main.ultra" --lib-dir "$LIB_DIR" -o "$SCRATCH/ashfall.wasm"
cp "$SCRATCH/ashfall.wasm" "$WASM_DIR/examples/"
"$ULTRAC" build --native --target wasm "$RAY/web.ultra" --lib-dir "$LIB_DIR" -o "$SCRATCH/ultraray.wasm"
cp "$SCRATCH/ultraray.wasm" "$WASM_DIR/examples/"
"$ULTRAC" build --native --target wasm "$MODEL/web.ultra" --lib-dir "$LIB_DIR" -o "$SCRATCH/ultramodel.wasm"
cp "$SCRATCH/ultramodel.wasm" "$WASM_DIR/examples/"

echo "==> Validating WebAssembly 1.0 artifacts (bun + node)"
for runtime in bun node; do
  if command -v "$runtime" >/dev/null 2>&1; then
    "$runtime" -e '
      const fs = require("node:fs");
      const directory = process.argv[1] + "/../examples";
      const examples = fs.readdirSync(directory, {withFileTypes:true}).filter(d=>d.isDirectory()).map(d=>"examples/"+d.name+".wasm");
      if (examples.length !== 31) throw Error("Expected a module per example page");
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
        const label = html.match(/<h1>(Ultra[A-Z][a-zA-Z0-9]*)<\/h1>/)?.[1];
        const link = "href=\"/" + name.slice(0, -5) + "/\"><h3>" + label + "</h3>";
        if (!label || displayNames.has(label) || !directoryHtml.includes(link) || !html.includes("<title>" + label + " · ")) {
          throw Error("Missing, inconsistent or duplicate example name on " + page);
        }
        displayNames.add(label);
        const source = html.split("<summary>Browser source</summary>")[1]?.split("</details>")[0];
        if (!source?.includes(".ultra\"")) throw Error("Missing Ultra source for " + page);
        for (const [, path] of source.matchAll(/href="(\/[^"]+)"/g)) {
          if (!fs.existsSync(site + path)) throw Error("Missing " + path + " on " + page);
        }
      }
      for (const f of ["app.wasm", "checker.wasm", "ultrac_compiler.wasm", "examples/console.wasm", ...examples]) {
        const bytes = fs.readFileSync(process.argv[1] + "/" + f);
        if (!WebAssembly.validate(bytes)) { console.error("INVALID WASM:", f); process.exit(1); }
        if (f.startsWith("examples/")) {
          const module = new WebAssembly.Module(bytes);
          const imports = WebAssembly.Module.imports(module);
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

CF_ASSETS="$SITE_DIR/.cloudflare/output/v1/workers/default/assets"
if [[ -d "$CF_ASSETS" ]]; then
  echo "==> Syncing prebuilt Cloudflare assets ($CF_ASSETS)"
  rm -f "$CF_ASSETS/cosmic.js"
  rm -rf "$CF_ASSETS/examples" "$CF_ASSETS/assets" "$CF_ASSETS/wasm/examples"
  mkdir -p "$CF_ASSETS/wasm" "$CF_ASSETS/benchmark" "$CF_ASSETS/benchmarks" "$CF_ASSETS/examples"
  cp "$SITE_DIR/_headers" "$SITE_DIR/index.html" "$SITE_DIR/styles.css" "$SITE_DIR/boot.js" "$SITE_DIR/install.sh" "$SITE_DIR/install.ps1" "$SITE_DIR/.assetsignore" "$CF_ASSETS/"
  cp "$SITE_DIR/benchmark.css" "$SITE_DIR/examples.css" "$SITE_DIR/tools-live.css" "$SITE_DIR/graphics.css" "$CF_ASSETS/"
  mkdir -p "$CF_ASSETS/assets"
  cp -R "$SITE_DIR/assets/." "$CF_ASSETS/assets/"
  cp "$SITE_DIR/benchmark/index.html" "$CF_ASSETS/benchmark/index.html"
  cp "$SITE_DIR/benchmarks/index.html" "$CF_ASSETS/benchmarks/index.html"
  cp -R "$SITE_DIR/examples/." "$CF_ASSETS/examples/"
  cp -R "$WASM_DIR/examples" "$CF_ASSETS/wasm/"
  cp "$WASM_DIR/app.wasm" "$WASM_DIR/checker.wasm" "$WASM_DIR/ultrac_compiler.wasm" "$CF_ASSETS/wasm/"
fi

echo "==> Done! Pure-UltraLang site built cleanly."
