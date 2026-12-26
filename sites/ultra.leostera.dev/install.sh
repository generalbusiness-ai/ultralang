#!/bin/sh
# UltraLang installer for modern releases and older bundles with a library.
# Usage:
#   curl -fsSL https://ultra.leostera.dev/install.sh | sh
#   curl -fsSL https://ultra.leostera.dev/install.sh | sh -s -- --version v0.89
#   curl -fsSL https://ultra.leostera.dev/install.sh | sh -s -- --version v0.89 --prefix "$HOME/.local"
#   curl -fsSL https://ultra.leostera.dev/install.sh | sh -s -- --no-std
#
# Flags (preferred; legacy ULTRA_* env vars remain supported as silent back-compat):
#   --version <tag>       Release tag to install, e.g. v0.89 (default: latest)
#   --prefix <dir>        Install prefix (<dir>/bin)
#   --install-dir <dir>   Destination bin directory (default: $HOME/.local/bin)
#   --libc <glibc|musl>   Override Linux libc detection
#   --repo <owner/name>   GitHub repository (default: leostera/ultralang)
#   --archive <path>      Install from a local .tar.gz archive
#   --sha256sums <path>   Local SHA256SUMS file to verify --archive against
#   --no-std              Skip running `ultra setup` to fetch the pinned std package
#   --offline             Offline install (skips `ultra setup` unless --std-archive is set)
#   --std-archive <path>  Local std package .tar.gz passed to `ultra setup --archive`
#   --cache-dir <dir>     Package cache directory passed to `ultra setup --cache-dir`
#   --proxy <url>         Package proxy URL passed to `ultra setup --proxy`

set -eu

REPO="${ULTRA_REPO:-leostera/ultralang}"
VERSION="${ULTRA_VERSION:-latest}"
PREFIX=""
INSTALL_DIR="${ULTRA_INSTALL_DIR:-${HOME:+$HOME/.local/bin}}"
INSTALL_DIR_FLAG=0
LIBC_OVERRIDE="${ULTRA_LIBC:-}"
LOCAL_ARCHIVE="${ULTRA_ARCHIVE:-}"
LOCAL_SUMS="${ULTRA_SHA256SUMS:-}"
NO_STD=0
QUIET=0
VERBOSE=0
OFFLINE=0
STD_ARCHIVE=""
CACHE_DIR=""
PROXY_URL=""
ACTUAL_HASH=""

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
  if [ -n "${LIBC_OVERRIDE:-}" ]; then
    case "$LIBC_OVERRIDE" in
      glibc | musl)
        printf '%s' "$LIBC_OVERRIDE"
        return 0
        ;;
      *)
        err "invalid --libc='${LIBC_OVERRIDE}' (expected 'glibc' or 'musl')"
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
    err "invalid --version='${VERSION}' (expected 'latest', 'vMAJOR.MINOR' such as v0.89, or legacy 'vMAJOR.MINOR.PATCH')"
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

  cr="$(printf '\r')"
  for pattern in "$@"; do
    while read -r _hash fname _extra || [ -n "$fname" ]; do
      fname="${fname%"$cr"}"
      fname="${fname#\*}"
      case "$fname" in */*) continue ;; esac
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
  awk -v t="$target_file" '
    {
      gsub(/\r/, "")
      if (NF < 2) next
      hash = $1
      sub(/^[^[:space:]]+[[:space:]]+\*?/, "")
      if ($0 == t) { print hash; exit }
    }
  ' "$sums_file"
}

# Send human progress to the terminal only. Keep the result on stdout.
progress() {
  if [ "$QUIET" -eq 0 ] && { [ -t 2 ] || [ "$VERBOSE" -eq 1 ]; }; then
    printf '  %s\n' "$*" >&2
  fi
}

detail() {
  if [ "$VERBOSE" -eq 1 ]; then printf '    %s\n' "$*" >&2; fi
}

# Shell-quote paths in copyable commands, including literal dollars and quotes.
quote_arg() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

verify_archive() {
  EXPECTED_HASH="$(expected_checksum "$1" "$ARCHIVE_NAME")"
  if [ -z "$EXPECTED_HASH" ]; then
    EXPECTED_HASH="$(expected_checksum "$1" "packages/$ARCHIVE_NAME")"
  fi
  [ -n "$EXPECTED_HASH" ] || err "No checksum for $ARCHIVE_NAME in $1. Use the checksum file from the same release."
  ACTUAL_HASH="$(sha256_file "$ARCHIVE_PATH")"
  [ -n "$ACTUAL_HASH" ] || err "Could not compute SHA-256 for $ARCHIVE_NAME."
  if [ "$ACTUAL_HASH" != "$EXPECTED_HASH" ]; then
    err "SHA-256 verification failed for $ARCHIVE_NAME. Download the archive and checksums again.
  Expected  $EXPECTED_HASH
  Received  $ACTUAL_HASH"
  fi
  progress "Verified $ARCHIVE_NAME with SHA-256"
  detail "$ACTUAL_HASH"
}

install_binary_to() {
  src="$1"
  dst_dir="$2"
  name="$3"
  dst="$dst_dir/$name"
  [ ! -d "$dst" ] || err "$dst is a directory. Choose a different --install-dir."
  tmp_dst="$(mktemp "$dst_dir/.$name.XXXXXX")" || err "Cannot write to $dst_dir. Choose a writable --install-dir."
  if ! cp "$src" "$tmp_dst" || ! chmod 755 "$tmp_dst" || ! mv -f "$tmp_dst" "$dst"; then
    rm -f "$tmp_dst"
    err "Could not install $name at $dst. Check permissions and free space."
  fi
}

usage() {
  cat <<'HELP'
Usage: install.sh [options]

Install Ultra and its pinned standard library.

  sh install.sh
  sh install.sh --prefix "$HOME/.local"
  sh install.sh --offline --archive ultra.tar.gz --sha256sums SHA256SUMS.txt

Release and location
  --version <tag>       Release tag with or without v (default: latest)
  --prefix <dir>        Install into <dir>/bin
  --install-dir <dir>   Exact destination (default: $HOME/.local/bin)
  --libc <glibc|musl>   Override Linux libc detection
  --repo <owner/name>   GitHub repository (default: leostera/ultralang)

Offline and package options
  --archive <path>      Use a local toolchain .tar.gz
  --sha256sums <path>   Verify the local archive against this checksum file
  --offline             Require --archive and skip network access
  --std-archive <path>  Install the standard library from a local .tar.gz
  --no-std              Install only the native tools
  --cache-dir <dir>     Cache used by ultra setup
  --proxy <url>         Package proxy for ultra setup

Output
  -q, --quiet           Print the result and any warnings or errors
  -v, --verbose         Show progress, download URLs and checksums
  -h, --help            Show this help
HELP
}

parse_args() {
  while [ "$#" -gt 0 ]; do
    case "$1" in
      -h|--help) usage; exit 0 ;;
      -q|--quiet) QUIET=1; VERBOSE=0 ;;
      -v|--verbose) VERBOSE=1; QUIET=0 ;;
      --no-std) NO_STD=1 ;;
      --offline) OFFLINE=1 ;;
      --)
        shift
        [ "$#" -eq 0 ] || err "unexpected positional argument: $1"
        break
        ;;
      *)
        key="${1%%=*}"
        case "$key" in
          --version|--prefix|--install-dir|--libc|--repo|--archive|--sha256sums|--std-archive|--cache-dir|--proxy) ;;
          *) err "unknown option: $key (try --help)" ;;
        esac
        case "$1" in
          *=*) value="${1#*=}" ;;
          *)
            [ "$#" -ge 2 ] || err "missing value for $key"
            case "$2" in -h|-q|-v|--*) err "missing value for $key before $2" ;; esac
            value="$2"
            shift
            ;;
        esac
        [ -n "$value" ] || err "empty value for $key"
        case "$key" in
          --version) VERSION="$value" ;;
          --prefix) PREFIX="$value" ;;
          --install-dir) INSTALL_DIR="$value"; INSTALL_DIR_FLAG=1 ;;
          --libc) LIBC_OVERRIDE="$value" ;;
          --repo) REPO="$value" ;;
          --archive) LOCAL_ARCHIVE="$value" ;;
          --sha256sums) LOCAL_SUMS="$value" ;;
          --std-archive) STD_ARCHIVE="$value" ;;
          --cache-dir) CACHE_DIR="$value" ;;
          --proxy) PROXY_URL="$value" ;;
        esac
        ;;
    esac
    shift
  done

  if [ -n "$PREFIX" ] && [ "$INSTALL_DIR_FLAG" -eq 0 ]; then
    INSTALL_DIR="${PREFIX%/}/bin"
  fi

  if [ -n "$LIBC_OVERRIDE" ]; then
    case "$LIBC_OVERRIDE" in
      glibc | musl) ;;
      *) err "invalid --libc='${LIBC_OVERRIDE}' (expected 'glibc' or 'musl')" ;;
    esac
  fi

  if [ "$VERSION" != "latest" ]; then
    case "$VERSION" in
      v*) validate_version_tag "$VERSION" ;;
      *) validate_version_tag "v${VERSION}" ;;
    esac
  fi
}

# The v0.89 release includes its library and has no setup command.
# Its native tools need a library search path outside the source checkout.
# Only the user sourcing this file changes their shell environment.
write_activation() {
  printf '_ultra_bin=%s\n' "$(quote_arg "$INSTALL_DIR")"
  printf '_ultra_lib=%s\n' "$(quote_arg "$LIB_DIR")"
  cat <<'ACTIVATE'
case "$PATH:" in
  "$_ultra_bin:"*) ;;
  *) export PATH="$_ultra_bin:$PATH" ;;
esac
case ":${ULTRA_LIB_PATH:-}:" in
  *":$_ultra_lib:"*) ;;
  *) export ULTRA_LIB_PATH="${ULTRA_LIB_PATH:+$ULTRA_LIB_PATH:}$_ultra_lib" ;;
esac
unset _ultra_bin _ultra_lib
ACTIVATE
}

write_fish_activation() {
  # Fish's single quotes escape both a quote and a backslash.
  printf "set -l ultra_bin '%s'\n" "$(printf '%s' "$INSTALL_DIR" | sed "s/\\\\/\\\\\\\\/g; s/'/\\\\'/g")"
  printf "set -l ultra_lib '%s'\n" "$(printf '%s' "$LIB_DIR" | sed "s/\\\\/\\\\\\\\/g; s/'/\\\\'/g")"
  cat <<'ACTIVATE'
if test "$PATH[1]" != "$ultra_bin"
    set -gx PATH $ultra_bin $PATH
end
if not contains -- "$ultra_lib" $ULTRA_LIB_PATH
    set -gx ULTRA_LIB_PATH $ULTRA_LIB_PATH "$ultra_lib"
end
ACTIVATE
}

install_bundle() {
  case "$INSTALL_DIR" in
    */bin) share="$INSTALL_DIR/../share/ultralang" ;;
    *) share="$INSTALL_DIR/share/ultralang" ;;
  esac
  mkdir -p "$share" || err "Cannot create $share. Choose a writable --prefix."
  share="$(cd "$share" && pwd -P)"
  case "$version_text" in
    "$primary v"*)
      label="${version_text#* }"
      case "$label" in *[!0-9.v]*) label="$ACTUAL_HASH" ;; esac
      ;;
    *) label="$ACTUAL_HASH" ;;
  esac
  release="$share/$label"
  LIB_DIR="$release/lib"
  if [ -d "$LIB_DIR" ]; then
    diff -qr "$BUNDLED_LIB" "$LIB_DIR" >/dev/null || err "The standard library at $LIB_DIR has changed. Choose a fresh --prefix."
  else
    mkdir -p "$release"
    stage="$(mktemp -d "$release/.stage.XXXXXX")"
    if ! cp -R "$BUNDLED_LIB" "$stage/lib" || ! mv "$stage/lib" "$LIB_DIR"; then
      rm -rf "$stage"
      err "Could not install the bundled library under $share."
    fi
    rmdir "$stage"
  fi
  case "${SHELL:-}" in
    */fish|fish)
      activation="$release/activate.fish"
      write_fish_activation > "$TMPDIR_WORK/activate"
      activate_cmd="source $(quote_arg "$activation")"
      ;;
    *)
      activation="$release/activate"
      write_activation > "$TMPDIR_WORK/activate"
      activate_cmd=". $(quote_arg "$activation")"
      ;;
  esac
  candidate="$(mktemp "$release/.activate.XXXXXX")"
  cp "$TMPDIR_WORK/activate" "$candidate"
  mv -f "$candidate" "$activation"
  STD_STATE="bundled"
}

run_std_setup() {
  ultra_bin="$1"
  if [ "$NO_STD" -eq 1 ]; then
    STD_STATE="skipped (--no-std)"
    return 0
  fi
  if [ "$OFFLINE" -eq 1 ] && [ -z "$STD_ARCHIVE" ]; then
    STD_STATE="skipped (--offline)"
    return 0
  fi
  if ! "$ultra_bin" setup --help >/dev/null 2>&1; then
    STD_STATE="manual"
    return 0
  fi

  set -- setup
  if [ -n "$STD_ARCHIVE" ]; then set -- "$@" --archive "$STD_ARCHIVE"; fi
  if [ -n "$CACHE_DIR" ]; then set -- "$@" --cache-dir "$CACHE_DIR"; fi
  if [ "$OFFLINE" -eq 1 ]; then set -- "$@" --offline; fi
  if [ -n "$PROXY_URL" ]; then set -- "$@" --proxy "$PROXY_URL"; fi

  progress "Setting up the pinned standard library"
  if ! "$ultra_bin" "$@" > "$TMPDIR_WORK/setup.log"; then
    cat "$TMPDIR_WORK/setup.log" >&2
    retry="$(quote_arg "$ultra_bin") setup"
    if [ -n "$STD_ARCHIVE" ]; then retry="$retry --archive $(quote_arg "$STD_ARCHIVE")"; fi
    if [ -n "$CACHE_DIR" ]; then retry="$retry --cache-dir $(quote_arg "$CACHE_DIR")"; fi
    if [ "$OFFLINE" -eq 1 ]; then retry="$retry --offline"; fi
    if [ -n "$PROXY_URL" ]; then retry="$retry --proxy '<your proxy URL>'"; fi
    err "The tools are installed, but standard library setup failed. Retry with
  $retry"
  fi
  if [ "$VERBOSE" -eq 1 ]; then cat "$TMPDIR_WORK/setup.log" >&2; fi
  STD_STATE="ready"
}

show_result() {
  # An existing installation may shadow this one even when the new
  # directory occurs somewhere later in PATH.
  active="$(command -v "$primary" || true)"
  say "Installed:$INSTALLED$version_label -> $INSTALL_DIR"
  case "$STD_STATE" in
    ready) say "Standard library ready" ;;
    bundled)
      say "Standard library installed from the release archive"
      say ""
      say "Activate Ultra in this shell"
      say "  $activate_cmd"
      if [ "$QUIET" -eq 0 ]; then say "  $primary --help"; fi
      return 0
      ;;
    bundled_skip) say "Standard library skipped (--no-std). Reinstall without --no-std to include it." ;;
    manual) say "This release has no setup command. Supply your library with --lib-dir." ;;
    skipped*) say "Standard library $STD_STATE. Run 'ultra setup' when online." ;;
  esac

  if [ "$active" != "$INSTALL_DIR/$primary" ]; then
    if [ -n "$active" ]; then
      printf 'warning: %s still resolves to %s\n' "$primary" "$active" >&2
    fi
    if [ "$QUIET" -eq 0 ]; then
      say ""
      say "Use this installation in your current shell"
      case "${SHELL:-}" in
        */fish|fish) say "  set -gx PATH $(quote_arg "$INSTALL_DIR") \$PATH" ;;
        *) say "  export PATH=$(quote_arg "$INSTALL_DIR"):\"\$PATH\"" ;;
      esac
    fi
  elif [ "$QUIET" -eq 0 ]; then
    say "Try the installed tool"
  fi
  if [ "$QUIET" -eq 0 ]; then
    say "  $primary --help"
  fi
}

main() {
  parse_args "$@"
  if [ "$OFFLINE" -eq 1 ] && [ -z "$LOCAL_ARCHIVE" ]; then
    err "--offline requires --archive <path>. Add --std-archive to install the standard library offline."
  fi
  if [ -n "$LOCAL_SUMS" ] && [ -z "$LOCAL_ARCHIVE" ]; then
    err "--sha256sums requires --archive <path>."
  fi
  if [ "$NO_STD" -eq 0 ] && [ -n "$STD_ARCHIVE" ] && [ ! -f "$STD_ARCHIVE" ]; then
    err "--std-archive not found: $STD_ARCHIVE"
  fi
  if [ -z "$INSTALL_DIR" ]; then
    err "Choose --install-dir <dir> or set HOME to your home directory."
  fi
  for tool in tar awk sed mktemp find head grep; do need_cmd "$tool"; done

  OS="$(detect_os)"
  ARCH="$(detect_arch)"
  LIBC=""
  if [ "$OS" = "linux" ]; then
    LIBC="$(detect_libc)"
    PLATFORM_DESC="Linux $ARCH ($LIBC)"
  else
    PLATFORM_DESC="macOS $ARCH"
  fi

  TMPDIR_WORK="$(mktemp -d "${TMPDIR:-/tmp}/ultralang-install.XXXXXX")" || err "Could not create a temporary directory under ${TMPDIR:-/tmp}."
  trap 'rm -rf "$TMPDIR_WORK"' EXIT
  trap 'exit 1' INT TERM

  progress "Installing Ultra for $PLATFORM_DESC"
  detail "Destination $INSTALL_DIR"
  if [ -n "$LOCAL_ARCHIVE" ]; then
    [ -f "$LOCAL_ARCHIVE" ] || err "local archive not found: $LOCAL_ARCHIVE"
    ARCHIVE_NAME="$(basename "$LOCAL_ARCHIVE")"
    ARCHIVE_PATH="$LOCAL_ARCHIVE"
    detail "Archive $ARCHIVE_PATH"
    if [ -n "$LOCAL_SUMS" ]; then
      [ -f "$LOCAL_SUMS" ] || err "local checksums file not found: $LOCAL_SUMS"
      verify_archive "$LOCAL_SUMS"
    else
      printf 'warning: no checksum supplied for %s. Use --sha256sums to verify a local archive.\n' "$ARCHIVE_NAME" >&2
    fi
  else
    BASE_URL="$(release_base_url)"
    SUMS_PATH="$TMPDIR_WORK/SHA256SUMS.txt"
    progress "Fetching release checksums ($VERSION)"
    detail "$BASE_URL/SHA256SUMS.txt"
    download "$BASE_URL/SHA256SUMS.txt" "$SUMS_PATH" || \
      err "Could not download $BASE_URL/SHA256SUMS.txt. Check your connection and --version."

    ARCHIVE_NAME="$(pick_archive_from_sums "$SUMS_PATH" "$OS" "$ARCH" "$LIBC" || true)"
    [ -n "$ARCHIVE_NAME" ] || err "No archive for $PLATFORM_DESC in release $VERSION. Check https://github.com/$REPO/releases."
    ARCHIVE_URL="$BASE_URL/$ARCHIVE_NAME"
    ARCHIVE_PATH="$TMPDIR_WORK/$ARCHIVE_NAME"
    progress "Downloading $ARCHIVE_NAME"
    detail "$ARCHIVE_URL"
    download "$ARCHIVE_URL" "$ARCHIVE_PATH" || err "Could not download $ARCHIVE_URL. Check your connection and retry."
    verify_archive "$SUMS_PATH"
  fi

  EXTRACT_DIR="$TMPDIR_WORK/extract"
  mkdir -p "$EXTRACT_DIR"
  tar -xzf "$ARCHIVE_PATH" -C "$EXTRACT_DIR" || err "Could not unpack $ARCHIVE_NAME. Supply a valid .tar.gz archive."

  BUNDLED_LIB="$(find "$EXTRACT_DIR" -type d -path "*/share/ultralang/lib" | head -n 1)"
  if [ -n "$BUNDLED_LIB" ] && [ "$NO_STD" -eq 0 ] && [ -n "$STD_ARCHIVE" ]; then
    err "This release bundles its standard library. Omit --std-archive or choose a release with 'ultra setup'."
  fi

  case "$INSTALL_DIR" in
    /*) ;;
    *) INSTALL_DIR="$PWD/$INSTALL_DIR" ;;
  esac
  mkdir -p "$INSTALL_DIR" || err "Cannot create $INSTALL_DIR. Choose a writable --install-dir."
  INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd)"

  INSTALLED=""
  primary=""
  for bin in ultra ultrac; do
    found="$(find "$EXTRACT_DIR" -type f -path "*/bin/$bin" | head -n 1 || true)"
    if [ -z "$found" ]; then
      found="$(find "$EXTRACT_DIR" -type f -name "$bin" | head -n 1 || true)"
    fi
    if [ -n "$found" ] && [ -f "$found" ]; then
      install_binary_to "$found" "$INSTALL_DIR" "$bin"
      INSTALLED="$INSTALLED $bin"
      if [ -z "$primary" ]; then primary="$bin"; fi
    fi
  done
  [ -n "$primary" ] || err "Archive $ARCHIVE_NAME did not contain 'ultra' or 'ultrac' binaries."

  version_label=""
  version_text="$("$INSTALL_DIR/$primary" --version 2>/dev/null | head -n 1 || true)"
  case "$version_text" in
    "$primary "*) version_label=" (${version_text#* })" ;;
  esac

  STD_STATE=""
  if [ -n "$BUNDLED_LIB" ]; then
    if [ "$NO_STD" -eq 1 ]; then
      STD_STATE="bundled_skip"
    else
      progress "Installing the bundled standard library"
      if [ -z "$ACTUAL_HASH" ]; then ACTUAL_HASH="$(sha256_file "$ARCHIVE_PATH")"; fi
      [ -n "$ACTUAL_HASH" ] || err "Could not identify the local release."
      install_bundle
    fi
  elif [ "$primary" = ultra ]; then
    run_std_setup "$INSTALL_DIR/ultra"
  fi
  show_result
}

main "$@"
