#!/usr/bin/env bash
# Setup, isolation and artifact journals. The Ultra driver owns every timer.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?use the absolute path to the verified native CLI}"
: "${ULTRA_ULTRAC:?set the verified S3}"
out=${1:?run.sh NEW_ABSOLUTE_DIRECTORY}
rounds=${ROUNDS:-100}
[[ "$out" == /* && ! -e "$out" && "$(uname -sm)" == "Darwin arm64" ]]
[[ "$rounds" =~ ^([1-9][0-9]{2}|1000)$ ]] || { echo "Expected 100 to 1000 measured rounds" >&2; exit 2; }
[[ -z "$(git status --porcelain)" ]] || { echo "Use a clean checkout" >&2; exit 2; }
rev=$(git rev-parse HEAD)
mkdir -m 700 "$out"
out=$(cd "$out" && pwd -P)
export BENCH_WORK="$out/work" ULTRA_LIB_PATH="$PWD/lib"
mkdir "$BENCH_WORK"
native() { bench/macos.sh "$@"; }
build() { native "$ULTRA" build --offline -q --lib-dir lib "bench/incremental/$1.ultra" -o "$BENCH_WORK/$1"; }
digest() { shasum -a 256 "$1" | cut -d' ' -f1; }
build main
build report
build manifest
native "$BENCH_WORK/manifest" "$rev" "$rounds" "$(date -u +%FT%TZ)" "$(sysctl -n machdep.cpu.brand_string)" \
  "$(uname -srm)" "$(digest "$ULTRA")" "$(digest "$ULTRA_ULTRAC")" "$(digest "$BENCH_WORK/main")" > "$out/manifest.json"
for ((i=0; i<=rounds; i++)); do
  echo "Round $i/$rounds" >&2
  tasks=(compiler studio)
  if ((i % 2)); then tasks=(studio compiler); fi
  for task in "${tasks[@]}"; do
    native "$BENCH_WORK/main" "$task" "$i" >> "$out/$task.jsonl"
  done
done
[[ "$rev" == "$(git rev-parse HEAD)" && -z "$(git status --porcelain)" ]]
native "$BENCH_WORK/report" "$out/manifest.json" "$out/compiler.jsonl" "$out/studio.jsonl" > "$out/report.tmp"
mv "$out/report.tmp" "$out/report.json"
echo "Validated $out/report.json" >&2
