#!/bin/sh
# Standalone native boundary proof. Run inside the setup-only image, non-root:
# /bin/sh run-boundary.sh /source /seed/S0-linux-arm64 /seed/prepare /work/new
# PREPARE is the pure tests/linux/prepare driver compiled with the verified S0.
set -eu
umask 077
[ "$#" -eq 4 ] || exit 2
ROOT=$1 SEED=$2 PREPARE=$3 WORK=$4
/usr/bin/mkdir -m 700 -- "$WORK"
CONTROL=$WORK/control
OUT=$WORK/out
/usr/bin/mkdir -m 700 -- "$CONTROL" "$OUT" "$CONTROL/private-tmp-build" "$CONTROL/private-tmp-installed" "$CONTROL/probes"
/usr/bin/cp -- "$PREPARE" "$CONTROL/ultraboot"
: > "$CONTROL/installed-phase.log"
case "$(/usr/bin/uname -m)" in
  aarch64) LOADER=/usr/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1 ;;
  x86_64) LOADER=/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 ;;
  *) exit 2 ;;
esac
for name in python3 rustc cc; do
  /usr/bin/cp -- /usr/bin/true "$CONTROL/probes/$name"
  /usr/bin/env -i PATH='' "$CONTROL/probes/$name" spec
  /usr/bin/env -i PATH='' "$LOADER" "$CONTROL/probes/$name" spec
done
printf '%s\n' '{"safe_elf_exec":true,"explicit_loader":true,"count":3}' > "$CONTROL/probe-calibration.json"
printf '%s\n' '{"tcp_listen_port0":true}' > "$CONTROL/network-calibration.json"
/usr/bin/env -i PATH='' "$CONTROL/ultraboot" network allow
/usr/bin/env -i PATH='' "$CONTROL/ultraboot" prepare "$ROOT" "$SEED" "$OUT" "$CONTROL"
/bin/sh "$CONTROL/build-launch.sh" "$CONTROL/ultraboot" probe "$OUT" "$CONTROL" > "$WORK/probes.log" 2>&1 < /dev/null
# Native tests exercise actual compiler-generated /tmp/ultrac_test_PID executables.
/bin/sh "$CONTROL/build-launch.sh" "$SEED" test --native "$ROOT/tools/ultraboot/tests/linux/policy.ultra" --lib-dir "$ROOT/lib" > "$WORK/policy-tests.log" 2>&1 < /dev/null
/bin/sh "$CONTROL/build-launch.sh" "$SEED" build --native "$ROOT/examples/ultrac" --lib-dir "$ROOT/lib" -o "$OUT/ultrac" > "$WORK/compiler-build.log" 2>&1 < /dev/null
/bin/sh "$CONTROL/build-launch.sh" "$OUT/ultrac" build --native "$ROOT/examples/ultrawc" --lib-dir "$ROOT/lib" -o "$OUT/ultrawc" > "$WORK/build.log" 2>&1 < /dev/null
/bin/sh "$CONTROL/build-launch.sh" "$OUT/ultrawc" -c > "$WORK/native.log" 2>&1 < /dev/null
/bin/sh "$CONTROL/build-launch.sh" /bin/sh -c 'printf build-only > /tmp/ultraboot-build-only' < /dev/null
# Installed gets a DIFFERENT private tmp and no original source/seed/stage read.
/usr/bin/mkdir -- "$OUT/installed"
/usr/bin/cp -- "$CONTROL/ultraboot" "$OUT/installed/ultraboot"
/bin/sh "$CONTROL/installed-launch.sh" "$OUT/installed/ultraboot" network deny > "$WORK/installed.log" 2>&1 < /dev/null
/bin/sh "$CONTROL/installed-launch.sh" /bin/sh -c '
  for file in "$@"; do
    if (exec 3<"$file"); then exit 1; fi
  done
  [ ! -e /tmp/ultraboot-build-only ]
' -- "$ROOT/examples/ultrac/main.ultra" "$SEED" "$OUT/ultrawc" "$CONTROL/probes/cc" >> "$WORK/installed.log" 2>&1 < /dev/null
# A broken native filter must stop before the target, never silently fall back.
/usr/bin/cp -- "$CONTROL/network.bpf" "$CONTROL/network.good.bpf"
printf x > "$CONTROL/network.bpf"
if /bin/sh "$CONTROL/build-launch.sh" /bin/sh -c 'printf bypass > "$1"' -- "$OUT/filter-bypass" > "$WORK/invalid-filter.log" 2>&1 < /dev/null; then
  exit 1
fi
[ ! -e "$OUT/filter-bypass" ]
/usr/bin/cp -- "$CONTROL/network.good.bpf" "$CONTROL/network.bpf"
# Without the exact device bind, null IO fails on the nodev root mount.
# The real guard must refuse before executing any target, not claim a denial.
/usr/bin/env -i PATH='' "$CONTROL/ultraboot" prepare-nodev "$ROOT" "$SEED" "$OUT" "$CONTROL"
if /bin/sh "$CONTROL/nodev-launch.sh" /bin/sh -c 'printf bypass > "$1"' -- "$OUT/nodev-bypass" > "$WORK/nodev-refusal.log" 2>&1 < /dev/null; then
  exit 1
else
  code=$?
fi
[ "$code" -eq 125 ] && [ ! -e "$OUT/nodev-bypass" ]
printf 'Linux native boundary passed: %s\n' "$WORK"
