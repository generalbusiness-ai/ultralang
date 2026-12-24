#!/bin/sh
# Thin adapter: core verification/hashing/packaging and test inventory are Ultra.
# Supplemental differential tests additionally use explicitly allowed OS oracles/Perl.
set -eu
set -f
# ASCII path ranges and manifest parsing must not depend on runner collation.
export LC_ALL=C
umask 077
ROOT= SEED= OUT=
fail() { printf 'candidate: %s\n' "$*" >&2; exit 2; }
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || fail 'expected --source-root ROOT --seed FILE --out NEW_EXTERNAL_DIR'
  case "$1" in
    --source-root) [ -z "$ROOT" ] || fail 'duplicate source root'; ROOT=$2 ;;
    --seed) [ -z "$SEED" ] || fail 'duplicate seed'; SEED=$2 ;;
    --out) [ -z "$OUT" ] || fail 'duplicate output'; OUT=$2 ;;
    *) fail "unknown option: $1" ;;
  esac
  shift 2
done
[ -n "$ROOT" ] && [ -n "$SEED" ] && [ -n "$OUT" ] || fail 'source root, seed and output required'
# Check raw paths before command substitution can strip a trailing newline.
for p in "$ROOT" "$SEED" "$OUT"; do
  case "$p" in *[!\ -~]*|*'"'*|*'\'*) fail 'paths must be printable ASCII without double quotes/backslashes' ;; esac
done
ROOT=$(CDPATH= cd -P -- "$ROOT" && pwd -P)
[ -f "$ROOT/tools/ultraboot/ci/README.md" ] && [ -r "$ROOT/tools/ultraboot/ci/README.md" ] || fail 'source-write probe fixture must exist and be readable'
for p in "$SEED" "$OUT"; do
  case "$p" in /*/*) ;; *) fail 'seed and output must be absolute with an existing parent' ;; esac
done
[ -f "$SEED" ] && [ -x "$SEED" ] && [ ! -L "$SEED" ] || fail 'seed must be a regular executable, not a symlink'
SEED_PARENT=$(CDPATH= cd -P -- "${SEED%/*}" && pwd -P)
[ "${SEED##*/}" = S0 ] || fail 'use authenticated fetch-seed.sh output (S0 + pin.txt)'
SEED=$SEED_PARENT/S0
NAME=${OUT##*/}
case "$NAME" in ''|.|..) fail 'invalid output name' ;; esac
PARENT=$(CDPATH= cd -P -- "${OUT%/*}" && pwd -P)
OUT=$PARENT/$NAME
case "$OUT/" in "$ROOT/"*|"$SEED_PARENT/"*) fail 'output overlaps an input' ;; esac
case "$ROOT/" in "$OUT/"*) fail 'source overlaps output' ;; esac
for p in "$ROOT" "$SEED" "$OUT"; do
  case "$p" in *[!\ -~]*|*'"'*|*'\'*) fail 'paths must be printable ASCII without double quotes/backslashes' ;; esac
done
case "$(/usr/bin/uname -sm)" in
  'Darwin arm64') HOST=macos-arm64 ;;
  'Linux aarch64') HOST=linux-arm64; LIB=/usr/lib/aarch64-linux-gnu; LOADER=$LIB/ld-linux-aarch64.so.1 ;;
  'Linux x86_64') HOST=linux-x86_64; LIB=/usr/lib/x86_64-linux-gnu; LOADER=$LIB/ld-linux-x86-64.so.2 ;;
  *) fail 'unsupported native host; no emulation fallback' ;;
esac
# This is an operator/setup attestation, not authentication by the proof runner.
# The fetcher already authenticated these exact bytes BEFORE first execution.
{
  IFS= read -r PIN_FILE
  IFS= read -r PIN_URL
  IFS= read -r PIN_SHA
  IFS= read -r PIN_SIZE
} < "$SEED_PARENT/pin.txt"
[ "$PIN_FILE" = "ultrac-$HOST" ] && [ "${#PIN_SHA}" -eq 64 ] || fail 'host authentication record mismatch'
case "$PIN_SHA" in *[!0-9a-f]*) fail 'invalid authenticated SHA-256' ;; esac
[ -f "$SEED_PARENT/authenticated.txt" ] || fail 'missing setup authentication record'
case "$HOST" in
  linux-*)
    # Never silently run this Linux CI adapter against a full host filesystem.
    [ -f /boundary-packages.txt ] || fail 'use the minimal Linux boundary container'
    [ ! -w "$ROOT" ] && [ ! -w "$SEED" ] || fail 'Linux source and seed mounts must be read-only'
    for p in "$ROOT" "$SEED" "$OUT"; do
      case "$p" in /tmp|/tmp/*) fail 'Linux inputs/outputs cannot use hidden /tmp' ;; esac
    done
    ;;
esac
[ ! -e "$OUT" ] && [ ! -L "$OUT" ] || fail 'output already exists'
/bin/mkdir -m 700 "$OUT"
/usr/bin/uname -a > "$OUT/host.txt"
case "$HOST" in
  linux-*)
    /bin/cp /boundary-packages.txt "$OUT/boundary-packages.txt"
    if [ -f /tests-packages.txt ]; then /bin/cp /tests-packages.txt "$OUT/tests-packages.txt"; fi
    ;;
esac
NATIVE_CONTROL=
read_control() {
  [ -f "$OUT/bootstrap.log" ] || return 0
  while IFS= read -r line; do
    case "$line" in 'ultraboot control: '*) NATIVE_CONTROL=${line#ultraboot control: } ;; esac
  done < "$OUT/bootstrap.log"
}
preserve_control() {
  status=$?
  trap - EXIT
  read_control
  if [ -n "$NATIVE_CONTROL" ] && [ -d "$NATIVE_CONTROL" ]; then
    # Retention only; no host archiver/hash utility and no removal on failure.
    if /bin/cp -R "$NATIVE_CONTROL" "$OUT/native-control"; then :; else
      printf 'candidate: failed to retain native control logs: %s\n' "$NATIVE_CONTROL" >&2
      status=1
    fi
  fi
  exit "$status"
}
trap preserve_control EXIT
phase() {
  label=$1; shift
  if "$@" > "$OUT/$label.log" 2>&1; then
    printf 'candidate: passed %s\n' "$label"
    return 0
  else
    code=$?
    printf 'candidate: failed %s (exit %s): %s/%s.log\n' "$label" "$code" "$OUT" "$label" >&2
    return "$code"
  fi
}
cd "$OUT"
case "$HOST" in
  macos-arm64)
    phase bootstrap /bin/sh "$ROOT/tools/ultraboot/run-macos.sh" \
      --source-root "$ROOT" --seed "$SEED" --out "$OUT/bootstrap"
    ;;
  linux-*)
    phase bootstrap /bin/sh "$ROOT/tools/ultraboot/run-linux.sh" \
      --source-root "$ROOT" --seed "$SEED" --out "$OUT/bootstrap" --verified-seed-sha256 "$PIN_SHA"
    ;;
esac
read_control
COMPILER=$OUT/bootstrap/stages/S3
COMPILER_S2=$OUT/bootstrap/stages/S2
for image in "$COMPILER_S2" "$COMPILER"; do
  [ -f "$image" ] && [ -x "$image" ] && [ ! -L "$image" ] || fail 'native proof did not retain an actual S2/S3'
done
SUPPLEMENT=$OUT/current-s3
/bin/mkdir -m 700 "$SUPPLEMENT" "$OUT/private-tmp"
DRIVER=$SUPPLEMENT/ultraboot

# Supplemental tests/cross-emission remain separate from the completed native
# bootstrap report. Do not rewrite the bootstrap boundary status or inventories.
case "$HOST" in
  macos-arm64)
    printf '(version 1)\n(allow default)\n(deny network*)\n(deny file-write* (subpath "%s"))\n(deny process-exec)\n(allow process-exec (literal "/bin/sh") (literal "/bin/bash") (literal "/bin/mkdir") (subpath "%s") (literal "%s") (literal "%s") (regex #"^(/private)?/tmp/ultrac_(test|run)_[0-9]+$"))\n' \
      "$ROOT" "$SUPPLEMENT" "$COMPILER" "$COMPILER_S2" > "$OUT/supplemental.sb"
    # Test-only oracle capability is deliberately NOT inherited by build/cross-tool.
    /bin/cp "$OUT/supplemental.sb" "$OUT/tests.sb"
    printf '(allow process-exec' >> "$OUT/tests.sb"
    for oracle in /usr/bin/awk /usr/bin/diff /usr/bin/find /usr/bin/wc /usr/bin/sed \
      /usr/bin/grep /usr/bin/sort /usr/bin/tar /usr/bin/gzip /usr/bin/shasum /usr/bin/perl \
      /bin/rm /bin/mkdir /bin/chmod /bin/ln /bin/cat /usr/bin/head \
      /usr/bin/file /usr/bin/stat /usr/bin/touch /usr/bin/time /bin/date /bin/ls /bin/echo /bin/dd; do
      [ -x "$oracle" ] || fail "missing test-only OS oracle/helper: $oracle"
      printf ' (literal "%s")' "$oracle" >> "$OUT/tests.sb"
    done
    # macOS tar resolves to this exact system image on current hosted images.
    if [ -x /usr/bin/bsdtar ]; then printf ' (literal "/usr/bin/bsdtar")' >> "$OUT/tests.sb"; fi
    printf ' (regex #"^(/private)?/tmp/ultra_pt_[a-z0-9_]+_[0-9]+/") (regex #"^(/private)?/tmp/ultra_[a-z0-9_]+\\.bin$"))\n' >> "$OUT/tests.sb"
    FORBIDDEN='python[0-9.]*|pypy[0-9.]*|node|bun|rustc|cargo|rust-lld|cc|clang[+]*|gcc|g[+][+]|c[+][+]|ld|as|ar|xcrun|lipo|codesign|sha256sum|openssl'
    for profile in "$OUT/supplemental.sb" "$OUT/tests.sb"; do
      denied=$FORBIDDEN
      if [ "$profile" = "$OUT/supplemental.sb" ]; then denied="$denied|perl[0-9.]*|shasum"; fi
      # Prevent reading/copying toolchain images into an executable output alias.
      printf '(deny process-exec (regex #"(^|/)(%s)(-[0-9.]+)?$"))\n(deny file-read* (regex #"(^|/)(%s)(-[0-9.]+)?$"))\n' \
        "$denied" "$denied" >> "$profile"
    done
    confined() { /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$OUT/supplemental.sb" "$@"; }
    test_confined() { /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$OUT/tests.sb" "$@"; }
    ;;
  linux-*)
    [ -n "$NATIVE_CONTROL" ] && [ -f "$NATIVE_CONTROL/network.bpf" ] || fail 'missing verified native seccomp filter'
    linux_confined() {
      mode=$1; shift
      set -- -- /bin/sh -c '
          set -eu; u=; cap=; nnp=; sec=
          while read -r key a b c d; do
            case "$key" in
              Uid:) u=$a; case "$a:$b:$c:$d" in 0:*|*:0:*|*:0) exit 125;; esac ;;
              CapEff:) cap=$a ;; NoNewPrivs:) nnp=$a ;; Seccomp:) sec=$a ;;
            esac
          done < /proc/self/status
          [ -n "$u" ] && [ "$cap" = 0000000000000000 ] && [ "$nnp" = 1 ] && [ "$sec" = 2 ] || exit 125
          exec "$@"
        ' -- "$@"
      if [ "$mode" = test ]; then
        for name in awk diff find wc sed grep sort tar gzip shasum perl rm mkdir chmod ln cat head file stat touch date ls echo dd; do
          oracle=/usr/bin/$name
          if [ ! -x "$oracle" ]; then
            printf 'candidate: missing test-only OS oracle/helper: %s\n' "$oracle" >&2
            return 2
          fi
          set -- --landlock-rule "path-beneath:execute,read-file:$oracle" "$@"
        done
        set -- --landlock-rule 'path-beneath:read-file:/dev/zero' "$@"
        if [ -f /etc/magic ]; then
          set -- --landlock-rule 'path-beneath:read-file:/etc/magic' "$@"
        fi
        # Shared libraries/Perl modules/locale data are readable, NOT executable.
        for tree in "$LIB" /usr/lib/locale /usr/share/locale /usr/share/perl /usr/share/perl5 \
          /usr/share/misc /usr/share/file /usr/lib/file; do
          if [ -d "$tree" ]; then
            set -- --landlock-rule "path-beneath:read-file,read-dir:$tree" "$@"
          fi
        done
      fi
      set -- /usr/bin/setpriv --no-new-privs --inh-caps=-all --ambient-caps=-all \
        --seccomp-filter "$NATIVE_CONTROL/network.bpf" --landlock-access fs \
        --landlock-rule "path-beneath:execute,read-file:$COMPILER" \
        --landlock-rule "path-beneath:execute,read-file:$COMPILER_S2" \
        --landlock-rule 'path-beneath:execute,read-file:/usr/bin/dash' \
        --landlock-rule 'path-beneath:execute,read-file:/usr/bin/mkdir' \
        --landlock-rule "path-beneath:execute,read-file:$LOADER" \
        --landlock-rule "path-beneath:read-file:$LIB/libc.so.6" \
        --landlock-rule "path-beneath:read-file:$LIB/libselinux.so.1" \
        --landlock-rule "path-beneath:read-file:$LIB/libpcre2-8.so.0" \
        --landlock-rule 'path-beneath:read-file:/etc/ld.so.cache' \
        --landlock-rule 'path-beneath:read-file,read-dir:/proc' \
        --landlock-rule 'path-beneath:read-file,write-file:/dev/null' \
        --landlock-rule "path-beneath:read-file,read-dir:$ROOT" \
        --landlock-rule "path-beneath:execute,write-file,read-file,read-dir,remove-dir,remove-file,make-dir,make-reg,make-sym,refer,truncate:$SUPPLEMENT" \
        --landlock-rule 'path-beneath:execute,write-file,read-file,read-dir,remove-dir,remove-file,make-dir,make-reg,make-sym,refer,truncate:/tmp' \
        "$@"
      set -- --proc /proc --chdir "$SUPPLEMENT" --clearenv --setenv PATH '' --setenv LC_ALL C -- "$@"
      # Pin every single-file Landlock target on the container rootfs via self
      # --ro-bind so OverlayFS dentry/inode reclaim under memory pressure cannot
      # recreate an un-ruled ovl_inode and trigger spurious EACCES (exit 126).
      pin_paths="/usr/bin/dash /usr/bin/mkdir $LOADER $LIB/libc.so.6 $LIB/libselinux.so.1 $LIB/libpcre2-8.so.0 /etc/ld.so.cache"
      if [ "$mode" = test ]; then
        for name in awk diff find wc sed grep sort tar gzip shasum perl rm chmod ln cat head file stat touch date ls echo dd; do
          pin_paths="$pin_paths /usr/bin/$name"
        done
        if [ -f /etc/magic ]; then
          pin_paths="$pin_paths /etc/magic"
        fi
      fi
      seen_pins=:
      for p in $pin_paths; do
        real=$(/usr/bin/readlink -f "$p")
        if [ -z "$real" ] || [ ! -e "$real" ]; then
          printf 'candidate: missing pinned Landlock target: %s\n' "$p" >&2
          return 2
        fi
        case "$seen_pins" in
          *":$real:"*) ;;
          *)
            seen_pins="$seen_pins$real:"
            set -- --ro-bind "$real" "$real" "$@"
            ;;
        esac
      done
      /usr/bin/env -i PATH='' LC_ALL=C /usr/bin/bwrap \
        --unshare-user --unshare-pid --unshare-ipc --unshare-uts \
        --die-with-parent --new-session --cap-drop ALL --ro-bind / / \
        --dev-bind /dev/null /dev/null --dev-bind /dev/zero /dev/zero \
        --bind "$SUPPLEMENT" "$SUPPLEMENT" --bind "$OUT/private-tmp" /tmp \
        "$@" < /dev/null
    }
    confined() { linux_confined core "$@"; }
    test_confined() { linux_confined test "$@"; }
    ;;
esac
phase current-driver confined "$COMPILER" build --native "$ROOT/tools/ultraboot/main.ultra" \
  --lib-dir "$ROOT/lib" -o "$DRIVER"
phase supplemental-network-denial confined "$DRIVER" probe-network deny
phase supplemental-source-readonly confined /bin/sh -c \
  'if printf "" >> "$1"; then exit 125; fi; exit 0' -- "$ROOT/tools/ultraboot/ci/README.md"
TEST_IO_STATUS=0
TEST_STATUS=0
CROSS_STATUS=0
CLI_UNIT_STATUS=0
CLI_BUILD_STATUS=0
CLI_STATUS=125
# A dual-command comparison can otherwise "pass" when both commands are denied
# before execution. Calibrate the harness redirections under the actual profile.
phase supplemental-test-io test_confined /bin/sh -c '
  printf calibration >/dev/null || exit 125
  /bin/dd if=/dev/zero of=/dev/null bs=1 count=1 2>/dev/null || exit 125
  if read -r unused </dev/null; then exit 125; else [ "$?" -eq 1 ] || exit 125; fi
  printf "" | LC_ALL=C /usr/bin/shasum >/dev/null || exit 125
' || TEST_IO_STATUS=$?
phase pure-tests test_confined "$DRIVER" pure-tests --compiler "$COMPILER" \
  --source-root "$ROOT" --out "$SUPPLEMENT/pure-tests" || TEST_STATUS=$?
# Still collect cross-emission evidence after a pure-test failure, never disguise
# that failure as success. No foreign image is executed on this native host.
phase cross-tool confined "$DRIVER" cross-tool --compiler "$COMPILER" \
  --source-root "$ROOT" --out "$SUPPLEMENT/cross-tool" || CROSS_STATUS=$?
phase native-cli-proof-tests test_confined "$COMPILER" test --native \
  "$ROOT/tools/ultraboot/ci/native-cli/main.ultra" --lib-dir "$ROOT/lib" || CLI_UNIT_STATUS=$?
phase native-cli-proof-driver confined "$COMPILER" build --native \
  "$ROOT/tools/ultraboot/ci/native-cli/main.ultra" --lib-dir "$ROOT/lib" \
  -o "$SUPPLEMENT/native-cli-proof" || CLI_BUILD_STATUS=$?
if [ "$CLI_BUILD_STATUS" -eq 0 ]; then
  phase native-cli test_confined "$SUPPLEMENT/native-cli-proof" \
    "$COMPILER_S2" "$COMPILER" "$ROOT" "$SUPPLEMENT/native-cli" && CLI_STATUS=0 || CLI_STATUS=$?
fi
printf 'host=%s\nsupplemental_test_io_exit=%s\npure_tests_exit=%s\ncross_tool_exit=%s\nnative_cli_unit_exit=%s\nnative_cli_driver_exit=%s\nnative_cli_exit=%s\ncompiler=%s\n' \
  "$HOST" "$TEST_IO_STATUS" "$TEST_STATUS" "$CROSS_STATUS" "$CLI_UNIT_STATUS" "$CLI_BUILD_STATUS" "$CLI_STATUS" "$COMPILER" > "$OUT/candidate-status.txt"
[ "$TEST_IO_STATUS" -eq 0 ] && [ "$TEST_STATUS" -eq 0 ] && [ "$CROSS_STATUS" -eq 0 ] && \
  [ "$CLI_UNIT_STATUS" -eq 0 ] && [ "$CLI_BUILD_STATUS" -eq 0 ] && [ "$CLI_STATUS" -eq 0 ] || exit 1
printf 'pure-Ultra proof passed (not a published release): %s\n' "$OUT"
