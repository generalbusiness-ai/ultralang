#!/bin/sh
# UltraLang installer — installs `ultra` and `ultrac` from GitHub Releases.
# Usage:
#   curl -fsSL https://ultra.leostera.dev/install.sh | sh
#
# Optional environment variables:
#   ULTRA_INSTALL_DIR  Destination directory (default: $HOME/.local/bin)
#   ULTRA_VERSION      Release tag to install, e.g. v0.71.0 (default: latest)
#   ULTRA_LIBC         Override Linux libc detection: glibc | musl
#   ULTRA_REPO         GitHub repository (default: leostera/ultralang)

set -eu

REPO="${ULTRA_REPO:-leostera/ultralang}"
VERSION="${ULTRA_VERSION:-latest}"
INSTALL_DIR="${ULTRA_INSTALL_DIR:-${HOME}/.local/bin}"

say() {
  printf '%s\n' "$*"
}

err() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    err "required command not found: $1"
  fi
}

download() {
  url="$1"
  dest="$2"
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL --retry 3 --retry-delay 1 "$url" -o "$dest"
  elif command -v wget >/dev/null 2>&1; then
    wget -qO "$dest" "$url"
  else
    err "either 'curl' or 'wget' is required to download UltraLang"
  fi
}

sha256_file() {
  file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print $1}'
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$file" | awk '{print $NF}'
  else
    err "no SHA-256 tool found (expected sha256sum, shasum, or openssl)"
  fi
}

detect_os() {
  raw_os="$(uname -s 2>/dev/null || printf unknown)"
  case "$raw_os" in
    Darwin)
      printf 'darwin'
      ;;
    Linux)
      printf 'linux'
      ;;
    MINGW* | MSYS* | CYGWIN*)
      err "Windows detected. Use PowerShell instead: irm https://ultra.leostera.dev/install.ps1 | iex"
      ;;
    *)
      err "unsupported operating system: ${raw_os}"
      ;;
  esac
}

detect_arch() {
  raw_arch="$(uname -m 2>/dev/null || printf unknown)"
  case "$raw_arch" in
    arm64 | aarch64)
      printf 'arm64'
      ;;
    x86_64 | amd64)
      printf 'x86_64'
      ;;
    *)
      err "unsupported CPU architecture: ${raw_arch}"
      ;;
  esac
}

detect_libc() {
  if [ -n "${ULTRA_LIBC:-}" ]; then
    case "$ULTRA_LIBC" in
      glibc | musl)
        printf '%s' "$ULTRA_LIBC"
        return 0
        ;;
      *)
        err "invalid ULTRA_LIBC='${ULTRA_LIBC}' (expected 'glibc' or 'musl')"
        ;;
    esac
  fi

  if command -v ldd >/dev/null 2>&1; then
    ldd_out="$(ldd --version 2>&1 || true)"
    case "$ldd_out" in
      *musl* | *MUSL*)
        printf 'musl'
        return 0
        ;;
      *glibc* | *GLIBC* | *"GNU libc"*)
        printf 'glibc'
        return 0
        ;;
    esac
  fi

  if [ -f /etc/alpine-release ]; then
    printf 'musl'
    return 0
  fi

  for loader in /lib/ld-musl-*.so.1 /usr/lib/ld-musl-*.so.1; do
    if [ -e "$loader" ]; then
      printf 'musl'
      return 0
    fi
  done

  printf 'glibc'
}

release_base_url() {
  if [ "$VERSION" = "latest" ]; then
    printf 'https://github.com/%s/releases/latest/download' "$REPO"
  else
    case "$VERSION" in
      v*) tag="$VERSION" ;;
      *) tag="v${VERSION}" ;;
    esac
    printf 'https://github.com/%s/releases/download/%s' "$REPO" "$tag"
  fi
}

# Resolve matching filename from SHA256SUMS.txt, preferring canonical
# `ultralang-<os>-<arch>[-<libc>].tar.gz` and falling back to versioned
# target-triple archives (`ultralang-<ver>-<triple>.tar.gz`).
pick_archive_from_sums() {
  sums_file="$1"
  os="$2"
  arch="$3"
  libc="$4"

  # Build prioritized candidate glob patterns.
  if [ "$os" = "darwin" ]; then
    set -- \
      "ultralang-darwin-${arch}.tar.gz" \
      "ultralang-macos-${arch}.tar.gz" \
      "ultralang-*-aarch64-apple-darwin.tar.gz"
  else
    if [ "$arch" = "arm64" ]; then
      triple_arch="aarch64"
    else
      triple_arch="x86_64"
    fi
    if [ "$libc" = "musl" ]; then
      triple_libc="musl"
      alt_libc="gnu"
    else
      triple_libc="gnu"
      alt_libc="musl"
    fi
    set -- \
      "ultralang-linux-${arch}-${libc}.tar.gz" \
      "ultralang-linux-${arch}.tar.gz" \
      "ultralang-*-${triple_arch}-unknown-linux-${triple_libc}.tar.gz" \
      "ultralang-*-${triple_arch}-unknown-linux-${alt_libc}.tar.gz"
  fi

  for pattern in "$@"; do
    while IFS= read -r line; do
      # Strip CR and skip blank lines/comments.
      line="$(printf '%s' "$line" | tr -d '\r')"
      [ -z "$line" ] && continue
      fname="$(printf '%s\n' "$line" | awk '{print $2}' | sed 's/^\*//')"
      # shellcheck disable=SC2254
      case "$fname" in
        $pattern)
          printf '%s' "$fname"
          return 0
          ;;
      esac
    done < "$sums_file"
  done

  return 1
}

expected_checksum() {
  sums_file="$1"
  target_file="$2"
  while IFS= read -r line; do
    line="$(printf '%s' "$line" | tr -d '\r')"
    [ -z "$line" ] && continue
    hash="$(printf '%s\n' "$line" | awk '{print $1}')"
    fname="$(printf '%s\n' "$line" | awk '{print $2}' | sed 's/^\*//')"
    if [ "$fname" = "$target_file" ]; then
      printf '%s' "$hash"
      return 0
    fi
  done < "$sums_file"
  return 1
}

install_binary() {
  src="$1"
  name="$2"
  dst="${INSTALL_DIR}/${name}"
  tmp_dst="${INSTALL_DIR}/.${name}.tmp.$$"
  cp "$src" "$tmp_dst"
  chmod 755 "$tmp_dst"
  mv -f "$tmp_dst" "$dst"
}

main() {
  need_cmd tar
  need_cmd awk
  need_cmd sed
  need_cmd mktemp

  OS="$(detect_os)"
  ARCH="$(detect_arch)"
  LIBC=""

  if [ "$OS" = "darwin" ] && [ "$ARCH" != "arm64" ]; then
    err "macOS ${ARCH} is not supported; UltraLang prebuilt macOS binaries target Apple Silicon (arm64)"
  fi

  if [ "$OS" = "linux" ]; then
    LIBC="$(detect_libc)"
    DEFAULT_ARCHIVE="ultralang-${OS}-${ARCH}-${LIBC}.tar.gz"
    PLATFORM_DESC="${OS}/${ARCH} (${LIBC})"
  else
    DEFAULT_ARCHIVE="ultralang-${OS}-${ARCH}.tar.gz"
    PLATFORM_DESC="${OS}/${ARCH}"
  fi

  BASE_URL="$(release_base_url)"

  TMPDIR_WORK="$(mktemp -d "${TMPDIR:-/tmp}/ultralang-install.XXXXXX")"
  trap 'rm -rf "$TMPDIR_WORK"' EXIT INT TERM

  SUMS_PATH="${TMPDIR_WORK}/SHA256SUMS.txt"
  say "UltraLang installer"
  say "  platform:    ${PLATFORM_DESC}"
  say "  release:     ${BASE_URL}"
  say "  destination: ${INSTALL_DIR}"

  say "Fetching SHA256SUMS.txt..."
  download "${BASE_URL}/SHA256SUMS.txt" "$SUMS_PATH" || \
    err "failed to download ${BASE_URL}/SHA256SUMS.txt"

  ARCHIVE_NAME="$(pick_archive_from_sums "$SUMS_PATH" "$OS" "$ARCH" "$LIBC" || true)"
  if [ -z "$ARCHIVE_NAME" ]; then
    ARCHIVE_NAME="$DEFAULT_ARCHIVE"
  fi

  EXPECTED_HASH="$(expected_checksum "$SUMS_PATH" "$ARCHIVE_NAME" || true)"
  if [ -z "$EXPECTED_HASH" ]; then
    err "no SHA-256 entry found for '${ARCHIVE_NAME}' in SHA256SUMS.txt"
  fi

  ARCHIVE_URL="${BASE_URL}/${ARCHIVE_NAME}"
  ARCHIVE_PATH="${TMPDIR_WORK}/${ARCHIVE_NAME}"

  say "Downloading ${ARCHIVE_NAME}..."
  download "$ARCHIVE_URL" "$ARCHIVE_PATH" || \
    err "failed to download ${ARCHIVE_URL}"

  ACTUAL_HASH="$(sha256_file "$ARCHIVE_PATH")"
  if [ "$ACTUAL_HASH" != "$EXPECTED_HASH" ]; then
    err "SHA-256 verification failed for ${ARCHIVE_NAME}!
  expected: ${EXPECTED_HASH}
  actual:   ${ACTUAL_HASH}"
  fi
  say "Verified SHA-256: ${ACTUAL_HASH}"

  EXTRACT_DIR="${TMPDIR_WORK}/extract"
  mkdir -p "$EXTRACT_DIR"
  tar -xzf "$ARCHIVE_PATH" -C "$EXTRACT_DIR"

  mkdir -p "$INSTALL_DIR"

  INSTALLED=""
  for bin in ultra ultrac; do
    found="$(find "$EXTRACT_DIR" -type f -name "$bin" | head -n 1 || true)"
    if [ -n "$found" ] && [ -f "$found" ]; then
      install_binary "$found" "$bin"
      INSTALLED="${INSTALLED} ${bin}"
    fi
  done

  if [ -z "$INSTALLED" ]; then
    err "archive ${ARCHIVE_NAME} did not contain 'ultra' or 'ultrac' binaries"
  fi

  say ""
  say "Installed:${INSTALLED} -> ${INSTALL_DIR}"

  for bin in $INSTALLED; do
    if [ -x "${INSTALL_DIR}/${bin}" ]; then
      ver="$("${INSTALL_DIR}/${bin}" --version 2>/dev/null | head -n 1 || true)"
      if [ -n "$ver" ]; then
        say "  ${bin}: ${ver}"
      fi
    fi
  done

  case ":${PATH}:" in
    *":${INSTALL_DIR}:"*)
      say ""
      say "Ready! Run 'ultra --help' or 'ultrac --help' to get started."
      ;;
    *)
      say ""
      say "Add ${INSTALL_DIR} to your PATH:"
      say "  export PATH=\"${INSTALL_DIR}:\$PATH\""
      ;;
  esac
}

main "$@"
