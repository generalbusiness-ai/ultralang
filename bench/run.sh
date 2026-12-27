#!/usr/bin/env bash
# Setup and confinement only. All timers, inputs, checks and aggregates are Ultra.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ULTRA:?absolute path to the verified native CLI}"
: "${ULTRA_ULTRAC:?absolute path to the verified S3}"
export BENCH_NATIVE=${BENCH_NATIVE:-"$PWD/bench/macos.sh"}
out=${1:?bench/run.sh NEW_ABSOLUTE_DIRECTORY [full|toolchain|correctness|runtime|evolution]}
mode=${2:-full}
case "$mode" in full|toolchain|correctness|runtime|evolution) ;; *) exit 2;; esac
[[ "$out" == /* && ! -e "$out" && "$ULTRA" == /* && "$ULTRA_ULTRAC" == /* && "$BENCH_NATIVE" == /* ]]
[[ -z "$(git status --porcelain)" ]] || { echo "Run from a clean commit" >&2; exit 1; }
mkdir -m 700 "$out"
out=$(cd "$out" && pwd -P)
work="$out/work"
export BENCH_WORK="$work"
mkdir -p "$work/cache"
export ULTRA_LIB_PATH="$PWD/lib" XDG_CACHE_HOME="$work/cache"
native() { "$BENCH_NATIVE" "$@"; }
build() { native "$ULTRA" build --offline -q --lib-dir lib "$1" -o "$work/$2"; }
digest() { shasum -a 256 "$1" | cut -d' ' -f1; }
n=${ROUNDS:-7}
fast=${FAST_ROUNDS:-20}
jv= jh= bv= bh=
case "$mode" in
  full|runtime)
    : "${JQ:?absolute path to jq}"
    [[ "$JQ" == /* ]]
    jv=$(native "$JQ" --version)
    jh=$(digest "$JQ")
    if [[ -n "${BJQ:-}" ]]; then
      [[ "$BJQ" == /* ]]
      bv=$(native "$BJQ" --version)
      bh=$(digest "$BJQ")
    fi
    build examples/ultrajq ultrajq
    ;;
esac
case "$mode" in
  full|toolchain)
    # Edit disposable copies, even if a run fails or is interrupted.
    cp -R examples/ultrac pkg/UltraStudio "$work"
    sed 's/standalone self-hosted/standalone revised/' examples/ultrac/main.ultra > "$work/ultrac/main.ultra"
    sed 's/then 10 else 250/then 10 else 240/' pkg/UltraStudio/main.ultra > "$work/UltraStudio/main.ultra"
    for file in examples/ultrac pkg/UltraStudio; do
      if cmp -s "$file/main.ultra" "$work/${file##*/}/main.ultra"; then echo "Missing edit in $file" >&2; exit 1; fi
    done
    ;;
esac
cp bench/lab/broken-invariant.fixture "$work/inv.ultra"
cp bench/lab/invalid-effect.fixture "$work/effect.ultra"
build bench/lab/main.ultra run
build bench/lab/report.ultra report
build bench/lab/manifest.ultra manifest
if [[ "$mode" == full || "$mode" == evolution ]]; then
  build bench/evolution/compiler.ultra compiler
  build bench/evolution/studio.ultra studio
fi
host=$(sysctl -n machdep.cpu.brand_string 2>/dev/null || uname -m)
cores=$(getconf _NPROCESSORS_ONLN)
cli_hash=$(digest "$ULTRA")
s3_hash=$(digest "$ULTRA_ULTRAC")
[[ ${#cli_hash} == 64 && ${#s3_hash} == 64 ]]
meta=("$n" "$fast" "$mode" "$(git rev-parse HEAD)" "$host · $cores cores" \
  "$(uname -srm)" "$(date -u +%FT%TZ)" "$cli_hash" "$s3_hash" \
  "$jv" "$jh" "$bv" "$bh")
native "$work/manifest" "${meta[@]}" > "$work/plan.json"

samples="$out/samples.jsonl"
for part in toolchain correctness runtime evolution; do
  if [[ "$mode" != full && "$mode" != "$part" ]]; then continue; fi
  echo "Running $part" >&2
  case "$part" in
    toolchain|correctness) native "$work/run" "$part" "$n" "$work" "$ULTRA" >> "$samples" ;;
    runtime)
      apps=("$work/ultrajq" "$JQ")
      if [[ -n "$bh" ]]; then apps+=("$BJQ"); fi
      native "$work/run" runtime "$fast" "$work" "${apps[@]}" >> "$samples"
      ;;
    evolution)
      native "$work/compiler" "$n" "$work/compiler" >> "$samples"
      native "$work/studio" "$fast" "$work/studio" >> "$samples"
      ;;
  esac
done
[[ -z "$(find "$work/cache" -type f -print -quit)" ]] || { echo "Unexpected cache contents" >&2; exit 1; }
native "$work/manifest" "${meta[@]}" "$samples" > "$out/manifest.json"
native "$work/report" "$out/manifest.json" "$samples" > "$out/current.tmp"
mv "$out/current.tmp" "$out/current.json"
echo "Validated $out/current.json" >&2
