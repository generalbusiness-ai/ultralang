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
RELEASE_VERSION=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --out) OUT_DIR="$2"; shift 2 ;;
    --macos-arm64) MAC_DIR="$2"; shift 2 ;;
    --linux-arm64) LIN_ARM_DIR="$2"; shift 2 ;;
    --linux-x86_64) LIN_X64_DIR="$2"; shift 2 ;;
    --installer) INSTALLER="$2"; shift 2 ;;
    --notes-file) NOTES_FILE="$2"; shift 2 ;;
    --version) RELEASE_VERSION="$2"; shift 2 ;;
    *)
      printf 'usage: %s --out <dir> --macos-arm64 <proof> [--linux-arm64 <proof>] [--linux-x86_64 <proof>] [--installer <install.sh>] [--notes-file <md>] [--version <vM.N>]\n' "$0" >&2
      exit 2
      ;;
  esac
done

[ -n "$OUT_DIR" ] || { printf 'error: --out required\n' >&2; exit 2; }
# Prefer Linux proof as primary for standalone binaries & cross-target tarballs
# (both Linux hosts use identical /work/proof/bootstrap/source paths and verify
# 20/20 cross-architecture ARM64 <-> x86_64 bit-identity); native host tarballs
# are always pulled from their own host so each ships its native bin/ultraboot.
PRIMARY="${LIN_X64_DIR:-${LIN_ARM_DIR:-${MAC_DIR}}}"
[ -n "$PRIMARY" ] && [ -d "$PRIMARY" ] || { printf 'error: at least one proof dir required\n' >&2; exit 2; }

if [ -n "$RELEASE_VERSION" ]; then
  if ! printf '%s\n' "$RELEASE_VERSION" | grep -Eq '^v[0-9]+\.[0-9]+(\.[0-9]+)?$'; then
    printf 'error: invalid --version %s (expected vMAJOR.MINOR such as v0.89, or legacy vMAJOR.MINOR.PATCH)\n' "$RELEASE_VERSION" >&2
    exit 1
  fi
  printf 'stage: release version verified (%s)\n' "$RELEASE_VERSION"
fi

if [ -n "$NOTES_FILE" ]; then
  [ -s "$NOTES_FILE" ] || { printf 'error: release notes file missing or empty: %s\n' "$NOTES_FILE" >&2; exit 1; }
  if [ -z "$(tr -d '[:space:]' < "$NOTES_FILE")" ]; then
    printf 'error: release notes file contains only whitespace: %s\n' "$NOTES_FILE" >&2
    exit 1
  fi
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

check_linux_cross_arch_eq() {
  rel="$1"
  if [ -n "$LIN_ARM_DIR" ] && [ -n "$LIN_X64_DIR" ]; then
    a="${LIN_ARM_DIR}/${rel}"
    b="${LIN_X64_DIR}/${rel}"
    [ -f "$a" ] || { printf 'error: missing linux-arm64 file %s\n' "$a" >&2; exit 1; }
    [ -f "$b" ] || { printf 'error: missing linux-x86_64 file %s\n' "$b" >&2; exit 1; }
    if ! cmp -s "$a" "$b"; then
      printf 'error: cross-arch byte mismatch for %s (%s vs %s)\n' "$rel" "$a" "$b" >&2
      exit 1
    fi
  fi
  if [ -n "$MAC_DIR" ]; then
    [ -s "${MAC_DIR}/${rel}" ] || { printf 'error: missing macos-arm64 file %s/%s\n' "$MAC_DIR" "$rel" >&2; exit 1; }
  fi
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

  check_linux_cross_arch_eq "targets/${uc_bin}"
  check_linux_cross_arch_eq "cli-targets/${u_bin}"
  cp "${PRIMARY}/targets/${uc_bin}" "${OUT_DIR}/${uc_bin}"
  cp "${PRIMARY}/cli-targets/${u_bin}" "${OUT_DIR}/${u_bin}"

  pkg="ultralang-${target}.tar.gz"
  pkg_src="${PRIMARY}/packages/${pkg}"
  case "$target" in
    macos-arm64) [ -n "$MAC_DIR" ] && pkg_src="${MAC_DIR}/packages/${pkg}" ;;
    linux-arm64) [ -n "$LIN_ARM_DIR" ] && pkg_src="${LIN_ARM_DIR}/packages/${pkg}" ;;
    linux-x86_64) [ -n "$LIN_X64_DIR" ] && pkg_src="${LIN_X64_DIR}/packages/${pkg}" ;;
  esac
  [ -s "$pkg_src" ] || { printf 'error: missing tarball %s\n' "$pkg_src" >&2; exit 1; }
  cp "$pkg_src" "${OUT_DIR}/${pkg}"
done

if [ -n "$LIN_ARM_DIR" ] && [ -n "$LIN_X64_DIR" ]; then
  printf 'stage: cross-arch linux-arm64 <-> linux-x86_64 bit-identity verified (20/20 binaries)\n'
fi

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
