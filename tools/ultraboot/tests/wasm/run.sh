#!/bin/sh
# All generated binaries, modules and proof remain outside the checkout.
set -eu
here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH= cd -- "$here/../../../.." && pwd)
seed=${ULTRABOOT_SEED:-/tmp/ultralang-bootstrap-v083-seed}
out=$(mktemp -d /private/tmp/ultraboot-wasm.XXXXXX)
printf '%s\n' "$out"
"$seed" build --native "$here/driver.ultra" -o "$out/driver" --lib-dir "$root/lib"
"$seed" build --native "$here/fixtures.ultra" -o "$out/fixtures" --lib-dir "$root/lib"
"$seed" build --native "$here/compiler_abi.ultra" -o "$out/compiler-abi" --lib-dir "$root/lib"
"$seed" build --native --target wasm "$here/hello.ultra" -o "$out/fresh.wasm" --lib-dir "$root/lib"
"$seed" build --native --target wasi "$here/hello.ultra" -o "$out/fresh.wasi.wasm" --lib-dir "$root/lib"
env -i PATH="" "$out/driver" "$out/fresh.wasm" 0 > "$out/wasm.txt"
env -i PATH="" "$out/driver" "$out/fresh.wasi.wasm" 1 > "$out/wasi.txt"
env -i PATH="" "$out/fixtures" "$out/fresh.wasm" "$out/fresh.wasi.wasm" > "$out/results.txt"
# Also exercise thousands of functions and multi-megabyte metadata/capsules.
"$seed" build --native --target wasm "$root/examples/ultrac" -o "$out/compiler.wasm" --lib-dir "$root/lib"
"$seed" build --native --target wasi "$root/examples/ultrac" -o "$out/compiler.wasi.wasm" --lib-dir "$root/lib"
env -i PATH="" "$out/driver" "$out/compiler.wasm" 0 > "$out/compiler-wasm.txt"
env -i PATH="" "$out/driver" "$out/compiler.wasi.wasm" 1 > "$out/compiler-wasi.txt"
env -i PATH="" "$out/driver" "$out/compiler.wasi.wasm" 2 > "$out/compiler-wasi-abi.txt"
env -i PATH="" "$out/compiler-abi" "$out/compiler.wasi.wasm" "$out/fresh.wasi.wasm" "$out/fresh.wasm" > "$out/compiler-abi-results.txt"
printf 'WASM/WASI fixtures passed; proof: %s/results.txt\n' "$out"
