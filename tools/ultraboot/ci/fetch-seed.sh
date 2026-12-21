#!/bin/sh
# NETWORK/SETUP PHASE ONLY. Never execute an unauthenticated compiler.
set -eu
set -f
# ASCII path ranges and manifest parsing must not depend on runner collation.
export LC_ALL=C
umask 077
ROOT= OUT=
fail() { printf 'fetch-seed: %s\n' "$*" >&2; exit 2; }
while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || fail 'expected --source-root ROOT --out NEW_EXTERNAL_DIR'
  case "$1" in
    --source-root) [ -z "$ROOT" ] || fail 'duplicate source root'; ROOT=$2 ;;
    --out) [ -z "$OUT" ] || fail 'duplicate output'; OUT=$2 ;;
    *) fail "unknown option: $1" ;;
  esac
  shift 2
done
[ -n "$ROOT" ] && [ -n "$OUT" ] || fail 'source root and output required'
for p in "$ROOT" "$OUT"; do
  case "$p" in *[!\ -~]*|*'"'*|*'\'*) fail 'paths must be printable ASCII without double quotes/backslashes' ;; esac
done
ROOT=$(CDPATH= cd -P -- "$ROOT" && pwd -P)
case "$OUT" in /*/*) ;; *) fail 'output must be absolute' ;; esac
NAME=${OUT##*/}
case "$NAME" in ''|.|..) fail 'invalid output name' ;; esac
PARENT=$(CDPATH= cd -P -- "${OUT%/*}" && pwd -P)
OUT=$PARENT/$NAME
for p in "$ROOT" "$OUT"; do
  case "$p" in *[!\ -~]*|*'"'*|*'\'*) fail 'unsupported canonical path characters' ;; esac
done
case "$OUT/" in "$ROOT/"*) fail 'output must be outside source checkout' ;; esac
case "$(/usr/bin/uname -sm)" in
  'Darwin arm64') HOST=macos-arm64 ;;
  'Linux aarch64') HOST=linux-arm64 ;;
  'Linux x86_64') HOST=linux-x86_64 ;;
  *) fail 'unsupported native host (no emulation fallback)' ;;
esac
[ ! -e "$OUT" ] && [ ! -L "$OUT" ] || fail 'output already exists'
/bin/mkdir -m 700 "$OUT"
printf 'seed setup evidence: %s\n' "$OUT" >&2

# Deliberately a strict reader of the checked-in, line-oriented seed.json schema,
# NOT a general JSON parser. Reformatting or duplicate selected fields fails shut.
# Full semantic manifest validation happens again in pure Ultra before stage S1.
/usr/bin/awk -v host="$HOST" '
  $0 == "      \"target\": \"" host "\"," {
    if (active || ++matches != 1) bad = 1
    active = 1
    next
  }
  active {
    if ($0 ~ /^    },?$/) {
      if (fields != 4) bad = 1
      active = 0
      next
    }
    key = ""
    if ($0 ~ /^      "filename": "[^"\\]+",$/) key = "filename"
    if ($0 ~ /^      "url": "[^"\\]+",$/) key = "url"
    if ($0 ~ /^      "sha256": "[0-9a-f]+",$/) key = "sha256"
    if ($0 ~ /^      "size_bytes": [0-9]+$/) key = "size_bytes"
    if (key == "" || seen[key]++) { bad = 1; next }
    expected[++fields] = key
    value = $0
    sub(/^      "[a-z_0-9]+": "?/, "", value)
    sub(/",?$/, "", value)
    values[key] = value
  }
  END {
    if (bad || active || matches != 1 || fields != 4 ||
        expected[1] != "filename" || expected[2] != "url" ||
        expected[3] != "sha256" || expected[4] != "size_bytes") exit 1
    print values["filename"]
    print values["url"]
    print values["sha256"]
    print values["size_bytes"]
  }
' "$ROOT/bootstrap/seed.json" > "$OUT/pin.txt" || fail 'unsupported or ambiguous host manifest entry'
{
  IFS= read -r FILENAME
  IFS= read -r URL
  IFS= read -r SHA
  IFS= read -r SIZE
} < "$OUT/pin.txt"
[ "$FILENAME" = "ultrac-$HOST" ] || fail 'unexpected filename'
case "$URL" in "https://github.com/leostera/ultralang/releases/download/"*/"$FILENAME") ;; *) fail 'unexpected seed URL' ;; esac
[ "${#SHA}" -eq 64 ] || fail 'expected exact SHA-256 pin'
[ "$SIZE" -gt 0 ] && [ "$SIZE" -le 16777216 ] || fail 'unexpected seed size'

# curl and the native OS hash utility are trusted setup capabilities, outside the
# offline pure-Ultra proof. Do not move hashing into the runtime proof phase.
/usr/bin/curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
  --connect-timeout 30 --max-time 300 --max-filesize "$SIZE" \
  --output "$OUT/S0.download" "$URL"
ACTUAL_SIZE=$(/usr/bin/wc -c < "$OUT/S0.download")
[ "$ACTUAL_SIZE" -eq "$SIZE" ] || fail 'seed size mismatch'
case "$HOST" in
  macos-arm64) HASH=$(/usr/bin/openssl dgst -sha256 -r "$OUT/S0.download") ;;
  *) HASH=$(/usr/bin/sha256sum "$OUT/S0.download") ;;
esac
ACTUAL_SHA=${HASH%% *}
[ "$ACTUAL_SHA" = "$SHA" ] || fail 'seed SHA-256 mismatch'
/bin/chmod 500 "$OUT/S0.download"
/bin/mv "$OUT/S0.download" "$OUT/S0"
printf 'host=%s\nsha256=%s\nsize_bytes=%s\ntrust_boundary=operator-reviewed manifest + OS-native pre-execution authentication\n' \
  "$HOST" "$SHA" "$SIZE" > "$OUT/authenticated.txt"
printf 'authenticated historical trust-root seed (not a current compiler): %s/S0\n' "$OUT"
