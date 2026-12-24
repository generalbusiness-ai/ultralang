#!/bin/sh
# Use a verified native S3, at the repository root.
set -eu
s3=${1:?path to the native S3 compiler}
out=${2:?fresh output directory}
export ULTRA_LIB_PATH="$PWD/lib"
mkdir "$out"
src=examples/chain/lending
for suite in lib/study/*_test.ultra "$src/lending_test.ultra" "$src/study_test.ultra"; do
  "$s3" test --native "$suite" --lib-dir lib
done
for name in owner member shared; do
  "$s3" build --native --target wasm --no-capsule "$src/$name.ultra" \
    --lib-dir lib -o "$out/$name.wasm"
done
for name in holder_only pooled_old stateful silent notice needs_day side_edit notify compiled_study; do
  "$s3" build --native --target wasm --no-capsule "$src/tests/$name.ultra" \
    --lib-dir lib -o "$out/$name.wasm"
done
# First build the deliberately unchecked fixture above. The checked
# entry must then fail specifically because the same judge uses state.
if "$s3" build --native --target wasm --no-capsule "$src/tests/checked_stateful.ultra" \
  --lib-dir lib -o "$out/invalid.wasm" >"$out/effects.log" 2>&1; then
  echo 'Accepted a stateful judge through the checked entry' >&2
  exit 1
fi
if ! grep -q 'effect contract violated in checked_judge: .*judge requires effects(.*state)' "$out/effects.log"; then
  cat "$out/effects.log" >&2
  exit 1
fi
echo 'PASS checked_judge excludes register access'
node "$src/test.mjs" "$out"
node "$src/tests/history.mjs" "$out"
node "$src/pack.mjs" "$out"
