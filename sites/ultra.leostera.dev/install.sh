#!/bin/sh
# UltraLang installer — installs `ultra` and `ultrac` from GitHub Releases.
# Usage:
#   curl -fsSL https://ultra.leostera.dev/install.sh | sh
#
# Optional environment variables:
#   ULTRA_INSTALL_DIR  Destination bin directory (default: $HOME/.local/bin)
#   ULTRA_SHARE_DIR    Destination share directory (default: <prefix>/share/ultralang)
#   ULTRA_VERSION      Release tag to install, e.g. v0.89 (default: latest)
#   ULTRA_LIBC         Override Linux libc detection: glibc | musl
#   ULTRA_REPO         GitHub repository (default: leostera/ultralang)
#   ULTRA_ARCHIVE      Install from a local .tar.gz archive instead of downloading
#   ULTRA_SHA256SUMS   Optional local SHA256SUMS file to verify ULTRA_ARCHIVE against

set -eu

REPO="${ULTRA_REPO:-leostera/ultralang}"
VERSION="${ULTRA_VERSION:-latest}"
INSTALL_DIR="${ULTRA_INSTALL_DIR:-${HOME}/.local/bin}"
SHARE_DIR="${ULTRA_SHARE_DIR:-}"
LOCAL_ARCHIVE="${ULTRA_ARCHIVE:-}"
LOCAL_SUMS="${ULTRA_SHA256SUMS:-}"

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

validate_version_tag() {
  tag="$1"
  # Accept two-part (v0.89) and legacy three-part (v0.88.2) version tags.
  if ! printf '%s\n' "$tag" | grep -Eq '^v[0-9]+\.[0-9]+(\.[0-9]+)?$'; then
    err "invalid ULTRA_VERSION='${VERSION}' (expected 'latest', 'vMAJOR.MINOR' such as v0.89, or legacy 'vMAJOR.MINOR.PATCH')"
  fi
}

release_base_url() {
  if [ "$VERSION" = "latest" ]; then
    printf 'https://github.com/%s/releases/latest/download' "$REPO"
  else
    case "$VERSION" in
      v*) tag="$VERSION" ;;
      *) tag="v${VERSION}" ;;
    esac
    validate_version_tag "$tag"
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
    if [ "$arch" = "arm64" ]; then
      triple_arch="aarch64"
    else
      triple_arch="x86_64"
    fi
    set -- \
      "ultralang-darwin-${arch}.tar.gz" \
      "ultralang-macos-${arch}.tar.gz" \
      "ultralang-*-${triple_arch}-apple-darwin.tar.gz"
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

sh_quote() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

resolve_share_dir() {
  if [ -n "$SHARE_DIR" ]; then
    printf '%s' "$SHARE_DIR"
    return 0
  fi
  clean_install="${INSTALL_DIR%/}"
  case "$clean_install" in
    */bin)
      printf '%s/share/ultralang' "${clean_install%/bin}"
      ;;
    *)
      printf '%s/share/ultralang' "$clean_install"
      ;;
  esac
}

install_binary_to() {
  src="$1"
  dst_dir="$2"
  name="$3"
  dst="${dst_dir}/${name}"
  tmp_dst="${dst_dir}/.${name}.tmp.$$"
  cp "$src" "$tmp_dst"
  chmod 755 "$tmp_dst"
  mv -f "$tmp_dst" "$dst"
}

install_wrapper() {
  real_bin="$1"
  lib_dir="$2"
  name="$3"
  dst="${INSTALL_DIR}/${name}"
  tmp_dst="${INSTALL_DIR}/.${name}.tmp.$$"
  q_bin="$(sh_quote "$real_bin")"
  q_lib="$(sh_quote "$lib_dir")"
  cat > "$tmp_dst" <<EOF
#!/bin/sh
_ul_lib=${q_lib}
_ul_explicit=0
for _ul_arg in "\$@"; do
  case "\$_ul_arg" in
    --lib-dir|--lib-dir=*|--std-dir|--std-dir=*)
      _ul_explicit=1
      break
      ;;
  esac
done
if [ "\$_ul_explicit" -eq 0 ]; then
  if [ -n "\${ULTRA_LIB_PATH:-}" ]; then
    case ":\${ULTRA_LIB_PATH}:" in
      *":\${_ul_lib}:"*) ;;
      *) export ULTRA_LIB_PATH="\${ULTRA_LIB_PATH}:\${_ul_lib}" ;;
    esac
  else
    _ul_dir="\${PWD:-.}"
    _ul_local=0
    while :; do
      if [ -f "\${_ul_dir}/lib/std/lib.ultra" ]; then
        _ul_local=1
        break
      fi
      _ul_parent="\${_ul_dir%/*}"
      if [ -z "\$_ul_parent" ] || [ "\$_ul_parent" = "\$_ul_dir" ]; then
        break
      fi
      _ul_dir="\$_ul_parent"
    done
    if [ "\$_ul_local" -eq 0 ]; then
      export ULTRA_LIB_PATH="\$_ul_lib"
    fi
  fi
fi
exec ${q_bin} "\$@"
EOF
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

  if [ "$OS" = "linux" ]; then
    LIBC="$(detect_libc)"
    DEFAULT_ARCHIVE="ultralang-${OS}-${ARCH}-${LIBC}.tar.gz"
    PLATFORM_DESC="${OS}/${ARCH} (${LIBC})"
  else
    DEFAULT_ARCHIVE="ultralang-${OS}-${ARCH}.tar.gz"
    PLATFORM_DESC="${OS}/${ARCH}"
  fi

  TMPDIR_WORK="$(mktemp -d "${TMPDIR:-/tmp}/ultralang-install.XXXXXX")"
  trap 'rm -rf "$TMPDIR_WORK"' EXIT INT TERM

  say "UltraLang installer"
  say "  platform:    ${PLATFORM_DESC}"
  if [ -n "$LOCAL_ARCHIVE" ]; then
    [ -f "$LOCAL_ARCHIVE" ] || err "local archive not found: ${LOCAL_ARCHIVE}"
    ARCHIVE_NAME="$(basename "$LOCAL_ARCHIVE")"
    ARCHIVE_PATH="$LOCAL_ARCHIVE"
    say "  archive:     ${ARCHIVE_PATH}"
    say "  destination: ${INSTALL_DIR}"
    if [ -n "$LOCAL_SUMS" ]; then
      [ -f "$LOCAL_SUMS" ] || err "local checksums file not found: ${LOCAL_SUMS}"
      EXPECTED_HASH="$(expected_checksum "$LOCAL_SUMS" "$ARCHIVE_NAME" || true)"
      if [ -z "$EXPECTED_HASH" ]; then
        EXPECTED_HASH="$(expected_checksum "$LOCAL_SUMS" "packages/${ARCHIVE_NAME}" || true)"
      fi
      [ -n "$EXPECTED_HASH" ] || err "no SHA-256 entry found for '${ARCHIVE_NAME}' in ${LOCAL_SUMS}"
      ACTUAL_HASH="$(sha256_file "$ARCHIVE_PATH")"
      if [ "$ACTUAL_HASH" != "$EXPECTED_HASH" ]; then
        err "SHA-256 verification failed for ${ARCHIVE_NAME}!
  expected: ${EXPECTED_HASH}
  actual:   ${ACTUAL_HASH}"
      fi
      say "Verified SHA-256: ${ACTUAL_HASH}"
    fi
  else
    BASE_URL="$(release_base_url)"
    SUMS_PATH="${TMPDIR_WORK}/SHA256SUMS.txt"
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
  fi

  EXTRACT_DIR="${TMPDIR_WORK}/extract"
  mkdir -p "$EXTRACT_DIR"
  tar -xzf "$ARCHIVE_PATH" -C "$EXTRACT_DIR"

  mkdir -p "$INSTALL_DIR"
  INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd)"
  SHARE_DIR="$(resolve_share_dir)"

  FOUND_LIB="$(find "$EXTRACT_DIR" -type d -path "*/share/ultralang/lib" | head -n 1 || true)"
  INSTALLED_LIB=""
  if [ -n "$FOUND_LIB" ] && [ -d "$FOUND_LIB" ]; then
    mkdir -p "$SHARE_DIR"
    SHARE_DIR="$(cd "$SHARE_DIR" && pwd)"
    TMP_LIB="${SHARE_DIR}/.lib.tmp.$$"
    rm -rf "$TMP_LIB"
    cp -R "$FOUND_LIB" "$TMP_LIB"
    rm -rf "${SHARE_DIR}/lib"
    mv "$TMP_LIB" "${SHARE_DIR}/lib"
    INSTALLED_LIB="${SHARE_DIR}/lib"
  fi

  INSTALLED=""
  HAS_ULTRA=0
  HAS_ULTRAC=0
  for bin in ultra ultrac; do
    found="$(find "$EXTRACT_DIR" -type f -path "*/bin/${bin}" | head -n 1 || true)"
    if [ -z "$found" ]; then
      found="$(find "$EXTRACT_DIR" -type f -name "$bin" | head -n 1 || true)"
    fi
    if [ -n "$found" ] && [ -f "$found" ]; then
      if [ -n "$INSTALLED_LIB" ]; then
        mkdir -p "${SHARE_DIR}/bin"
        install_binary_to "$found" "${SHARE_DIR}/bin" "$bin"
        install_wrapper "${SHARE_DIR}/bin/${bin}" "$INSTALLED_LIB" "$bin"
      else
        install_binary_to "$found" "$INSTALL_DIR" "$bin"
      fi
      INSTALLED="${INSTALLED} ${bin}"
      if [ "$bin" = "ultra" ]; then HAS_ULTRA=1; fi
      if [ "$bin" = "ultrac" ]; then HAS_ULTRAC=1; fi
    fi
  done

  if [ -z "$INSTALLED" ]; then
    err "archive ${ARCHIVE_NAME} did not contain 'ultra' or 'ultrac' binaries"
  fi

  say ""
  say "Installed:${INSTALLED} -> ${INSTALL_DIR}"
  if [ -n "$INSTALLED_LIB" ]; then
    say "Stdlib:   ${INSTALLED_LIB}"
  fi

  for bin in $INSTALLED; do
    if [ -x "${INSTALL_DIR}/${bin}" ]; then
      ver="$("${INSTALL_DIR}/${bin}" --version 2>/dev/null | head -n 1 || true)"
      if [ -n "$ver" ]; then
        say "  ${bin}: ${ver}"
      fi
    fi
  done

  if [ "$HAS_ULTRA" -eq 1 ] && [ "$HAS_ULTRAC" -eq 1 ]; then
    READY_CMD="'ultra --help' or 'ultrac --help'"
  elif [ "$HAS_ULTRA" -eq 1 ]; then
    READY_CMD="'ultra --help'"
  else
    READY_CMD="'ultrac --help'"
  fi

  case ":${PATH}:" in
    *":${INSTALL_DIR}:"*)
      say ""
      say "Ready! Run ${READY_CMD} to get started."
      ;;
    *)
      say ""
      say "Add ${INSTALL_DIR} to your PATH:"
      say "  export PATH=\"${INSTALL_DIR}:\$PATH\""
      say "Then run ${READY_CMD} to get started."
      ;;
  esac
}

main "$@"
