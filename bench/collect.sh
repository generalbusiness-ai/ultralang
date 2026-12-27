#!/usr/bin/env bash
# Collect every timing on the same checkout, one workload at a time.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ULTRA:?verified CLI}" "${ULTRA_ULTRAC:?verified S3}" "${JQ:?absolute path to jq}"
export BENCH_NATIVE=${BENCH_NATIVE:-"$PWD/bench/macos.sh"}
root=${1:?bench/collect.sh NEW_ABSOLUTE_DIRECTORY}
[[ "$root" == /* && ! -e "$root" && -z "$(git status --porcelain)" ]]
mkdir -m 700 "$root"
root=$(cd "$root" && pwd -P)
rev=$(git rev-parse HEAD)
export BENCH_WORK="$root/matrix"
mkdir "$BENCH_WORK"
"$BENCH_NATIVE" "$ULTRA" build --offline -q --lib-dir lib bench/fleet/main.ultra -o "$BENCH_WORK/fleet"
"$BENCH_NATIVE" "$BENCH_WORK/fleet" "$ULTRA" "$ULTRA_ULTRAC" "$BENCH_WORK/run" "$rev" matrix "${ROUNDS:-100}"
[[ "$(git rev-parse HEAD)" == "$rev" && -z "$(git status --porcelain)" ]]
bash bench/run.sh "$root/application" full
[[ "$(git rev-parse HEAD)" == "$rev" && -z "$(git status --porcelain)" ]]
bash bench/incremental/run.sh "$root/incremental"
[[ "$(git rev-parse HEAD)" == "$rev" && -z "$(git status --porcelain)" ]]

# Stage validated data separately, leaving the repository and old runs untouched.
mkdir "$root/results"
cp "$BENCH_WORK/run/results.jsonl" "$root/results/fleet.jsonl"
cp "$root/application/"{samples.jsonl,manifest.json,retain-swap.jsonl,restart-replay.jsonl} "$root/results/"
cp -R bench/results/agents "$root/results/agents"
mkdir "$root/results/incremental"
cp "$root/incremental/"{manifest.json,compiler.jsonl,studio.jsonl,report.json} "$root/results/incremental/"
BENCH_RESULTS="$root/results" bash bench/replay.sh "$root/render" --render
cp "$root/render/current.json" "$root/results/current.json"
echo "Review $root/results and $root/render before publishing."
