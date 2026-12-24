#!/bin/sh
# Assemble & verify the exact 32 GitHub Release assets from ultraboot proof dirs.
# Never tags or publishes; safe for release dry-runs locally and in release.yml.

set -eu

OUT_DIR=""
MAC_DIR=""
LIN_ARM_DIR=""
LIN_X64_DIR=""
INSTALLER=""
NOTES_FILE=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) OUT_DIR="$2"; shift 2 ;;
    --macos-arm64) MAC_DIR="$2"; shift 2 ;;
    --linux-arm64) LIN_ARM_DIR="$2"; shift 2 ;;
    --linux-x86_64) LIN_X64_DIR="$2"; shift 2 ;;
    --installer) INSTALLER="$2"; shift 2 ;;
    --notes-file) NOTES_FILE="$2"; shift 2 ;;
    *)
      printf 'usage: %s --out <dir> --macos-arm64 <proof> [--linux-arm64 <proof>] [--linux-x86_64 <proof>] [--installer <install.sh>] [--notes-file <md>]\n' "$0" >&2
      exit 2
      ;;
  esac
done

[ -n "$OUT_DIR" ] || { printf 'error: --out required\n' >&2; exit 2; }
PRIMARY="${MAC_DIR:-${LIN_X64_DIR:-${LIN_ARM_DIR}}}"
[ -n "$PRIMARY" ] && [ -d "$PRIMARY" ] || { printf 'error: at least one proof dir required\n' >&2; exit 2; }

if [ -n "$NOTES_FILE" ]; then
  [ -s "$NOTES_FILE" ] || { printf 'error: release notes file missing or empty: %s\n' "$NOTES_FILE" >&2; exit 1; }
  printf 'stage: release notes verified (%s)\n' "$NOTES_FILE"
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

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"

TARGETS="macos-arm64 macos-x86_64 macos-universal linux-arm64 linux-x86_64 linux-riscv64 windows-x86_64 windows-arm64 wasm wasi"

check_cross_host_eq() {
  rel="$1"
  ref_file="${PRIMARY}/${rel}"
  for other in "$MAC_DIR" "$LIN_ARM_DIR" "$LIN_X64_DIR"; do
    [ -n "$other" ] && [ "$other" != "$PRIMARY" ] || continue
    other_file="${other}/${rel}"
    [ -f "$other_file" ] || { printf 'error: missing cross-host file %s\n' "$other_file" >&2; exit 1; }
    if ! cmp -s "$ref_file" "$other_file"; then
      printf 'error: cross-host byte mismatch for %s (%s vs %s)\n' "$rel" "$ref_file" "$other_file" >&2
      exit 1
    fi
  done
}

for target in $TARGETS; do
  case "$target" in
    wasm)
      uc_bin="ultrac.wasm"
      u_bin="ultra.wasm"
      ;;
    wasi)
      uc_bin="ultrac.wasi.wasm"
      u_bin="ultra.wasi.wasm"
      ;;
    windows-*)
      uc_bin="ultrac-${target}.exe"
      u_bin="ultra-${target}.exe"
      ;;
    *)
      uc_bin="ultrac-${target}"
      u_bin="ultra-${target}"
      ;;
  esac

  check_cross_host_eq "targets/${uc_bin}"
  check_cross_host_eq "cli-targets/${u_bin}"
  cp "${PRIMARY}/targets/${uc_bin}" "${OUT_DIR}/${uc_bin}"
  cp "${PRIMARY}/cli-targets/${u_bin}" "${OUT_DIR}/${u_bin}"

  pkg="ultralang-${target}.tar.gz"
  pkg_src="${PRIMARY}/packages/${pkg}"
  case "$target" in
    macos-arm64) [ -n "$MAC_DIR" ] && pkg_src="${MAC_DIR}/packages/${pkg}" ;;
    linux-arm64) [ -n "$LIN_ARM_DIR" ] && pkg_src="${LIN_ARM_DIR}/packages/${pkg}" ;;
    linux-x86_64) [ -n "$LIN_X64_DIR" ] && pkg_src="${LIN_X64_DIR}/packages/${pkg}" ;;
    *) check_cross_host_eq "packages/${pkg}" ;;
  esac
  cp "$pkg_src" "${OUT_DIR}/${pkg}"
done

cp "${PRIMARY}/manifest.json" "${OUT_DIR}/manifest.json"

(
  cd "$OUT_DIR"
  : > SHA256SUMS.txt
  for f in $(LC_ALL=C ls -1 | grep -v '^SHA256SUMS\.txt$'); do
    printf '%s  %s\n' "$(sha256_file "$f")" "$f" >> SHA256SUMS.txt
  done
)

COUNT="$(ls -1 "$OUT_DIR" | wc -l | awk '{print $1}')"
if [ "$COUNT" -ne 32 ]; then
  printf 'error: expected exactly 32 staged release assets, got %s\n' "$COUNT" >&2
  exit 1
fi
printf 'stage: 32/32 release assets staged & checksummed in %s\n' "$OUT_DIR"

if [ -n "$INSTALLER" ]; then
  SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)"
  sh "${SCRIPT_DIR}/verify-packaging.sh" --proof-dir "$OUT_DIR" --installer "$INSTALLER"
fi
