#!/bin/sh
# macOS supplemental regression, not a replacement for the three-host CI proof.
set -eu
if [ "$#" -ne 3 ]; then
  echo 'usage: sh run-alloc-oom.sh ABS_VERIFIED_S3 ABS_SUPPLEMENTAL_SB ABS_NEW_OUT' >&2
  exit 2
fi
producer=$1
profile=$2
out=$3
for path in "$producer" "$profile" "$out"; do
  case "$path" in /*) ;; *) echo 'all paths must be absolute' >&2; exit 2;; esac
done
[ "$(uname -s):$(uname -m)" = Darwin:arm64 ] || {
  echo 'this launch adapter requires macOS ARM64 Seatbelt' >&2; exit 2;
}
root=$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)
mkdir "$out" # Existing evidence must never be overwritten.
git -C "$root" rev-parse HEAD > "$out/source-head.txt"
git -C "$root" status --porcelain > "$out/source-status.txt"
git -C "$root" diff -- lib/compiler/wasm.ultra > "$out/allocator.diff"
cp "$profile" "$out/confinement.sb"
# Independent setup/evidence utilities stay outside the compilation sandbox.
(cd "$root" && git ls-files -z --cached --others --exclude-standard | xargs -0 /usr/bin/shasum -a 256) > "$out/source-files.sha256"
/usr/bin/shasum -a 256 "$producer" "$profile" "$root/bootstrap/seed.json" > "$out/retained-inputs.sha256"

confined() {
  label=$1; shift
  printf '%s\n' /usr/bin/env -i PATH= /usr/bin/sandbox-exec -f "$profile" "$@" > "$out/$label.argv"
  if /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$profile" "$@" > "$out/$label.log" 2>&1; then
    printf '0\n' > "$out/$label.exit-code"
  else
    code=$?
    printf '%s\n' "$code" > "$out/$label.exit-code"
    return "$code"
  fi
}
confined producer-build "$producer" build --native --target macos-arm64 \
  --lib-dir "$root/lib" "$root/examples/ultrac" -o "$out/ultrac"
for target in wasm wasi; do
  confined "$target-build" "$out/ultrac" build --native --target "$target" \
    --lib-dir "$root/lib" "$root/tests/wasm_alloc_oom/alloc_oom_$target.ultra" -o "$out/$target.wasm"
done
/usr/bin/shasum -a 256 "$out/ultrac" "$out/wasm.wasm" "$out/wasi.wasm" > "$out/generated-artifacts.sha256"
# Independent runtime oracle runs OUTSIDE the compiler confinement. No host
# compiler/interpreter is granted to any Ultra compilation subprocess.
printf '%s\n' node "$root/tests/wasm_alloc_oom/run-bounded-alloc-oom.mjs" \
  "$out/wasm.wasm" "$out/wasi.wasm" "$out/oracle" > "$out/oracle.argv"
if node "$root/tests/wasm_alloc_oom/run-bounded-alloc-oom.mjs" \
  "$out/wasm.wasm" "$out/wasi.wasm" "$out/oracle" > "$out/oracle.log" 2>&1; then
  printf '0\n' > "$out/exit-code.txt"
else
  code=$?
  printf '%s\n' "$code" > "$out/exit-code.txt"
  exit "$code"
fi
