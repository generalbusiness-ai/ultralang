#!/bin/sh
# Dispatch only; native adapters own host checks, isolation and lifecycle.
set -eu
case "$0" in */*) HERE=${0%/*} ;; *) printf '%s\n' 'invoke ultraboot/run.sh by path' >&2; exit 2 ;; esac
HERE=$(CDPATH= cd -P -- "$HERE" && pwd -P)
case "$(/usr/bin/uname -sm)" in
  'Darwin arm64') exec /bin/sh "$HERE/run-macos.sh" "$@" ;;
  'Linux aarch64'|'Linux x86_64') exec /bin/sh "$HERE/run-linux.sh" "$@" ;;
  *) printf '%s\n' 'ultraboot requires native macOS ARM64 or Linux ARM64/x86_64' >&2; exit 2 ;;
esac
