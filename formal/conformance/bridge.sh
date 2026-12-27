#!/usr/bin/env bash
# Run after building Ultra.Semantics.CheckedCoreWire.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?set ULTRA to the verified native CLI}"
: "${ULTRA_ULTRAC:?set ULTRA_ULTRAC to the verified S3}"
work=${1:?expected a new external output directory}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
work=$(cd "$work" && pwd -P)
export BENCH_WORK="$work"
cp formal/conformance/bridge_cases.ultra.inc "$work/cases.ultra"
cat formal/conformance/bridge.ultra.inc "$work/cases.ultra" > "$work/driver.ultra"
bench/macos.sh "$ULTRA" run "$work/driver.ultra" -- "$work/cases.ultra" > "$work/projections"
(cd formal && lake env lean -DwarningAsError=true --run conformance/CheckedBridge.lean "$work/projections")
