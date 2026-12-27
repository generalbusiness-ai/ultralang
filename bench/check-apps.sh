#!/usr/bin/env bash
# Behavioral checks for the same app surfaces as the benchmark. No timing gates.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ULTRA:?set ULTRA to the verified CLI}" "${ULTRA_ULTRAC:?set ULTRA_ULTRAC to S3}"
export BENCH_NATIVE=${BENCH_NATIVE:-"$PWD/bench/macos.sh"}
export BENCH_WORK=${1:?bench/check-apps.sh NEW_ABSOLUTE_DIRECTORY}
[[ "$BENCH_WORK" == /* && ! -e "$BENCH_WORK" ]]
mkdir -m 700 "$BENCH_WORK"
export ULTRA_LIB_PATH="$PWD/lib"
native() { "$BENCH_NATIVE" "$ULTRA" "$@"; }

native check --strict-exhaustive --max-states 400000 tests/modelcheck/studio_history_spec.ultra
native check --strict-exhaustive examples/ultraredis/schema.ultra
native test pkg/UltraEngine/runtime/editor/document/lib.ultra --filter document_navigation_across_every_checkpoint_and_frame
native test examples/ultrac/tests/suite.ultra --filter ultrac_live_checks_migrated_ultraredis_values
native test tests/compiler/model_summary_test.ultra
native test pkg/bench/lib.ultra
native test lib/std/checker.ultra --filter checker_step_plan
# Remove the production guard only in an isolated copy. Require the shortest witness.
bash bench/lab/mutations.sh "$BENCH_WORK"
if native check --strict-exhaustive --summary "$BENCH_WORK/redis-unsafe.ultra" > "$BENCH_WORK/redis-diagnostic" 2>&1; then
  echo "A clean shutdown dropped active sockets" >&2
  exit 1
fi
grep -Fx 'ultra: invariant violated: drain_before_clean_exit' "$BENCH_WORK/redis-diagnostic"
grep -Fx 'trace: init -> START_SERVING -> CONN_OPEN -> STOP_CLEAN' "$BENCH_WORK/redis-diagnostic"
if native check --strict-exhaustive --max-states 400000 --summary "$BENCH_WORK/unsafe.ultra" > "$BENCH_WORK/diagnostic" 2>&1; then
  echo "Undo was incorrectly allowed during an open edit" >&2
  exit 1
fi
grep -Fx 'ultra: invariant violated: EDIT_LOCK' "$BENCH_WORK/diagnostic"
grep -Fx 'trace: init -> BEGIN_EDIT -> COMMIT -> BEGIN_EDIT -> UNDO' "$BENCH_WORK/diagnostic"
for file in bench/lab/{main,continuity,report}.ultra bench/fleet/{main,report}.ultra bench/rebuild/main.ultra bench/evolution/compiler.ultra; do
  native test "$file"
done
native test bench/incremental/report.ultra
native build --offline -q --lib-dir lib bench/incremental/main.ultra -o "$BENCH_WORK/incremental"
for application in compiler studio; do
  "$BENCH_NATIVE" "$BENCH_WORK/incremental" "$application" --check
done
