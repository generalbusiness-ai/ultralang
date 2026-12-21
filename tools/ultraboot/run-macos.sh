#!/bin/sh
# Native boundary only: canonical paths, kernel Seatbelt, minimal environment,
# and building the pure-Ultra driver with the operator-verified historical seed.
# No Python, Rust/C compiler, host hash/tar/gzip tool, or repository script runs.
set -eu
umask 022
ROOT= SEED= OUT=
usage() { printf '%s\n' 'usage: run-macos.sh --source-root ROOT --seed FILE --out NEW_EXTERNAL_DIR' >&2; exit 2; }
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || usage
  case "$1" in
    --source-root) [ -z "$ROOT" ] || usage; ROOT=$2 ;;
    --seed) [ -z "$SEED" ] || usage; SEED=$2 ;;
    --out) [ -z "$OUT" ] || usage; OUT=$2 ;;
    *) usage ;;
  esac
  shift 2
done
[ -n "$ROOT" ] && [ -n "$SEED" ] && [ -n "$OUT" ] || usage
case "$(/usr/bin/uname -sm)" in 'Darwin arm64') ;; *) printf '%s\n' 'ultraboot: macOS ARM64 Seatbelt proof only; no unsandboxed fallback' >&2; exit 2 ;; esac
case "$ROOT:$SEED:$OUT" in *'"'*|*'\'*|*'
'*|*''*|*'	'*) printf '%s\n' 'ultraboot: wrapper paths cannot contain double quotes, backslashes, or control characters' >&2; exit 2 ;; esac
case "$SEED" in /*/*) ;; *) usage ;; esac
case "$OUT" in /*/*) ;; *) usage ;; esac
[ ! -L "$SEED" ] || { printf '%s\n' 'ultraboot: seed symlinks are refused' >&2; exit 2; }
ROOT=$(CDPATH= cd -P -- "$ROOT" && pwd -P)
SEED_NAME=${SEED##*/}
SEED_PARENT=$(CDPATH= cd -P -- "${SEED%/*}" && pwd -P)
SEED=$SEED_PARENT/$SEED_NAME
OUT_NAME=${OUT##*/}
case "$OUT_NAME" in ''|.|..) usage ;; esac
OUT_PARENT=$(CDPATH= cd -P -- "${OUT%/*}" && pwd -P)
OUT=$OUT_PARENT/$OUT_NAME
# Validate the physical paths too: a harmless-looking parent alias must not
# introduce quoting characters into the initial native-only Seatbelt profile.
case "$ROOT:$SEED:$OUT" in *'"'*|*'\'*|*'
'*|*'
'*|*'	'*) printf '%s\n' 'ultraboot: unsupported canonical path characters' >&2; exit 2 ;; esac
CONTROL=$(/usr/bin/mktemp -d /private/tmp/ultraboot-control.XXXXXX)
printf 'ultraboot control: %s\n' "$CONTROL" >&2
# CLI/library fixtures must never inherit the caller's possibly dirty checkout.
cd "$CONTROL"
# The native seed is an explicit pre-existing trust anchor. It must already have
# been verified by the operator before it builds any verifier. The Ultra driver
# independently verifies bootstrap/seed.json and the exact seed bytes before S1.
printf '(version 1)\n(allow default)\n(deny network*)\n(deny process-exec)\n(allow process-exec (literal "%s") (literal "/bin/sh") (literal "/bin/bash") (literal "/usr/bin/sandbox-exec") (subpath "%s"))\n' "$SEED" "$CONTROL" > "$CONTROL/driver-bootstrap.sb"
printf '(deny file-write* (subpath "%s"))\n' "$ROOT" >> "$CONTROL/driver-bootstrap.sb"
if /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$CONTROL/driver-bootstrap.sb" "$SEED" build --native "$ROOT/tools/ultraboot/main.ultra" --lib-dir "$ROOT/lib" -o "$CONTROL/ultraboot" > "$CONTROL/driver-bootstrap.log" 2>&1; then :; else
  STATUS=$?
  printf 'ultraboot driver build failed (%s): %s/driver-bootstrap.log\n' "$STATUS" "$CONTROL" >&2
  exit "$STATUS"
fi
/usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$CONTROL/driver-bootstrap.sb" "$CONTROL/ultraboot" policy "$ROOT" "$SEED" "$OUT" "$CONTROL"
# A real successful TCP bind on ephemeral port 0 calibrates the exact binary and
# syscall that must fail after entering the mandatory deny-network profile.
/usr/bin/env -i PATH='' "$CONTROL/ultraboot" probe-network allow > "$CONTROL/network-calibration.json"
if /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$CONTROL/build.sb" "$CONTROL/ultraboot" build --source-root "$ROOT" --seed "$SEED" --out "$OUT" --self "$CONTROL/ultraboot" --policy "$CONTROL/build.sb" --installed-policy "$CONTROL/installed.sb" --control "$CONTROL" > "$CONTROL/run.log" 2>&1; then
  STATUS=0
else
  STATUS=$?
fi
# A build phase cannot publish success: macOS rejects switching to a different
# Seatbelt profile inside an already confined process. 75 is an explicit pending
# handoff, not a successful proof or permission to run a child without Seatbelt.
if [ "$STATUS" -ne 75 ]; then
  printf 'ultraboot build failed (%s): %s/report.json; %s/run.log\n' "$STATUS" "$OUT" "$CONTROL" >&2
  exit 1
fi
CAPSULE=$OUT/installed/capsules/ultralang-macos-arm64
cd "$OUT/installed"
if /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$OUT/installed/policy.sb" "$CAPSULE/bin/ultraboot" verify-installed --root "$CAPSULE" --out "$OUT/installed/proof" --forbidden-source "$ROOT/examples/ultrac/main.ultra" --forbidden-seed "$SEED" --forbidden-snapshot "$OUT/source/examples/ultrac/main.ultra" --forbidden-stage "$OUT/stages/S0" > "$CONTROL/installed-phase.log" 2>&1; then
  INSTALLED_STATUS=0
else
  INSTALLED_STATUS=$?
fi
cd "$CONTROL"
# The pure finalizer consumes the actual child status, rechecks every retained
# artifact and both source inventories, and alone may publish success:true.
if /usr/bin/env -i PATH='' /usr/bin/sandbox-exec -f "$CONTROL/build.sb" "$CONTROL/ultraboot" finish --source-root "$ROOT" --seed "$SEED" --out "$OUT" --self "$CONTROL/ultraboot" --policy "$CONTROL/build.sb" --installed-policy "$CONTROL/installed.sb" --control "$CONTROL" --installed-exit "$INSTALLED_STATUS" > "$CONTROL/finish.log" 2>&1; then
  printf 'ultraboot passed: %s/report.json\n' "$OUT"
else
  STATUS=$?
  printf 'ultraboot finalization failed (%s): %s/report.json; %s/finish.log\n' "$STATUS" "$OUT" "$CONTROL" >&2
  exit "$STATUS"
fi
