#!/bin/sh
# Optional developer proof harness, not a dependency of the pure-Ultra CI API.
# Uses only pinned/native Ultra compilers plus ordinary OS file/shell utilities.
set -eu
if [ "$#" -ne 3 ]; then
  printf '%s\n' 'usage: run.sh ABS_S0 ABS_CURRENT_S3 ABS_NEW_PROOF_DIR' >&2
  exit 2
fi
s0=$1
s3=$2
out=$3
root=$(CDPATH= cd -- "$(dirname -- "$0")/../../../.." && pwd -P)
case "$s0:$s3:$out" in /*:/*:/*) ;; *) exit 2 ;; esac
case "$out" in "$root"|"$root"/*) exit 2 ;; esac
mkdir -m 700 "$out"
"$s0" test --native --lib-dir "$root/lib" "$root/tools/ultraboot/tests/pure" >"$out/unit.log" 2>&1
"$s0" build --native --lib-dir "$root/lib" "$root/tools/ultraboot/tests/pure" -o "$out/driver" >"$out/build.log" 2>&1
"$out/driver" "$s3" "$root" "$out/corpus" >"$out/corpus.log" 2>&1

# Small source graph proves imported tests are counted and diamond imports are
# deduplicated. Apostrophes/spaces exercise every shell-argv boundary.
fixture="$out/source ' quoted"
compiler="$out/compiler ' quoted"
cp -p "$s3" "$compiler"
mkdir -p "$fixture/lib" "$fixture/tests" "$fixture/examples/app/tests"
printf '%s\n' 'test library' '  assert_eq 2 2' 'end' >"$fixture/lib/lib.ultra"
printf '%s\n' 'use ../lib' 'test shared' '  assert_eq 3 3' 'end' >"$fixture/tests/shared.ultra"
printf '%s\n' 'use ./shared' 'use ../lib' 'test root' '  assert_eq 4 4' 'end' >"$fixture/tests/root.ultra"
printf '%s\n' 'use ../../../tests/shared' 'test example' '  assert_eq 5 5' 'end' >"$fixture/examples/app/tests/suite.ultra"
"$out/driver" "$compiler" "$fixture" "$out/imports ' quoted" >"$out/imports.log" 2>&1
# This fixture has 4 source tests but 7 actual executions across 3 commands:
# lib=1, tests=3 (1 imported), suite=3 (2 imported).
grep -F '"expected_tests":7,"imported_tests":3' "$out/imports ' quoted/pure-test-inventory.json" >"$out/import-count-check.log"

# A compiler process failure must not erase its actual status or prevent the
# remaining corpus invocations and controlled negatives from being recorded.
cat >"$out/failing-compiler" <<'SH'
#!/bin/sh
last=
for arg do last=$arg; done
case "$last" in
  */lib)
    printf '  FAIL library\n0/1 tests passed\n'
    exit 7
    ;;
esac
exec "$ULTRA_PURE_REAL_COMPILER" "$@"
SH
chmod 700 "$out/failing-compiler"
export ULTRA_PURE_REAL_COMPILER="$s3"
if "$out/driver" "$out/failing-compiler" "$fixture" "$out/failure" >"$out/failure.log" 2>&1; then
  printf '%s\n' 'ERROR: nonzero compiler failure was accepted' >&2
  exit 1
fi
grep -F '"exit_code":7' "$out/failure/calls.jsonl" >"$out/failure-status-check.log"
grep -F '"failed_gates":1' "$out/failure/pure-test-inventory.json" >"$out/failure-inventory-check.log"

# An unknown import and a symlink cannot silently shrink the inventory.
printf '%s\n' 'use absent_module' >>"$fixture/tests/root.ultra"
if "$out/driver" "$compiler" "$fixture" "$out/missing-import" >"$out/missing-import.log" 2>&1; then
  printf '%s\n' 'ERROR: missing imported module was accepted' >&2
  exit 1
fi
printf '%s\n' 'use ./shared' 'use ../lib' 'test root' '  assert_eq 4 4' 'end' >"$fixture/tests/root.ultra"
ln -s shared.ultra "$fixture/tests/symlink.ultra"
if "$out/driver" "$compiler" "$fixture" "$out/symlink" >"$out/symlink.log" 2>&1; then
  printf '%s\n' 'ERROR: symlinked input was accepted' >&2
  exit 1
fi
printf '%s\n' "Pure driver proof passed: $out"
