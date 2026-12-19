#!/usr/bin/env bash
set -euo pipefail

# Reproducibly rebuilds all 3 live WebAssembly artifacts for ultra.leostera.dev
# using zero-`cc` self-hosted `ultrac build --native --target wasm`.

SITE_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SITE_DIR/../.." && pwd)"
STD_DIR="$REPO_ROOT/std"
WASM_DIR="$SITE_DIR/wasm"
mkdir -p "$WASM_DIR"

# Locate zero-`cc` self-hosted `ultrac` binary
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
echo "==> Running inline tests on site_engine.ultra..."
"$ULTRAC" test --native "$SITE_DIR/ultra/site_engine.ultra" --std-dir "$STD_DIR"

echo "==> [1/3] Compiling site_engine.ultra (ext:0, use std/dst) -> wasm/site_engine.wasm"
"$ULTRAC" build --native --target wasm \
  "$SITE_DIR/ultra/site_engine.ultra" \
  -o "$WASM_DIR/site_engine.wasm" \
  --std-dir "$STD_DIR"

echo "==> [2/3] Compiling std/checker.ultra -> wasm/checker.wasm"
"$ULTRAC" build --native --target wasm \
  "$STD_DIR/checker.ultra" \
  -o "$WASM_DIR/checker.wasm" \
  --std-dir "$STD_DIR"

echo "==> [3/3] Compiling std/ultra.ultra (std/compiler/) -> wasm/ultrac_compiler.wasm"
"$ULTRAC" build --native --target wasm \
  "$STD_DIR/ultra.ultra" \
  -o "$WASM_DIR/ultrac_compiler.wasm" \
  --std-dir "$STD_DIR"

echo "==> Validating all 3 WebAssembly 1.0 binaries..."
if command -v bun >/dev/null 2>&1; then
  bun -e '
    import { readFileSync } from "node:fs";
    const files = ["site_engine.wasm", "checker.wasm", "ultrac_compiler.wasm"];
    for (const f of files) {
      const p = process.argv[1] + "/" + f;
      const bytes = readFileSync(p);
      if (!WebAssembly.validate(bytes)) {
        console.error("INVALID WASM:", f);
        process.exit(1);
      }
      const mod = await WebAssembly.instantiate(bytes);
      const exCount = Object.keys(mod.instance.exports).length;
      console.log(`  OK  ${f.padEnd(22)} ${(bytes.length / 1024).toFixed(1).padStart(7)} KB  (${bytes.length} bytes, ${exCount} exports)`);
    }
  ' "$WASM_DIR"
elif command -v node >/dev/null 2>&1; then
  node -e '
    const fs = require("node:fs");
    (async () => {
      for (const f of ["site_engine.wasm", "checker.wasm", "ultrac_compiler.wasm"]) {
        const bytes = fs.readFileSync(process.argv[1] + "/" + f);
        if (!WebAssembly.validate(bytes)) { console.error("INVALID WASM:", f); process.exit(1); }
        const mod = await WebAssembly.instantiate(bytes);
        console.log("  OK ", f, bytes.length, "bytes,", Object.keys(mod.instance.exports).length, "exports");
      }
    })();
  ' "$WASM_DIR"
fi

echo "==> Done! All 3 zero-cc WASM modules built & validated in $WASM_DIR"
