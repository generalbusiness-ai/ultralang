#!/bin/sh
# CLI refusals must happen before running the trusted seed or compiling a driver.
set -eu
[ "$#" -eq 3 ] || exit 2
ROOT=$1 SEED=$2 WORK=$3
umask 077
/usr/bin/mkdir -m 700 -- "$WORK"
case "$(/usr/bin/uname -m)" in
  aarch64) PIN=5b0a3d6008ad9a31329413af59821541761b7dd4178555d7cdc480dcad011e85 ;;
  x86_64) PIN=9ca8a02eb040202811ccba2cbb112cee3261f823265a2fc129e5600a5120b87b ;;
  *) exit 2 ;;
esac
reject() {
  name=$1; shift
  if /bin/sh "$ROOT/tools/ultraboot/run-linux.sh" "$@" > "$WORK/$name.log" 2>&1; then
    printf 'unexpected acceptance: %s\n' "$name" >&2
    exit 1
  else
    code=$?
  fi
  [ "$code" -eq 2 ] || { printf 'wrong refusal status: %s (%s)\n' "$name" "$code" >&2; exit 1; }
  if /usr/bin/grep -q 'ultraboot passed:' "$WORK/$name.log"; then exit 1; fi
}
reject missing-pin --source-root "$ROOT" --seed "$SEED" --out "$WORK/missing"
reject wrong-pin --source-root "$ROOT" --seed "$SEED" --out "$WORK/wrong" --verified-seed-sha256 bad
reject duplicate --source-root "$ROOT" --source-root "$ROOT" --seed "$SEED" --out "$WORK/duplicate" --verified-seed-sha256 "$PIN"
reject relative --source-root "$ROOT" --seed "$SEED" --out relative --verified-seed-sha256 "$PIN"
reject host-tmp --source-root "$ROOT" --seed "$SEED" --out /tmp/ultraboot-refuse --verified-seed-sha256 "$PIN"
reject overlap --source-root "$ROOT" --seed "$SEED" --out "$ROOT/unwanted" --verified-seed-sha256 "$PIN"
/usr/bin/mkdir -- "$WORK/existing"
reject existing --source-root "$ROOT" --seed "$SEED" --out "$WORK/existing" --verified-seed-sha256 "$PIN"
/usr/bin/ln -s -- "$SEED" "$WORK/seed-link"
reject seed-link --source-root "$ROOT" --seed "$WORK/seed-link" --out "$WORK/link-output" --verified-seed-sha256 "$PIN"
/usr/bin/mkdir -- "$WORK/source-alias"
/usr/bin/ln -s /usr "$WORK/source-alias/lib"
reject source-grant-link --source-root "$WORK/source-alias" --seed "$SEED" --out "$WORK/alias-output" --verified-seed-sha256 "$PIN"
[ ! -e "$ROOT/unwanted" ] && [ ! -e "$WORK/alias-output" ]
printf 'Linux wrapper negative tests passed: %s\n' "$WORK"
