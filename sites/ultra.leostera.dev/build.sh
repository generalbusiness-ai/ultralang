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

ULTRAC="${ULTRAC_BIN:-}"
if [[ -z "$ULTRAC" ]]; then
  for cand in \
    "$(command -v ultrac 2>/dev/null || true)" \
    "/tmp/ultrac_native_s3" \
    "/tmp/ultrac_native_s2" \
    "$REPO_ROOT/target/release/ultrac"; do
    if [[ -n "$cand" && -x "$cand" ]]; then
      ULTRAC="$cand"
      break
    fi
  done
fi

if [[ -z "$ULTRAC" || ! -x "$ULTRAC" ]]; then
  echo "error: zero-cc self-hosted 'ultrac' binary not found (set ULTRAC_BIN=...)" >&2
  exit 1
fi

echo "==> Using zero-cc ultrac: $ULTRAC"
echo "==> Using lib dir: $LIB_DIR"

echo "==> [1/5] Formally verifying src/app.ultra & src/bench_gen.ultra (exhaustive:true, ext:0)"
"$ULTRAC" check "$SITE_DIR/src/app.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" check "$SITE_DIR/src/bench_gen.ultra" --lib-dir "$LIB_DIR"

echo "==> [2/5] Running zero-cc native inline tests on site_gen.ultra, bench_gen.ultra & app.ultra"
"$ULTRAC" test --native "$SITE_DIR/src/site_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/bench_gen.ultra" --lib-dir "$LIB_DIR"
"$ULTRAC" test --native "$SITE_DIR/src/app.ultra" --lib-dir "$LIB_DIR"

echo "==> [3/5] Generating index.html via pure-UltraLang src/site_gen.ultra (use web/html)"
GEN_BIN="$(mktemp -t ultra_site_gen.XXXXXX)"
BENCH_GEN_BIN="$(mktemp -t ultra_bench_gen.XXXXXX)"
trap 'rm -f "$GEN_BIN" "$BENCH_GEN_BIN"' EXIT
"$ULTRAC" build --native "$SITE_DIR/src/site_gen.ultra" -o "$GEN_BIN" --lib-dir "$LIB_DIR"
"$GEN_BIN" "$SITE_DIR/index.html"

echo "==> [4/5] Generating /benchmark & /benchmarks via pure-UltraLang src/bench_gen.ultra (use web/html)"
mkdir -p "$SITE_DIR/benchmark" "$SITE_DIR/benchmarks"
"$ULTRAC" build --native "$SITE_DIR/src/bench_gen.ultra" -o "$BENCH_GEN_BIN" --lib-dir "$LIB_DIR"
"$BENCH_GEN_BIN" "$SITE_DIR/benchmark/index.html"
cp "$SITE_DIR/benchmark/index.html" "$SITE_DIR/benchmarks/index.html"

echo "==> [5/5] Compiling src/app.ultra -> wasm/app.wasm (zero-cc WebAssembly 1.0)"
"$ULTRAC" build --native --target wasm "$SITE_DIR/src/app.ultra" -o "$WASM_DIR/app.wasm" --lib-dir "$LIB_DIR"

if [[ "${1:-}" == "--all" || ! -f "$WASM_DIR/checker.wasm" ]]; then
  echo "==> Rebuilding wasm/checker.wasm"
  "$ULTRAC" build --native --target wasm "$LIB_DIR/std/checker.ultra" -o "$WASM_DIR/checker.wasm" --lib-dir "$LIB_DIR"
fi
if [[ "${1:-}" == "--all" || ! -f "$WASM_DIR/ultrac_compiler.wasm" ]]; then
  echo "==> Rebuilding wasm/ultrac_compiler.wasm"
  "$ULTRAC" build --native --target wasm "$LIB_DIR/compiler/lib.ultra" -o "$WASM_DIR/ultrac_compiler.wasm" --lib-dir "$LIB_DIR"
fi

echo "==> Validating WebAssembly 1.0 artifacts (bun + node)"
for runtime in bun node; do
  if command -v "$runtime" >/dev/null 2>&1; then
    "$runtime" -e '
      const fs = require("node:fs");
      for (const f of ["app.wasm", "checker.wasm", "ultrac_compiler.wasm"]) {
        const bytes = fs.readFileSync(process.argv[1] + "/" + f);
        if (!WebAssembly.validate(bytes)) { console.error("INVALID WASM:", f); process.exit(1); }
        console.log("  OK [" + process.argv[2] + "] " + f.padEnd(22) + " " + bytes.length + " bytes");
      }
    ' "$WASM_DIR" "$runtime"
  fi
done

CF_ASSETS="$SITE_DIR/.cloudflare/output/v1/workers/default/assets"
if [[ -d "$CF_ASSETS" ]]; then
  echo "==> Syncing prebuilt Cloudflare assets ($CF_ASSETS)"
  rm -f "$CF_ASSETS/cosmic.js"
  mkdir -p "$CF_ASSETS/wasm" "$CF_ASSETS/benchmark" "$CF_ASSETS/benchmarks"
  cp "$SITE_DIR/index.html" "$SITE_DIR/styles.css" "$SITE_DIR/boot.js" "$SITE_DIR/install.sh" "$SITE_DIR/install.ps1" "$SITE_DIR/.assetsignore" "$CF_ASSETS/"
  cp "$SITE_DIR/benchmark/index.html" "$CF_ASSETS/benchmark/index.html"
  cp "$SITE_DIR/benchmarks/index.html" "$CF_ASSETS/benchmarks/index.html"
  cp "$WASM_DIR/app.wasm" "$WASM_DIR/checker.wasm" "$WASM_DIR/ultrac_compiler.wasm" "$CF_ASSETS/wasm/"
fi

echo "==> Done! Pure-UltraLang site built cleanly."
