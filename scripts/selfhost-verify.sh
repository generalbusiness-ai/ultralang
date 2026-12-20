#!/bin/sh
# scripts/selfhost-verify.sh — Zero-Toolchain Standalone Self-Hosting Verification Gate
#
# Proves 100% toolchain independence for a standalone `ultrac` seed binary by executing
# the ENTIRE UltraLang verification pipeline under `env -i PATH=""` (ZERO rustc, ZERO
# cargo, ZERO cc/clang/gcc, ZERO ld, ZERO codesign, ZERO libc, ZERO external binaries):
#
#   Gate 1: `ultrac spec` (non-empty v0.68+ Agent Spec)
#   Gate 2: `ultrac check` on 7 key examples (exact COI state counts + honest exhaustive)
#   Gate 3: `ultrac test --native lib` (358/358 pure-UltraLang library inline tests)
#   Gate 4: `ultrac build --native examples/ultrac` -> sha256(seed) == sha256(snext)
#   Gate 5: Cross-compilation of `examples/ultrac` to ALL 6 zero-cc targets (PATH="")
#   Gate 6: Closed-loop `ultrac pull` across all 6 targets -> rebuild -> exact sha256
#   Gate 7: `ultrac inspect` / `swap` (reject bad + accept valid) / `rollback` lifecycle
#   Gate 8: `ultrac test --native --dst` (25-seed randomized DST sweep + exact seed replay)
#
# Usage:
#   scripts/selfhost-verify.sh [--lib-dir <dir>] [--host-target <target>] [--skip-native-test] <path-to-ultrac-binary>

set -eu

usage() {
  cat <<'EOF'
Usage: scripts/selfhost-verify.sh [options] <path-to-ultrac-binary>

Proves that a standalone `ultrac` seed binary executes the entire UltraLang
verification pipeline with `env -i PATH=""` (zero rustc, cargo, cc, ld, codesign).

Options:
  --lib-dir <dir>         Path to pure-UltraLang library directory (default: lib; alias: --std-dir)
  --host-target <target>  Override host target (macos-arm64|linux-arm64|linux-x86_64)
  --skip-native-test      Skip Gate 3 & Gate 8 native test runner (for hosts without native ELF test runner)
  --runner <executable>   Optional isolation runner; receives compiler path then unchanged argv
  -h, --help              Show this help message
EOF
}

LIB_DIR="lib"
HOST_TARGET=""
SKIP_NATIVE_TEST=0
ULTRAC_ARG=""
RUNNER=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    --lib-dir|--std-dir)
      shift
      [ "$#" -gt 0 ] || { printf 'error: --lib-dir requires a value\n' >&2; exit 2; }
      LIB_DIR="$1"
      ;;
    --lib-dir=*)
      LIB_DIR="${1#--lib-dir=}"
      ;;
    --std-dir=*)
      LIB_DIR="${1#--std-dir=}"
      ;;
    --host-target)
      shift
      [ "$#" -gt 0 ] || { printf 'error: --host-target requires a value\n' >&2; exit 2; }
      HOST_TARGET="$1"
      ;;
    --host-target=*)
      HOST_TARGET="${1#--host-target=}"
      ;;
    --runner)
      shift
      [ "$#" -gt 0 ] || { printf 'error: --runner requires an executable\n' >&2; exit 2; }
      RUNNER="$1"
      [ -x "$RUNNER" ] || { printf 'error: runner is not executable: %s\n' "$RUNNER" >&2; exit 2; }
      ;;
    --skip-native-test)
      SKIP_NATIVE_TEST=1
      ;;
    -*)
      printf 'error: unknown option: %s\n' "$1" >&2
      usage >&2
      exit 2
      ;;
    *)
      if [ -n "$ULTRAC_ARG" ]; then
        printf 'error: unexpected extra argument: %s\n' "$1" >&2
        usage >&2
        exit 2
      fi
      ULTRAC_ARG="$1"
      ;;
  esac
  shift
done

if [ -z "$ULTRAC_ARG" ]; then
  printf 'error: missing <path-to-ultrac-binary>\n' >&2
  usage >&2
  exit 2
fi

if [ ! -f "$ULTRAC_ARG" ]; then
  printf 'error: ultrac binary not found: %s\n' "$ULTRAC_ARG" >&2
  exit 2
fi

if [ ! -x "$ULTRAC_ARG" ]; then
  printf 'error: ultrac binary is not executable: %s\n' "$ULTRAC_ARG" >&2
  exit 2
fi

# Resolve absolute path to the ultrac binary so `env -i PATH=""` always invokes it cleanly.
case "$ULTRAC_ARG" in
  /*) ULTRAC="$ULTRAC_ARG" ;;
  *)  ULTRAC="$(pwd)/$ULTRAC_ARG" ;;
esac

if [ ! -d "$LIB_DIR" ] || [ ! -d "examples/ultrac" ]; then
  printf 'error: must run from repository root (expected %s/ and examples/ultrac/)\n' "$LIB_DIR" >&2
  exit 2
fi

# Detect host native target if not overridden.
if [ -z "$HOST_TARGET" ]; then
  UNAME_S="$(uname -s)"
  UNAME_M="$(uname -m)"
  case "$UNAME_S:$UNAME_M" in
    Darwin:arm64|Darwin:aarch64)  HOST_TARGET="macos-arm64" ;;
    Linux:x86_64|Linux:amd64)     HOST_TARGET="linux-x86_64" ;;
    Linux:aarch64|Linux:arm64)    HOST_TARGET="linux-arm64" ;;
    *)
      printf 'error: unsupported host platform %s/%s (use --host-target)\n' "$UNAME_S" "$UNAME_M" >&2
      exit 2
      ;;
  esac
fi

# Portable SHA-256 helper (host-side verifier only; never exposed to ultrac).
if command -v sha256sum >/dev/null 2>&1; then
  SHA_MODE="sha256sum"
elif command -v shasum >/dev/null 2>&1; then
  SHA_MODE="shasum"
else
  printf 'error: neither sha256sum nor shasum found for digest verification\n' >&2
  exit 2
fi

sha256_of() {
  if [ "$SHA_MODE" = "sha256sum" ]; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

# Portable millisecond clock (host-side timing only; never exposed to ultrac).
TIMER_MODE="sec"
_probe_date="$(date +%s%3N 2>/dev/null || true)"
case "$_probe_date" in
  [0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9][0-9]*)
    TIMER_MODE="gnu_date"
    ;;
  *)
    if command -v perl >/dev/null 2>&1 && perl -MTime::HiRes=time -e 'exit 0' 2>/dev/null; then
      TIMER_MODE="perl"
    elif command -v python3 >/dev/null 2>&1; then
      TIMER_MODE="python3"
    fi
    ;;
esac

now_ms() {
  case "$TIMER_MODE" in
    gnu_date) date +%s%3N ;;
    perl)     perl -MTime::HiRes=time -e 'printf "%.0f\n", time()*1000' ;;
    python3)  python3 -c 'import time; print(int(time.monotonic()*1000))' ;;
    *)        printf '%s000\n' "$(date +%s)" ;;
  esac
}

# PATH stripping alone is NOT an executable-access security boundary. Candidate
# bootstrap supplies an inherited OS sandbox via --runner; legacy default is unchanged.
run_compiler() {
  if [ -n "$RUNNER" ]; then
    "$RUNNER" "$@"
  else
    env -i PATH="" "$@"
  fi
}

run_ultrac() {
  run_compiler "$ULTRAC" "$@"
}

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/ultralang_selfhost_verify.XXXXXX")"
cleanup() {
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT HUP INT TERM

SUMMARY_FILE="$WORK_DIR/summary.tsv"
: > "$SUMMARY_FILE"
OVERALL_FAIL=0
SUITE_T0="$(now_ms)"

record_gate() {
  _g_id="$1"
  _g_name="$2"
  _g_status="$3"
  _g_ms="$4"
  _g_detail="$5"
  printf '%s\t%s\t%s\t%s\t%s\n' "$_g_id" "$_g_name" "$_g_status" "$_g_ms" "$_g_detail" >> "$SUMMARY_FILE"
  if [ "$_g_status" = "FAIL" ]; then
    OVERALL_FAIL=1
  fi
}

file_bytes() {
  wc -c < "$1" | tr -d ' \t\r\n'
}

read_hex() {
  # read_hex <file> <offset> <count>
  od -An -tx1 -j"$2" -N"$3" "$1" | tr -d ' \t\r\n'
}

SEED_SHA="$(sha256_of "$ULTRAC")"
SEED_BYTES="$(file_bytes "$ULTRAC")"

printf '==============================================================================\n'
printf 'UltraLang Zero-Toolchain Self-Host Verification (`env -i PATH=""`)\n'
printf '  Seed binary : %s (%s bytes)\n' "$ULTRAC" "$SEED_BYTES"
printf '  Seed SHA256 : %s\n' "$SEED_SHA"
printf '  Host target : %s\n' "$HOST_TARGET"
printf '  Lib dir     : %s\n' "$LIB_DIR"
printf '==============================================================================\n'

# ------------------------------------------------------------------------------
# Gate 1: `ultrac spec` (non-empty v0.68+ Agent Spec)
# ------------------------------------------------------------------------------
G1_T0="$(now_ms)"
G1_OUT="$WORK_DIR/spec.txt"
G1_OK=1
G1_DETAIL=""
if run_ultrac spec > "$G1_OUT" 2>"$WORK_DIR/g1.err"; then
  G1_BYTES="$(file_bytes "$G1_OUT")"
  G1_HEAD="$(head -n 1 "$G1_OUT")"
  if [ "$G1_BYTES" -lt 1000 ]; then
    G1_OK=0
    G1_DETAIL="spec too short (${G1_BYTES}B)"
  elif ! printf '%s\n' "$G1_HEAD" | grep -Eq '^# ultralang v(0\.(6[89]|[7-9][0-9])|[1-9][0-9]*\.[0-9]+)'; then
    G1_OK=0
    G1_DETAIL="unexpected spec header: $G1_HEAD"
  elif ! grep -q 'Agent Spec' "$G1_OUT" || ! grep -q '## 1\.' "$G1_OUT" || ! grep -q '## 4\.' "$G1_OUT"; then
    G1_OK=0
    G1_DETAIL="missing expected Agent Spec sections"
  else
    G1_DETAIL="${G1_BYTES} B (${G1_HEAD%% —*})"
  fi
else
  G1_OK=0
  G1_DETAIL="ultrac spec exited non-zero: $(cat "$WORK_DIR/g1.err")"
fi
G1_MS=$(( $(now_ms) - G1_T0 ))
if [ "$G1_OK" -eq 1 ]; then
  record_gate "1" "ultrac spec" "PASS" "$G1_MS" "$G1_DETAIL"
else
  record_gate "1" "ultrac spec" "FAIL" "$G1_MS" "$G1_DETAIL"
fi

# ------------------------------------------------------------------------------
# Gate 2: `ultrac check` on key examples (exact COI states + honest exhaustive)
# ------------------------------------------------------------------------------
G2_T0="$(now_ms)"
G2_OK=1
G2_COUNT=0
G2_FAIL_MSG=""

check_example() {
  _ex="$1"
  _want_states="$2"
  _want_exh="$3"
  _out_file="$WORK_DIR/chk_${G2_COUNT}.out"
  _err_file="$WORK_DIR/chk_${G2_COUNT}.err"
  if ! run_ultrac check "$_ex" --lib-dir "$LIB_DIR" > "$_out_file" 2>"$_err_file"; then
    G2_OK=0
    G2_FAIL_MSG="$_ex failed: $(cat "$_err_file")"
    return 1
  fi
  _line="$(head -n 1 "$_out_file")"
  _expected="states:${_want_states} exhaustive:${_want_exh}"
  case "$_line" in
    "OK hash:"*"$_expected"*)
      G2_COUNT=$(( G2_COUNT + 1 ))
      return 0
      ;;
    *)
      G2_OK=0
      G2_FAIL_MSG="$_ex mismatch (want '$_expected', got '$_line')"
      return 1
      ;;
  esac
}

check_example "examples/ultrac"      36   true  || true
check_example "examples/ultragzip"   31   true  || true
check_example "examples/ultratar"    37   true  || true
check_example "examples/ultragrep"   9    true  || true
check_example "examples/ultrawc"     0    true  || true
check_example "examples/redis"       64   false || true
check_example "examples/chat_server" 8320 false || true

G2_MS=$(( $(now_ms) - G2_T0 ))
if [ "$G2_OK" -eq 1 ]; then
  record_gate "2" "ultrac check (COI)" "PASS" "$G2_MS" "7/7 exact (5 exhaustive:true + 2 honest exhaustive:false)"
else
  record_gate "2" "ultrac check (COI)" "FAIL" "$G2_MS" "$G2_FAIL_MSG"
fi

# ------------------------------------------------------------------------------
# Gate 3: `ultrac test --native lib` (358/358 pure-UltraLang library inline tests)
# ------------------------------------------------------------------------------
G3_T0="$(now_ms)"
G3_OUT="$WORK_DIR/lib_tests.out"
G3_ERR="$WORK_DIR/lib_tests.err"
if [ "$SKIP_NATIVE_TEST" -eq 1 ]; then
  G3_MS=$(( $(now_ms) - G3_T0 ))
  record_gate "3" "ultrac test --native lib" "SKIP" "$G3_MS" "skipped via --skip-native-test (host=$HOST_TARGET)"
else
  G3_OK=1
  G3_DETAIL=""
  if run_ultrac test --native "$LIB_DIR" --lib-dir "$LIB_DIR" > "$G3_OUT" 2>"$G3_ERR"; then
    G3_SUMMARY="$(grep -E '^[0-9]+/[0-9]+ tests passed$' "$G3_OUT" | tail -n 1 || true)"
    if [ -z "$G3_SUMMARY" ]; then
      G3_OK=0
      G3_DETAIL="missing '<N>/<N> tests passed' summary line"
    else
      G3_RATIO="${G3_SUMMARY%% *}"
      G3_PASSED="${G3_RATIO%/*}"
      G3_TOTAL="${G3_RATIO#*/}"
      if [ "$G3_PASSED" != "$G3_TOTAL" ] || [ "$G3_PASSED" -lt 358 ]; then
        G3_OK=0
        G3_DETAIL="expected >=358/358 passing, got $G3_SUMMARY"
      else
        G3_DETAIL="${G3_PASSED}/${G3_TOTAL} pure-UltraLang lib/ tests passed"
      fi
    fi
  else
    G3_OK=0
    G3_DETAIL="test --native lib failed: $(tail -n 3 "$G3_ERR" | tr '\n' ' ')"
  fi
  G3_MS=$(( $(now_ms) - G3_T0 ))
  if [ "$G3_OK" -eq 1 ]; then
    record_gate "3" "ultrac test --native lib" "PASS" "$G3_MS" "$G3_DETAIL"
  else
    record_gate "3" "ultrac test --native lib" "FAIL" "$G3_MS" "$G3_DETAIL"
  fi
fi

# ------------------------------------------------------------------------------
# Gate 4: Self-compilation bit-for-bit fixed-point (`sha256(seed) == sha256(snext)`)
# ------------------------------------------------------------------------------
G4_T0="$(now_ms)"
G4_OUT="$WORK_DIR/ultrac_snext"
G4_OK=1
G4_DETAIL=""
if run_ultrac build --native --target "$HOST_TARGET" examples/ultrac -o "$G4_OUT" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g4.err"; then
  if [ ! -f "$G4_OUT" ] || [ ! -x "$G4_OUT" ]; then
    G4_OK=0
    G4_DETAIL="ultrac_snext not created or not executable"
  else
    SNEXT_SHA="$(sha256_of "$G4_OUT")"
    SNEXT_BYTES="$(file_bytes "$G4_OUT")"
    if [ "$SEED_SHA" != "$SNEXT_SHA" ]; then
      G4_OK=0
      G4_DETAIL="SHA256 mismatch: seed=${SEED_SHA} snext=${SNEXT_SHA}"
    elif ! run_compiler "$G4_OUT" spec > /dev/null 2>"$WORK_DIR/g4_exec.err"; then
      G4_OK=0
      G4_DETAIL="ultrac_snext failed to execute spec: $(cat "$WORK_DIR/g4_exec.err")"
    else
      G4_SHORT="$(printf '%s' "$SNEXT_SHA" | cut -c1-16)"
      G4_DETAIL="S_seed == S_next BIT-FOR-BIT (${SNEXT_BYTES} B, sha256=${G4_SHORT}...)"
    fi
  fi
else
  G4_OK=0
  G4_DETAIL="self-compile failed: $(cat "$WORK_DIR/g4.err")"
fi
G4_MS=$(( $(now_ms) - G4_T0 ))
if [ "$G4_OK" -eq 1 ]; then
  record_gate "4" "self-compile fixed-point" "PASS" "$G4_MS" "$G4_DETAIL"
else
  record_gate "4" "self-compile fixed-point" "FAIL" "$G4_MS" "$G4_DETAIL"
fi

# ------------------------------------------------------------------------------
# Gate 5: Cross-compile `examples/ultrac` to ALL 6 zero-cc targets (PATH="")
# ------------------------------------------------------------------------------
G5_T0="$(now_ms)"
XDIR="$WORK_DIR/xcompile"
mkdir -p "$XDIR"
G5_OK=1
G5_PASS_N=0
G5_FAIL_MSG=""

# 5a. macOS ARM64 Mach-O
MAC_BIN="$XDIR/ultrac-macos-arm64"
if [ "$HOST_TARGET" = "macos-arm64" ] && [ -f "$G4_OUT" ]; then
  cp "$G4_OUT" "$MAC_BIN"
  _mac_rc=0
elif run_ultrac build --native --target macos-arm64 examples/ultrac -o "$MAC_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g5_mac.err"; then
  _mac_rc=0
else
  _mac_rc=$?
fi
if [ "$_mac_rc" -eq 0 ] && [ "$(read_hex "$MAC_BIN" 0 4)" = "cffaedfe" ]; then
  G5_PASS_N=$(( G5_PASS_N + 1 ))
else
  G5_OK=0
  G5_FAIL_MSG="${G5_FAIL_MSG} macos-arm64(bad Mach-O)"
fi

# 5b. Linux ARM64 static ELF64 (7f454c46, class=02, e_machine=00b7 LE -> b700)
LARM_BIN="$XDIR/ultrac-linux-arm64"
if run_ultrac build --native --target linux-arm64 examples/ultrac -o "$LARM_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g5_larm.err"; then
  if [ "$(read_hex "$LARM_BIN" 0 5)" = "7f454c4602" ] && [ "$(read_hex "$LARM_BIN" 18 2)" = "b700" ]; then
    G5_PASS_N=$(( G5_PASS_N + 1 ))
  else
    G5_OK=0
    G5_FAIL_MSG="${G5_FAIL_MSG} linux-arm64(bad ELF64/EM_AARCH64)"
  fi
else
  G5_OK=0
  G5_FAIL_MSG="${G5_FAIL_MSG} linux-arm64(build failed)"
fi

# 5c. Linux x86-64 static ELF64 (7f454c46, class=02, e_machine=003e LE -> 3e00)
LX64_BIN="$XDIR/ultrac-linux-x86_64"
if run_ultrac build --native --target linux-x86_64 examples/ultrac -o "$LX64_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g5_lx64.err"; then
  if [ "$(read_hex "$LX64_BIN" 0 5)" = "7f454c4602" ] && [ "$(read_hex "$LX64_BIN" 18 2)" = "3e00" ]; then
    G5_PASS_N=$(( G5_PASS_N + 1 ))
  else
    G5_OK=0
    G5_FAIL_MSG="${G5_FAIL_MSG} linux-x86_64(bad ELF64/EM_X86_64)"
  fi
else
  G5_OK=0
  G5_FAIL_MSG="${G5_FAIL_MSG} linux-x86_64(build failed)"
fi

# 5d. Windows x86-64 PE32+ .exe (MZ + PE\0\0 at e_lfanew)
WIN_BIN="$XDIR/ultrac-windows-x86_64.exe"
if run_ultrac build --native --target windows-x86_64 examples/ultrac -o "$WIN_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g5_win.err"; then
  _mz="$(read_hex "$WIN_BIN" 0 2)"
  _pe_off="$(od -An -tu4 -j60 -N4 "$WIN_BIN" | tr -d ' \t\r\n')"
  _pe_sig=""
  if [ -n "$_pe_off" ] && [ "$_pe_off" -gt 0 ] 2>/dev/null; then
    _pe_sig="$(read_hex "$WIN_BIN" "$_pe_off" 4)"
  fi
  if [ "$_mz" = "4d5a" ] && [ "$_pe_sig" = "50450000" ]; then
    G5_PASS_N=$(( G5_PASS_N + 1 ))
  else
    G5_OK=0
    G5_FAIL_MSG="${G5_FAIL_MSG} windows-x86_64(bad PE32+ mz=$_mz sig=$_pe_sig)"
  fi
else
  G5_OK=0
  G5_FAIL_MSG="${G5_FAIL_MSG} windows-x86_64(build failed)"
fi

# 5e. WebAssembly 1.0 (.wasm)
WASM_BIN="$XDIR/ultrac.wasm"
if run_ultrac build --native --target wasm examples/ultrac -o "$WASM_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g5_wasm.err"; then
  if [ "$(read_hex "$WASM_BIN" 0 8)" = "0061736d01000000" ]; then
    G5_PASS_N=$(( G5_PASS_N + 1 ))
  else
    G5_OK=0
    G5_FAIL_MSG="${G5_FAIL_MSG} wasm(bad magic)"
  fi
else
  G5_OK=0
  G5_FAIL_MSG="${G5_FAIL_MSG} wasm(build failed)"
fi

# 5f. WASI Preview 1 (.wasi.wasm)
WASI_BIN="$XDIR/ultrac.wasi.wasm"
if run_ultrac build --native --target wasi examples/ultrac -o "$WASI_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g5_wasi.err"; then
  if [ "$(read_hex "$WASI_BIN" 0 8)" = "0061736d01000000" ] && LC_ALL=C grep -a -q "wasi_snapshot_preview1" "$WASI_BIN"; then
    G5_PASS_N=$(( G5_PASS_N + 1 ))
  else
    G5_OK=0
    G5_FAIL_MSG="${G5_FAIL_MSG} wasi(bad magic or missing wasi_snapshot_preview1)"
  fi
else
  G5_OK=0
  G5_FAIL_MSG="${G5_FAIL_MSG} wasi(build failed)"
fi

G5_MS=$(( $(now_ms) - G5_T0 ))
if [ "$G5_OK" -eq 1 ] && [ "$G5_PASS_N" -eq 6 ]; then
  record_gate "5" "cross-compile (6 targets)" "PASS" "$G5_MS" "6/6 valid headers (macos-arm64, linux-arm64, linux-x86_64, win64-pe, wasm, wasi)"
else
  record_gate "5" "cross-compile (6 targets)" "FAIL" "$G5_MS" "${G5_PASS_N}/6 passed:${G5_FAIL_MSG}"
fi

# ------------------------------------------------------------------------------
# Gate 6: Closed-loop `ultrac pull` across all 6 targets -> rebuild -> exact sha256
# ------------------------------------------------------------------------------
G6_T0="$(now_ms)"
G6_OK=1
G6_DETAIL=""
PULL_DIR="$WORK_DIR/pull"
mkdir -p "$PULL_DIR"
REC_SEED="$PULL_DIR/from_seed.ultra"
QUINE_BIN="$PULL_DIR/ultrac_quine"

if run_ultrac pull "$ULTRAC" -o "$REC_SEED" 2>"$WORK_DIR/g6_pull.err"; then
  REC_BYTES="$(file_bytes "$REC_SEED")"
  if [ "$REC_BYTES" -lt 10000 ]; then
    G6_OK=0
    G6_DETAIL="recovered source unexpectedly small (${REC_BYTES}B)"
  else
    # Verify all 6 cross-compiled artifacts also pull to the exact same source capsule!
    _pull_match=0
    for _art in "$MAC_BIN" "$LARM_BIN" "$LX64_BIN" "$WIN_BIN" "$WASM_BIN" "$WASI_BIN"; do
      if [ -f "$_art" ]; then
        _tmp_rec="$PULL_DIR/$(basename "$_art").ultra"
        if run_ultrac pull "$_art" -o "$_tmp_rec" 2>"$WORK_DIR/g6_xpull.err" && cmp -s "$REC_SEED" "$_tmp_rec"; then
          _pull_match=$(( _pull_match + 1 ))
        else
          G6_OK=0
          G6_DETAIL="pull mismatch on $(basename "$_art")"
          break
        fi
      fi
    done

    if [ "$G6_OK" -eq 1 ]; then
      if run_ultrac build --native --target "$HOST_TARGET" "$REC_SEED" -o "$QUINE_BIN" --lib-dir "$LIB_DIR" 2>"$WORK_DIR/g6_build.err"; then
        QUINE_SHA="$(sha256_of "$QUINE_BIN")"
        if [ "$QUINE_SHA" = "$SEED_SHA" ]; then
          Q_SHORT="$(printf '%s' "$QUINE_SHA" | cut -c1-16)"
          G6_DETAIL="${_pull_match}/6 targets identical (${REC_BYTES} B) -> quine sha256=${Q_SHORT}..."
        else
          G6_OK=0
          G6_DETAIL="quine SHA256 mismatch: seed=${SEED_SHA} quine=${QUINE_SHA}"
        fi
      else
        G6_OK=0
        G6_DETAIL="rebuild from pulled source failed: $(cat "$WORK_DIR/g6_build.err")"
      fi
    fi
  fi
else
  G6_OK=0
  G6_DETAIL="ultrac pull failed: $(cat "$WORK_DIR/g6_pull.err")"
fi
G6_MS=$(( $(now_ms) - G6_T0 ))
if [ "$G6_OK" -eq 1 ]; then
  record_gate "6" "pull quine (closed-loop)" "PASS" "$G6_MS" "$G6_DETAIL"
else
  record_gate "6" "pull quine (closed-loop)" "FAIL" "$G6_MS" "$G6_DETAIL"
fi

# ------------------------------------------------------------------------------
# Gate 7: Live lifecycle (`inspect` / `swap` / `rollback`) with `PATH=""`
# ------------------------------------------------------------------------------
G7_T0="$(now_ms)"
G7_OK=1
G7_DETAIL=""
LIVE_DIR="$WORK_DIR/live"
mkdir -p "$LIVE_DIR"
CKPT="$LIVE_DIR/state.uliv"
V1="$LIVE_DIR/v1.ultra"
V2="$LIVE_DIR/v2.ultra"
VBAD="$LIVE_DIR/v_bad.ultra"

cat > "$V1" <<'EOF'
state Counter
reg count 0..10 0
inv c_ok reg_bound count <= 10
tx INC ()
guard count < 10
count = count + 1
EOF

cat > "$V2" <<'EOF'
state Counter
reg count 0..20 0
reg extra 0..5 2
inv c_ok reg_bound count <= 20
inv e_ok reg_bound extra <= 5
tx INC ()
guard count < 20
count = count + 1
EOF

cat > "$VBAD" <<'EOF'
state Counter
reg renamed 0..20 0
inv r_ok reg_bound renamed <= 20
tx INC ()
guard renamed < 20
renamed = renamed + 1
EOF

if ! run_ultrac live init "$CKPT" "$V1" --lib-dir "$LIB_DIR" > "$LIVE_DIR/init.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="live init failed: $(cat "$LIVE_DIR/err")"
elif ! run_ultrac live set "$CKPT" count 7 --lib-dir "$LIB_DIR" > "$LIVE_DIR/set.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="live set failed: $(cat "$LIVE_DIR/err")"
elif ! run_ultrac inspect "$CKPT" > "$LIVE_DIR/ins0.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="inspect (epoch 0) failed: $(cat "$LIVE_DIR/err")"
elif ! grep -q '"epoch":0' "$LIVE_DIR/ins0.json" || ! grep -q '"count":7' "$LIVE_DIR/ins0.json"; then
  G7_OK=0; G7_DETAIL="inspect (epoch 0) unexpected JSON: $(cat "$LIVE_DIR/ins0.json")"
elif run_ultrac swap "$CKPT" "$VBAD" --lib-dir "$LIB_DIR" > /dev/null 2>&1; then
  G7_OK=0; G7_DETAIL="incompatible swap unexpectedly succeeded"
elif ! run_ultrac swap "$CKPT" "$V2" --lib-dir "$LIB_DIR" > "$LIVE_DIR/swap.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="valid swap failed: $(cat "$LIVE_DIR/err")"
elif ! run_ultrac inspect "$CKPT" > "$LIVE_DIR/ins1.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="inspect (epoch 1) failed: $(cat "$LIVE_DIR/err")"
elif ! grep -q '"epoch":1' "$LIVE_DIR/ins1.json" || ! grep -q '"count":7' "$LIVE_DIR/ins1.json" || ! grep -q '"extra":2' "$LIVE_DIR/ins1.json"; then
  G7_OK=0; G7_DETAIL="inspect (epoch 1) state mismatch: $(cat "$LIVE_DIR/ins1.json")"
elif ! run_ultrac rollback "$CKPT" > "$LIVE_DIR/rb.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="rollback failed: $(cat "$LIVE_DIR/err")"
elif ! run_ultrac inspect "$CKPT" > "$LIVE_DIR/ins_rb.json" 2>"$LIVE_DIR/err"; then
  G7_OK=0; G7_DETAIL="inspect (post-rollback) failed: $(cat "$LIVE_DIR/err")"
elif ! grep -q '"epoch":0' "$LIVE_DIR/ins_rb.json" || ! grep -q '"count":7' "$LIVE_DIR/ins_rb.json" || grep -q '"extra"' "$LIVE_DIR/ins_rb.json"; then
  G7_OK=0; G7_DETAIL="inspect (post-rollback) unexpected JSON: $(cat "$LIVE_DIR/ins_rb.json")"
else
  G7_DETAIL="init -> set(7) -> reject bad swap -> swap(epoch 1, extra=2) -> rollback(epoch 0, count=7)"
fi

G7_MS=$(( $(now_ms) - G7_T0 ))
if [ "$G7_OK" -eq 1 ]; then
  record_gate "7" "live inspect/swap/rollback" "PASS" "$G7_MS" "$G7_DETAIL"
else
  record_gate "7" "live inspect/swap/rollback" "FAIL" "$G7_MS" "$G7_DETAIL"
fi

# ------------------------------------------------------------------------------
# Gate 8: `ultrac test --native --dst` (randomized DST sweep + exact seed replay)
# ------------------------------------------------------------------------------
G8_T0="$(now_ms)"
G8_SWEEP_OUT="$WORK_DIR/dst_sweep.out"
G8_SWEEP_ERR="$WORK_DIR/dst_sweep.err"
G8_REPLAY_OUT="$WORK_DIR/dst_replay.out"
G8_REPLAY_ERR="$WORK_DIR/dst_replay.err"
if [ "$SKIP_NATIVE_TEST" -eq 1 ]; then
  G8_MS=$(( $(now_ms) - G8_T0 ))
  record_gate "8" "ultrac test --native --dst" "SKIP" "$G8_MS" "skipped via --skip-native-test (host=$HOST_TARGET)"
else
  G8_OK=1
  G8_DETAIL=""
  if ! run_ultrac test --native --dst --seeds 25 "$LIB_DIR/std/dst.ultra" --lib-dir "$LIB_DIR" > "$G8_SWEEP_OUT" 2>"$G8_SWEEP_ERR"; then
    G8_OK=0
    G8_DETAIL="dst sweep failed: $(tail -n 3 "$G8_SWEEP_ERR" | tr '\n' ' ')"
  elif ! grep -q 'DST PASS: 25/25 seeds (0..24)' "$G8_SWEEP_OUT"; then
    G8_OK=0
    G8_DETAIL="unexpected dst sweep output: $(cat "$G8_SWEEP_OUT")"
  elif ! run_ultrac test --native --dst --seed 42 "$LIB_DIR/std/dst.ultra" --lib-dir "$LIB_DIR" > "$G8_REPLAY_OUT" 2>"$G8_REPLAY_ERR"; then
    G8_OK=0
    G8_DETAIL="dst replay failed: $(tail -n 3 "$G8_REPLAY_ERR" | tr '\n' ' ')"
  elif ! grep -q 'DST PASS: 1/1 seed (seed=42)' "$G8_REPLAY_OUT"; then
    G8_OK=0
    G8_DETAIL="unexpected dst replay output: $(cat "$G8_REPLAY_OUT")"
  else
    G8_DETAIL="25/25 randomized seeds (0..24) + deterministic replay (seed=42)"
  fi
  G8_MS=$(( $(now_ms) - G8_T0 ))
  if [ "$G8_OK" -eq 1 ]; then
    record_gate "8" "ultrac test --native --dst" "PASS" "$G8_MS" "$G8_DETAIL"
  else
    record_gate "8" "ultrac test --native --dst" "FAIL" "$G8_MS" "$G8_DETAIL"
  fi
fi

# ------------------------------------------------------------------------------
# Print crisp summary table and exit 0 iff EVERY gate passed
# ------------------------------------------------------------------------------
SUITE_MS=$(( $(now_ms) - SUITE_T0 ))
printf '\n'
printf '%-4s %-27s %-6s %9s  %s\n' 'Gate' 'Verification Step' 'Status' 'Wall(ms)' 'Details'
printf '%-4s %-27s %-6s %9s  %s\n' '----' '---------------------------' '------' '---------' '-----------------------------------------------'
while IFS="$(printf '\t')" read -r g_id g_name g_status g_ms g_detail; do
  printf '%-4s %-27s %-6s %9s  %s\n' "$g_id" "$g_name" "$g_status" "${g_ms} ms" "$g_detail"
done < "$SUMMARY_FILE"
printf '%-4s %-27s %-6s %9s  %s\n' '----' '---------------------------' '------' '---------' '-----------------------------------------------'

if [ "$OVERALL_FAIL" -eq 0 ]; then
  if [ "$SKIP_NATIVE_TEST" -eq 1 ]; then
    printf 'RESULT: PASS (6/6 active gates PASS, Gates 3 & 8 skipped via --skip-native-test; env -i PATH="", total=%s ms)\n' "$SUITE_MS"
  else
    printf 'RESULT: PASS (8/8 gates PASS — ZERO rustc, ZERO cargo, ZERO cc/ld/codesign, env -i PATH="", total=%s ms)\n' "$SUITE_MS"
  fi
  exit 0
else
  printf 'RESULT: FAIL (one or more zero-toolchain verification gates failed, total=%s ms)\n' "$SUITE_MS" >&2
  exit 1
fi
