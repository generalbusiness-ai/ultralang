#!/usr/bin/env bash
# Run after building Ultra.Semantics.CheckedCoreWire.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?set ULTRA to the verified native CLI}"
: "${ULTRA_ULTRAC:?set ULTRA_ULTRAC to the verified S3}"
work=${1:?expected a new absolute output directory}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
work=$(cd "$work" && pwd -P)
export BENCH_WORK="$work"
(cd formal && lake env lean -DwarningAsError=true --run conformance/CheckedCore.lean "$work")
[[ $(wc -l < "$work/expected") -eq 4915 ]]
cp formal/conformance/checkedcore.ultra.inc "$work/driver.ultra"
bench/macos.sh "$ULTRA" run "$work/driver.ultra" -- "$work/programs" > "$work/actual"
cmp "$work/expected" "$work/actual"
echo 'Native core verification matched the Lean wire checker'
