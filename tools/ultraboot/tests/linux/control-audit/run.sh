#!/bin/sh
# Bounded native byte-audit UNIT test only: no kernel-policy enforcement claim.
# SEED must be the independently verified historical native ARM64 trust root.
# No compiler child is launched by any of the six ubb_policy fixture calls.
set -eu
umask 077
[ "$#" -eq 3 ] || exit 2
ROOT=$1 SEED=$2 WORK=$3
case "$WORK" in /*) ;; *) exit 2 ;; esac
ROOT=$(CDPATH= cd -P -- "$ROOT" && pwd -P)
WORK=$(/usr/bin/realpath -m -- "$WORK")
case "$WORK/" in "$ROOT/"*) exit 2 ;; esac
[ "$(/usr/bin/uname -sm)" = 'Linux aarch64' ] || exit 2
/usr/bin/mkdir -m 700 -- "$WORK"
/usr/bin/env -i PATH='' "$SEED" build --native "$ROOT/tools/ultraboot/tests/linux/control-audit/main.ultra" --lib-dir "$ROOT/lib" -o "$WORK/control-audit" > "$WORK/build.log" 2>&1
/usr/bin/env -i PATH='' "$WORK/control-audit" "$ROOT" "$SEED" "$WORK/fixtures" > "$WORK/results.jsonl" 2> "$WORK/unit.log"
printf 'Native Linux control byte-audit unit passed: %s/results.jsonl\n' "$WORK"
