#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?set the absolute path to the verified native CLI}"
: "${ULTRA_ULTRAC:?set the verified S3}"
work=${1:?replay.sh NEW_ABSOLUTE_DIRECTORY [RESULTS_DIRECTORY]}
data=${2:-bench/results/incremental}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
export BENCH_WORK="$(cd "$work" && pwd -P)" ULTRA_LIB_PATH="$PWD/lib"
bench/macos.sh "$ULTRA" build --offline -q --lib-dir lib bench/incremental/report.ultra -o "$BENCH_WORK/report"
bench/macos.sh "$BENCH_WORK/report" "$data/manifest.json" "$data/compiler.jsonl" "$data/studio.jsonl" > "$work/report.json"
cmp "$work/report.json" "$data/report.json"
echo "Reproduced the incremental build report"
