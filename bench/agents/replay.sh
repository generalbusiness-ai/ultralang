#!/usr/bin/env bash
# Rebuild every archived submission and exercise the cumulative protocol.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?verified CLI}" "${ULTRA_ULTRAC:?verified S3}"
export BENCH_NATIVE=${BENCH_NATIVE:-"$PWD/bench/macos.sh"}
work=${1:?bench/agents/replay.sh NEW_ABSOLUTE_DIRECTORY}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
work=$(cd "$work" && pwd -P)
export BENCH_WORK="$work" ULTRA_LIB_PATH="$PWD/lib"
native() { "$BENCH_NATIVE" "$@"; }
build() { native "$ULTRA" build --offline -q --lib-dir lib "$1" -o "$2"; }
r=${BENCH_RESULTS:-bench/results}
build bench/agents/main.ultra "$work/agents"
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
    native "$work/agents" validate "$i" "$src/app" 31127 100 "$language" "$hash" >> "$work/validation.jsonl"
  done
done
cat "$work/validation.jsonl"
