#!/bin/sh
# Builds all runtime/test code directly from S0; no Python, Rust, C, or linker.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../../.." && pwd)
SEED=${SEED:-/tmp/ultralang-bootstrap-v083-seed}
OUT=${OUT:-$(mktemp -d /private/tmp/ultraboot-native.XXXXXXXX)}
mkdir -p "$OUT"
case "$OUT/" in "$ROOT/"*) echo 'OUT must be outside the repository' >&2; exit 2;; esac
printf 'native validation output: %s\n' "$OUT"
"$SEED" build --native "$ROOT/tools/ultraboot/tests/native/driver.ultra" -o "$OUT/driver" --lib-dir "$ROOT/lib"
"$SEED" build --native "$ROOT/tools/ultraboot/tests/native/mutations.ultra" -o "$OUT/mutations" --lib-dir "$ROOT/lib"
"$SEED" build --native "$ROOT/tools/ultraboot/tests/native/helpers.ultra" -o "$OUT/helpers" --lib-dir "$ROOT/lib"
"$SEED" build --native "$ROOT/tools/ultraboot/tests/native/extended.ultra" -o "$OUT/extended" --lib-dir "$ROOT/lib"
PATH='' "$OUT/helpers"
"$SEED" build --native "$ROOT/examples/ultrac" -o "$OUT/ultrac" --lib-dir "$ROOT/lib"
"$OUT/ultrac" build --native --target all "$ROOT/examples/ultrac" -o "$OUT/fresh" --lib-dir "$ROOT/lib"
"$OUT/ultrac" build --native --trace --target all "$ROOT/examples/ultrac" -o "$OUT/traced" --lib-dir "$ROOT/lib"
: > "$OUT/results.txt"
for prefix in fresh traced; do
  target=0
  for name in macos-arm64 macos-x86_64 macos-universal linux-arm64 linux-x86_64 linux-riscv64 windows-x86_64.exe windows-arm64.exe; do
    PATH='' "$OUT/driver" "$target" "$OUT/$prefix-$name"
    PATH='' "$OUT/extended" "$target" "$OUT/$prefix-$name"
    # Separate pipeline-free invocation preserves failure status in POSIX sh.
    PATH='' "$OUT/mutations" "$target" "$OUT/$prefix-$name" > "$OUT/last.txt"
    printf '%s %s: ' "$prefix" "$name" >> "$OUT/results.txt"
    while IFS= read -r line; do printf '%s\n' "$line"; printf '%s\n' "$line" >> "$OUT/results.txt"; done < "$OUT/last.txt"
    target=$((target + 1))
  done
done
printf 'PASS: eight native targets, regular and traced compiler fixtures\n'
