#!/bin/sh
# Fast post-bootstrap release-packaging & installer regression check.
# Verifies:
#   1. All 10 target tarballs match SHA256SUMS / SHA256SUMS.txt.
#   2. Every tarball contains bin/ultrac (+ bin/ultra, .exe on Windows),
#      share/ultralang/lib/std/lib.ultra, share/ultralang/lib/ui/ui.ultra,
#      and share/ultralang/manifest.json.
#   3. install.sh installs the host archive into a clean temp prefix and
#      both `ultrac` and `ultra` compile & run stdlib-importing code and
#      `ultrac test --native` from /tmp in `env -i` with zero --lib-dir.

set -eu

PROOF_DIR=""
INSTALLER=""
HOST=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --proof-dir)
      PROOF_DIR="$2"
      shift 2
      ;;
    --installer)
      INSTALLER="$2"
      shift 2
      ;;
    --host)
      HOST="$2"
      shift 2
      ;;
    *)
      printf 'usage: %s --proof-dir <dir> --installer <install.sh> [--host <target>]\n' "$0" >&2
      exit 2
      ;;
  esac
done

[ -n "$PROOF_DIR" ] && [ -d "$PROOF_DIR" ] || { printf 'error: --proof-dir missing or not a directory\n' >&2; exit 2; }
[ -n "$INSTALLER" ] && [ -f "$INSTALLER" ] || { printf 'error: --installer missing or not found\n' >&2; exit 2; }

if [ -z "$HOST" ]; then
  case "$(uname -s):$(uname -m)" in
    Darwin:arm64) HOST="macos-arm64" ;;
    Darwin:x86_64) HOST="macos-x86_64" ;;
    Linux:x86_64|Linux:amd64) HOST="linux-x86_64" ;;
    Linux:aarch64|Linux:arm64) HOST="linux-arm64" ;;
    *) printf 'error: unsupported host %s:%s\n' "$(uname -s)" "$(uname -m)" >&2; exit 1 ;;
  esac
fi

sha256_file() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    openssl dgst -sha256 "$1" | awk '{print $NF}'
  fi
}

PACKAGES_DIR="${PROOF_DIR}/packages"
[ -d "$PACKAGES_DIR" ] || PACKAGES_DIR="$PROOF_DIR"

SUMS_FILE=""
if [ -f "${PROOF_DIR}/SHA256SUMS" ]; then
  SUMS_FILE="${PROOF_DIR}/SHA256SUMS"
elif [ -f "${PROOF_DIR}/SHA256SUMS.txt" ]; then
  SUMS_FILE="${PROOF_DIR}/SHA256SUMS.txt"
else
  printf 'error: neither SHA256SUMS nor SHA256SUMS.txt found in %s\n' "$PROOF_DIR" >&2
  exit 1
fi

TARGETS="macos-arm64 macos-x86_64 macos-universal linux-arm64 linux-x86_64 linux-riscv64 windows-x86_64 windows-arm64 wasm wasi"

for target in $TARGETS; do
  pkg="ultralang-${target}.tar.gz"
  archive="${PACKAGES_DIR}/${pkg}"
  [ -f "$archive" ] || { printf 'error: missing package archive %s\n' "$archive" >&2; exit 1; }

  expected="$(awk -v a="$pkg" -v b="packages/${pkg}" '
    { f=$2; sub(/^\*/, "", f); if (f == a || f == b) { print $1; exit } }
  ' "$SUMS_FILE")"
  [ -n "$expected" ] || { printf 'error: %s missing from %s\n' "$pkg" "$SUMS_FILE" >&2; exit 1; }

  actual="$(sha256_file "$archive")"
  if [ "$actual" != "$expected" ]; then
    printf 'error: SHA-256 mismatch for %s (expected %s, actual %s)\n' "$pkg" "$expected" "$actual" >&2
    exit 1
  fi

  case "$target" in
    windows-*)
      ultrac_entry="ultralang-${target}/bin/ultrac.exe"
      ultra_entry="ultralang-${target}/bin/ultra.exe"
      ;;
    *)
      ultrac_entry="ultralang-${target}/bin/ultrac"
      ultra_entry="ultralang-${target}/bin/ultra"
      ;;
  esac

  listing="$(tar -tzf "$archive")"
  for req in \
    "$ultrac_entry" \
    "$ultra_entry" \
    "ultralang-${target}/share/ultralang/lib/std/lib.ultra" \
    "ultralang-${target}/share/ultralang/lib/ui/ui.ultra" \
    "ultralang-${target}/share/ultralang/manifest.json"
  do
    case "
${listing}
" in
      *"
${req}
"*) ;;
      *)
        printf 'error: %s missing required entry %s\n' "$pkg" "$req" >&2
        exit 1
        ;;
    esac
  done
done
printf 'packaging: 10/10 tarballs verified (SHA-256 + bin/ultrac + bin/ultra + share/ultralang/lib)\n'

TMP_WORK="$(mktemp -d "${TMPDIR:-/tmp}/ultralang-pkg-verify.XXXXXX")"
trap 'rm -rf "$TMP_WORK"' EXIT INT TERM

HOST_ARCHIVE="${PACKAGES_DIR}/ultralang-${HOST}.tar.gz"
PREFIX_BIN="${TMP_WORK}/prefix/bin"
PREFIX_LIB="${TMP_WORK}/prefix/share/ultralang/lib"

ULTRA_ARCHIVE="$HOST_ARCHIVE" \
ULTRA_SHA256SUMS="$SUMS_FILE" \
ULTRA_INSTALL_DIR="$PREFIX_BIN" \
  sh "$INSTALLER" > "${TMP_WORK}/install.log" 2>&1 || {
    cat "${TMP_WORK}/install.log" >&2
    exit 1
  }

grep -F "Installed: ultra ultrac" "${TMP_WORK}/install.log" >/dev/null || {
  printf 'error: install.sh did not install both ultra and ultrac\n' >&2
  cat "${TMP_WORK}/install.log" >&2
  exit 1
}
grep -F "Stdlib:" "${TMP_WORK}/install.log" >/dev/null || {
  printf 'error: install.sh did not install stdlib\n' >&2
  cat "${TMP_WORK}/install.log" >&2
  exit 1
}

SMOKE_SRC="${TMP_WORK}/smoke.ultra"
cat > "$SMOKE_SRC" <<'EOF'
use std/math

fn main () effects(io)
  println (clamp_i64 42 0 100)
  return 0
end
EOF

(
  cd /tmp
  env -i PATH="${PREFIX_BIN}:/usr/bin:/bin" sh -c '
    set -eu
    ultrac --version | grep -F "ultrac v" >/dev/null
    ultra --version | grep -F "ultra v" >/dev/null
    ultra --help | grep -F "usage: ultra" >/dev/null

    ultrac build --native "'"$SMOKE_SRC"'" -o "'"$TMP_WORK"'/smoke_ultrac"
    out_uc="$("'"$TMP_WORK"'/smoke_ultrac")"
    [ "$out_uc" = "42" ] || { printf "unexpected ultrac smoke output: %s\n" "$out_uc" >&2; exit 1; }

    ultra build "'"$SMOKE_SRC"'" -o "'"$TMP_WORK"'/smoke_ultra"
    out_u="$("'"$TMP_WORK"'/smoke_ultra")"
    [ "$out_u" = "42" ] || { printf "unexpected ultra smoke output: %s\n" "$out_u" >&2; exit 1; }

    ultrac test --native "'"$PREFIX_LIB"'/std/math.ultra" >/dev/null
  '
)

printf 'packaging: clean-prefix install.sh smoke test PASS (%s: ultrac + ultra + stdlib auto-discovery)\n' "$HOST"
