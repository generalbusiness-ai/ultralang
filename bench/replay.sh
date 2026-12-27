#!/usr/bin/env bash
# Recompute from raw records or rebuild all submitted source snapshots.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ULTRA:?set ULTRA to the absolute path of the verified native CLI}"
: "${ULTRA_ULTRAC:?set ULTRA_ULTRAC to the verified S3}"
export BENCH_NATIVE=${BENCH_NATIVE:-"$PWD/bench/macos.sh"}
work=${1:?bench/replay.sh NEW_ABSOLUTE_DIRECTORY [--submissions|--render]}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
work=$(cd "$work" && pwd -P)
export BENCH_WORK="$work" ULTRA_LIB_PATH="$PWD/lib"
native() { "$BENCH_NATIVE" "$@"; }
build() { native "$ULTRA" build --offline -q --lib-dir lib "$1" -o "$2"; }
r=bench/results
build bench/lab/report.ultra "$work/report"
build bench/fleet/report.ultra "$work/fleet-report"
native "$work/fleet-report" "$r/fleet.jsonl" > "$work/fleet.json"
build bench/agents/main.ultra "$work/agents"
native "$work/agents" tasks > "$work/tasks.json"
cmp "$work/tasks.json" "$r/agents/tasks.json"
native "$work/report" "$r/manifest.json" "$r/samples.jsonl" --fleet "$work/fleet.json" --history "$r/retain-swap.jsonl" "$r/restart-replay.jsonl" "$r/agents/"{ultra,go}/session.jsonl > "$work/current.json"
site=sites/ultra.leostera.dev
build "$site/src/bench_gen.ultra" "$work/bench-gen"
native "$work/bench-gen" "$work/benchmark.html" "$site/metrics.json" "$work/current.json"
build "$site/src/site_gen.ultra" "$work/site-gen"
native "$work/site-gen" "$work/index.html" "$site/metrics.json" "$work/current.json"
if [[ "${2:-}" == --render ]]; then exit 0; fi
cmp "$work/current.json" "$r/current.json"
cmp "$work/index.html" "$site/index.html"
for route in benchmark benchmarks; do cmp "$work/benchmark.html" "$site/$route/index.html"; done
echo "Published data, home page and both benchmark routes reproduced"
if [[ "${2:-}" == --submissions ]]; then
  for language in ultra go; do
    journal="$r/agents/$language/session.jsonl"
    for i in 1 2 3 4 5 6; do
      src="$work/$language-$i"
      mkdir "$src"
      cp "$r/agents/$language/$i.$language.txt" "$src/main.$language"
      hash=$(shasum -a 256 "$src/main.$language" | cut -d' ' -f1)
      sed -n "$((i+1))p" "$journal" | grep -qF "\"revision\":\"$hash\""
      if [[ "$language" == ultra ]]; then
        build "$src/main.ultra" "$src/app"
      else
        CGO_ENABLED=0 GOTOOLCHAIN=local GOPROXY=off go build -o "$src/app" "$src/main.go"
      fi
      native "$work/agents" check "$i" "$src/app" 31127
    done
  done
fi
