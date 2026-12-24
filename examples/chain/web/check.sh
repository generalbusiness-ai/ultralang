#!/bin/sh
# Run at the checkout root with a verified S3 and a fresh output directory.
set -eu
s3=${1:?path to the native S3 compiler}
out=${2:?new output directory}
export ULTRA_LIB_PATH="$PWD/lib"
mkdir "$out"
for name in booth compiler receipts; do
  "$s3" build --native --target wasm --no-capsule "examples/chain/$name/main.ultra" \
    --lib-dir lib -o "$out/$name.wasm"
done
"$s3" build --native --target wasm --no-capsule examples/chain/tests/stateful_office.ultra \
  --lib-dir lib -o "$out/stateful_office.wasm"
node examples/chain/web/test.mjs "$out/booth.wasm" "$out/compiler.wasm" "$out/receipts.wasm" "$out/stateful_office.wasm"
node examples/chain/web/pack.mjs "$out/booth.wasm" "$out/compiler.wasm" "$out/Third-seat.html"
