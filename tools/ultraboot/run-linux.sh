#!/bin/sh
# Native boundary adapter, not a second bootstrap implementation.
# The operator explicitly attests a pre-verified historical seed before it can
# compile the pure verifier. The verifier then independently checks exact bytes.
# bwrap + util-linux setpriv are mandatory. No privileged/unsandboxed fallback.
set -eu
umask 077
export LC_ALL=C
ROOT= SEED= OUT= VERIFIED=
usage() {
  printf '%s\n' 'usage: run-linux.sh --source-root ROOT --seed FILE --out NEW_EXTERNAL_DIR --verified-seed-sha256 PIN' >&2
  exit 2
}
fail() { printf 'ultraboot: %s\n' "$*" >&2; exit 2; }
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || usage
  case "$1" in
    --source-root) [ -z "$ROOT" ] || usage; ROOT=$2 ;;
    --seed) [ -z "$SEED" ] || usage; SEED=$2 ;;
    --out) [ -z "$OUT" ] || usage; OUT=$2 ;;
    --verified-seed-sha256) [ -z "$VERIFIED" ] || usage; VERIFIED=$2 ;;
    *) usage ;;
  esac
  shift 2
done
[ -n "$ROOT" ] && [ -n "$SEED" ] && [ -n "$OUT" ] && [ -n "$VERIFIED" ] || usage
case "$(/usr/bin/uname -sm)" in
  'Linux aarch64') HOST=3; LIB=/usr/lib/aarch64-linux-gnu; LOADER=$LIB/ld-linux-aarch64.so.1; PIN=f6d92abe87f8bf4830140ff0b81e5ee83b29271586600a83eb2142a1196ebb29; TARGET=linux-arm64 ;;
  'Linux x86_64') HOST=4; LIB=/usr/lib/x86_64-linux-gnu; LOADER=$LIB/ld-linux-x86-64.so.2; PIN=60edb988762d5ce5f499a69a4a4f7a5f448957fdaf15080a10d3436a3d6bc2a5; TARGET=linux-x86_64 ;;
  *) fail 'native Linux ARM64/x86_64 only' ;;
esac
[ "$VERIFIED" = "$PIN" ] || fail 'operator-verified seed pin does not match this native host'
[ "$(/usr/bin/id -u)" != 0 ] || fail 'non-root invocation required'
for tool in /usr/bin/bwrap /usr/bin/setpriv /usr/bin/dash /usr/bin/file /usr/bin/mkdir; do
  [ -x "$tool" ] || fail "required native helper absent: $tool"
done
for p in "$ROOT" "$SEED" "$OUT"; do
  case "$p" in /*) ;; *) fail 'absolute paths required' ;; esac
  case "$p" in *[!\ -~]*) fail 'paths must contain printable ASCII only' ;; esac
done
[ -f "$SEED" ] && [ -x "$SEED" ] && [ ! -L "$SEED" ] || fail 'seed must be a regular executable, not a symlink'
ROOT=$(CDPATH= cd -P -- "$ROOT" && pwd -P)
SEED_NAME=${SEED##*/}
SEED_PARENT=$(CDPATH= cd -P -- "${SEED%/*}" && pwd -P)
SEED=$SEED_PARENT/$SEED_NAME
OUT_NAME=${OUT##*/}
case "$OUT_NAME" in ''|.|..) usage ;; esac
OUT_PARENT=$(CDPATH= cd -P -- "${OUT%/*}" && pwd -P)
OUT=$OUT_PARENT/$OUT_NAME
for p in "$ROOT" "$SEED" "$OUT"; do
  case "$p" in /tmp|/tmp/*) fail 'source, seed, output and control must be outside /tmp (private mount hides it)' ;; esac
  case "$p" in *[!\ -~]*) fail 'canonical paths must contain printable ASCII only' ;; esac
done
case "$OUT/" in "$ROOT/"*|"$SEED/"*) fail 'output overlaps an input' ;; esac
case "$ROOT/" in "$OUT/"*) fail 'source overlaps output' ;; esac
# Never turn a source grant into a broad OS grant through a symlinked root.
for rel in lib tools/ultraboot examples/ultrac examples/ultra pkg/mcp examples/ultragzip examples/ultratar examples/ultragrep examples/ultrawc examples/redis examples/task_queue; do
  [ "$(/usr/bin/realpath -e -- "$ROOT/$rel")" = "$ROOT/$rel" ] || fail "symlinked source grant root: $rel"
done
# OUT is reserved natively because Landlock requires an existing inode. The
# pure driver owns the separate exclusive build-claim protocol inside this root.
/usr/bin/mkdir -m 700 -- "$OUT" || fail 'output must not already exist'
CONTROL=$(/usr/bin/mktemp -d "$OUT_PARENT/ultraboot-control.XXXXXXXX")
printf 'ultraboot control: %s\n' "$CONTROL" >&2
{
  printf 'target=%s\noperator_verified_seed_sha256=%s\n' "$TARGET" "$VERIFIED"
  /usr/bin/uname -a
  /usr/bin/setpriv --version
  /usr/bin/bwrap --version
} > "$CONTROL/native-boundary.txt"
if [ -x /usr/bin/dpkg-query ]; then
  /usr/bin/dpkg-query -W > "$CONTROL/os-packages.txt"
fi
/usr/bin/mkdir -m 700 -- "$CONTROL/private-tmp-bootstrap" "$CONTROL/private-tmp-build" "$CONTROL/private-tmp-installed" "$CONTROL/probes"
# Placeholder keeps a literal driver inode available to the bootstrap allowlist.
: > "$CONTROL/ultraboot"
/usr/bin/chmod 700 "$CONTROL/ultraboot"
# Exact readable handoff log inode must exist when build Landlock is installed.
: > "$CONTROL/installed-phase.log"

# Initial filter is mechanically identical to ubl_filter; tests compare bytes.
# This tiny encoder uses shell builtins only, before a pure driver exists.
bpf_u8() { printf "\\$(printf '%03o' "$1")"; }
bpf_u32() {
  value=$1
  bpf_u8 "$((value & 255))"
  bpf_u8 "$(((value >> 8) & 255))"
  bpf_u8 "$(((value >> 16) & 255))"
  bpf_u8 "$(((value >> 24) & 255))"
}
bpf_insn() {
  bpf_u8 "$(($1 & 255))"; bpf_u8 "$(($1 >> 8))"
  bpf_u8 "$2"; bpf_u8 "$3"; bpf_u32 "$4"
}
bpf_deny() { bpf_insn 21 0 1 "$1"; bpf_insn 6 0 0 327681; }
bootstrap_filter() {
  ARCH=3221225655; FIRST=198; LAST=212
  if [ "$HOST" = 4 ]; then ARCH=3221225534; FIRST=41; LAST=55; fi
  bpf_insn 32 0 0 4
  bpf_insn 21 1 0 "$ARCH"
  bpf_insn 6 0 0 327681
  bpf_insn 32 0 0 0
  bpf_insn 53 0 1 1073741824
  bpf_insn 6 0 0 327681
  nr=$FIRST
  while [ "$nr" -le "$LAST" ]; do bpf_deny "$nr"; nr=$((nr + 1)); done
  if [ "$HOST" = 3 ]; then
    DENY='242 243 269 279 117 270 271 265 264 97 268 40 39 280 282 241'
  else
    DENY='288 299 307 319 101 310 311 304 303 272 308 165 166 321 323 298'
  fi
  for nr in $DENY 425 426 427 428 429 430 431 432 433 438; do bpf_deny "$nr"; done
  bpf_insn 6 0 0 2147418112
}
bootstrap_filter > "$CONTROL/bootstrap.bpf"

# Rule path syntax is parsed by setpriv, not a shell. Each complete rule is a
# single argv value, so quotes, spaces, dollars, semicolons and colons are data.
bootstrap() {
  /usr/bin/env -i PATH='' LC_ALL=C /usr/bin/bwrap \
    --unshare-user --unshare-ipc --unshare-uts \
    --die-with-parent --new-session --cap-drop ALL --bind / / \
    --ro-bind "$ROOT" "$ROOT" \
    --dev-bind /dev/null /dev/null \
    --bind "$CONTROL/private-tmp-bootstrap" /tmp --chdir /tmp \
    --clearenv --setenv PATH '' --setenv LC_ALL C -- \
    /usr/bin/setpriv --no-new-privs --inh-caps=-all --ambient-caps=-all \
    --seccomp-filter "$CONTROL/bootstrap.bpf" --landlock-access fs \
    --landlock-rule "path-beneath:execute,read-file:$SEED" \
    --landlock-rule "path-beneath:execute,read-file:$CONTROL/ultraboot" \
    --landlock-rule 'path-beneath:execute,read-file:/usr/bin/dash' \
    --landlock-rule "path-beneath:execute,read-file:$LOADER" \
    --landlock-rule "path-beneath:read-file:$LIB/libc.so.6" \
    --landlock-rule 'path-beneath:read-file:/etc/ld.so.cache' \
    --landlock-rule 'path-beneath:read-file:/proc/self/status' \
    --landlock-rule 'path-beneath:read-file,write-file:/dev/null' \
    --landlock-rule "path-beneath:read-file,read-dir:$ROOT/lib" \
    --landlock-rule "path-beneath:read-file,read-dir:$ROOT/tools/ultraboot" \
    --landlock-rule "path-beneath:write-file,read-file,read-dir,remove-dir,remove-file,make-dir,make-reg,make-sym,refer,truncate:$CONTROL" \
    --landlock-rule "path-beneath:write-file,read-file,read-dir,make-reg,truncate:$OUT" \
    --landlock-rule 'path-beneath:execute,write-file,read-file,read-dir,remove-dir,remove-file,make-dir,make-reg,make-sym,refer,truncate:/tmp' \
    -- /bin/sh -c '
      set -eu; u=; cap=; nnp=; sec=
      while read -r key a b c d; do
        case "$key" in
          Uid:) u=$a; case "$a:$b:$c:$d" in 0:*|*:0:*|*:0) exit 125;; esac ;;
          CapEff:) cap=$a ;; NoNewPrivs:) nnp=$a ;; Seccomp:) sec=$a ;;
        esac
      done < /proc/self/status
      [ -n "$u" ] && [ "$cap" = 0000000000000000 ] && [ "$nnp" = 1 ] && [ "$sec" = 2 ] || exit 125
      # A nodev root bind must not turn permission-probe redirections into
      # false denials. Check successful writes and distinguish EOF from EACCES.
      printf '%s' ultraboot-null-calibration > /dev/null || exit 125
      null_probe=not-eof
      if IFS= read -r null_probe < /dev/null; then exit 125; else null_status=$?; fi
      [ "$null_status" -eq 1 ] && [ -z "$null_probe" ] || exit 125
      status=$1; shift
      while IFS= read -r line; do printf "%s\n" "$line"; done < /proc/self/status > "$status"
      exec "$@"
    ' -- "$CONTROL/bootstrap.status" "$@" < /dev/null
}
cd "$CONTROL"
if bootstrap "$SEED" build --native "$ROOT/tools/ultraboot/main.ultra" --lib-dir "$ROOT/lib" -o "$CONTROL/ultraboot" > "$CONTROL/driver-bootstrap.log" 2>&1; then :; else
  STATUS=$?
  printf 'ultraboot driver build failed (%s): %s/driver-bootstrap.log\n' "$STATUS" "$CONTROL" >&2
  exit "$STATUS"
fi
bootstrap "$CONTROL/ultraboot" policy "$ROOT" "$SEED" "$OUT" "$CONTROL" > "$CONTROL/policy.log" 2>&1
# Trusted setup-only calibration: the exact safe ELF bytes and network syscall
# must succeed before confinement. Do not treat command-not-found as denial.
for name in python3 rustc cc; do
  /usr/bin/cp -- /usr/bin/true "$CONTROL/probes/$name"
  /usr/bin/env -i PATH='' "$CONTROL/probes/$name" spec > "$CONTROL/probes/$name.calibration.log" 2>&1
  /usr/bin/env -i PATH='' "$LOADER" "$CONTROL/probes/$name" spec > "$CONTROL/probes/$name.loader-calibration.log" 2>&1
done
printf '%s\n' '{"safe_elf_exec":true,"explicit_loader":true,"count":3}' > "$CONTROL/probe-calibration.json"
/usr/bin/env -i PATH='' "$CONTROL/ultraboot" probe-network allow > "$CONTROL/network-calibration.json"
# The wrapper does not implement verification or report publication.
if /bin/sh "$CONTROL/build-launch.sh" "$CONTROL/ultraboot" build --source-root "$ROOT" --seed "$SEED" --out "$OUT" --self "$CONTROL/ultraboot" --policy "$CONTROL/build.json" --installed-policy "$CONTROL/installed.json" --control "$CONTROL" > "$CONTROL/run.log" 2>&1 < /dev/null; then
  STATUS=0
else
  STATUS=$?
fi
[ "$STATUS" -eq 75 ] || { printf 'ultraboot build failed (%s): %s/report.json; %s/run.log\n' "$STATUS" "$OUT" "$CONTROL" >&2; exit 1; }
CAPSULE=$OUT/installed/capsules/ultralang-$TARGET
if /usr/bin/env -i PATH='' /bin/sh "$CONTROL/installed-launch.sh" "$CAPSULE/bin/ultraboot" verify-installed --root "$CAPSULE" --out "$OUT/installed/proof" --forbidden-source "$ROOT/examples/ultrac/main.ultra" --forbidden-seed "$SEED" --forbidden-snapshot "$OUT/source/examples/ultrac/main.ultra" --forbidden-stage "$OUT/stages/S0" > "$CONTROL/installed-phase.log" 2>&1 < /dev/null; then
  INSTALLED_STATUS=0
else
  INSTALLED_STATUS=$?
fi
if /bin/sh "$CONTROL/build-launch.sh" "$CONTROL/ultraboot" finish --source-root "$ROOT" --seed "$SEED" --out "$OUT" --self "$CONTROL/ultraboot" --policy "$CONTROL/build.json" --installed-policy "$CONTROL/installed.json" --control "$CONTROL" --installed-exit "$INSTALLED_STATUS" > "$CONTROL/finish.log" 2>&1 < /dev/null; then
  printf 'ultraboot passed: %s/report.json\n' "$OUT"
else
  STATUS=$?
  printf 'ultraboot finalization failed (%s): %s/report.json; %s/finish.log\n' "$STATUS" "$OUT" "$CONTROL" >&2
  exit "$STATUS"
fi
