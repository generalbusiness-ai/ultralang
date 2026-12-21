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
mkdir -p "$fixture/lib" "$fixture/tests/lang" "$fixture/tests/compiler" \
  "$fixture/tests/fixtures" "$fixture/tests/native_cli/fixtures" "$fixture/examples/app/tests"
printf '%s\n' 'test library' '  assert_eq 2 2' 'end' >"$fixture/lib/lib.ultra"
printf '%s\n' 'use ../../lib' 'test shared' '  assert_eq 3 3' 'end' >"$fixture/tests/lang/shared.ultra"
printf '%s\n' 'use ./shared' 'use ../../lib' 'test root' '  assert_eq 4 4' 'end' >"$fixture/tests/lang/root.ultra"
printf '%s\n' 'test compiler' '  assert_eq 6 6' 'end' >"$fixture/tests/compiler/compiler.ultra"
printf '%s\n' 'use ../../../tests/lang/shared' 'test example' '  assert_eq 5 5' 'end' >"$fixture/examples/app/tests/suite.ultra"
# Both negative-fixture trees must stay outside positive discovery.
printf '%s\n' 'use deliberately_missing_fixture' >"$fixture/tests/fixtures/negative.ultra"
printf '%s\n' 'use deliberately_missing_native_fixture' >"$fixture/tests/native_cli/fixtures/negative.ultra"
"$out/driver" "$compiler" "$fixture" "$out/imports ' quoted" >"$out/imports.log" 2>&1
# Five source tests produce eight executions across four positive commands:
# lib=1, lang=3 (1 imported), compiler=1, suite=3 (2 imported).
grep -F '"expected_tests":8,"imported_tests":3' "$out/imports ' quoted/pure-test-inventory.json" >"$out/import-count-check.log"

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
printf '%s\n' 'use absent_module' >>"$fixture/tests/lang/root.ultra"
if "$out/driver" "$compiler" "$fixture" "$out/missing-import" >"$out/missing-import.log" 2>&1; then
  printf '%s\n' 'ERROR: missing imported module was accepted' >&2
  exit 1
fi
printf '%s\n' 'use ./shared' 'use ../../lib' 'test root' '  assert_eq 4 4' 'end' >"$fixture/tests/lang/root.ultra"
ln -s shared.ultra "$fixture/tests/lang/symlink.ultra"
if "$out/driver" "$compiler" "$fixture" "$out/symlink" >"$out/symlink.log" 2>&1; then
  printf '%s\n' 'ERROR: symlinked input was accepted' >&2
  exit 1
fi
printf '%s\n' "Pure driver proof passed: $out"
