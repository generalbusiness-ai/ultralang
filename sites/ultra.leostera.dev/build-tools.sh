#!/usr/bin/env bash
set -euo pipefail

# Rebuild just the browser toolchain and service demos with the same verified
# compiler as the site build. Keep all outputs until every module has compiled.
site="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$site/../.." && pwd)"
lib="${ULTRA_LIB_DIR:-${ULTRA_LIB_PATH:-$repo/lib}}"
compiler="${ULTRAC_BIN:-${ULTRAC:-$(command -v ultrac || true)}}"
if [[ ! -x "$compiler" || ! -d "$lib" ]]; then
  echo 'Set ULTRAC_BIN to a verified ultrac and ULTRA_LIB_DIR to lib/.' >&2
  exit 1
fi

tmp="$(mktemp -d "${TMPDIR:-/tmp}/ultra-web-tools.XXXXXX")"
trap 'rm -rf "$tmp"' EXIT
"$compiler" test --native "$site/src/tools-live/tests.ultra" --lib-dir "$lib"
# The two command-line tools receive argv, stdout and local files via WASI.
for slug in ultra ultrac; do
  "$compiler" build --native --target wasi --strip "$repo/examples/$slug/main.ultra" \
    --lib-dir "$lib" -o "$tmp/$slug.wasm"
done
# These adapters only import the actual routines needed in the browser.
for slug in console ultraboot ultrahttp_actors ultrakv_otp; do
  "$compiler" build --native --target wasm --strip "$site/src/tools-live/$slug.ultra" \
    --lib-dir "$lib" -o "$tmp/$slug.wasm"
done
mkdir -p "$site/wasm/examples"
cp "$tmp"/*.wasm "$site/wasm/examples/"
# Ship the exact browser adapter sources linked from the live examples.
mkdir -p "$site/assets/tools-live"
for name in console invoke buffers http ultraboot ultrahttp_actors ultrakv_otp; do
  cp "$site/src/tools-live/$name.ultra" "$site/assets/tools-live/"
done
