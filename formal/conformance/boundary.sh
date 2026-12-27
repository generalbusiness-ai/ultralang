#!/usr/bin/env bash
# Run after formal/check.sh with the same verified CLI as check.sh.
# ULTRA=/absolute/native/ultra ULTRA_ULTRAC=/absolute/S3 \
#   bash formal/conformance/boundary.sh /absolute/new/output
# Keep each complete source, compiler log and failure for independent review.
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${ULTRA:?set ULTRA to the verified native CLI}"
: "${ULTRA_ULTRAC:?set ULTRA_ULTRAC to S3}"
work=${1:?expected a fresh absolute directory}
[[ "$work" == /* && ! -e "$work" ]]
mkdir -m 700 "$work"
work=$(cd "$work" && pwd -P)
export BENCH_WORK="$work"
(cd formal && lake env lean -DwarningAsError=true --run conformance/Boundary.lean "$work")
[[ $(wc -l < "$work/boundary.expect") -eq 1102 ]]
while read -r name expected; do
  stem="$work/$name"
  if bench/macos.sh "$ULTRA" check "$stem.ultra" </dev/null > "$stem.log" 2>&1; then
    actual=1
  else
    code=$?
    # A parser error, a compiler failure or a broken sandbox cannot count
    # as evidence that a type mismatch was caught.
    # A rejected return could mask a missing block check on the local.
    # Require the diagnostic to name the actual boundary in these cases.
    if [[ $name == ifblock-* || $name == matchblock-* ]]; then
      actual=error
      if [[ $code == 1 ]] && grep -Fq 'type mismatch in block value:' "$stem.log"; then
        actual=0
      fi
    elif [[ $name == omittedreturn-*-to-i64 ]]; then
      actual=error
      if [[ $code == 1 ]] && grep -Eq 'this function returns .+: add .+ to its header' "$stem.log"; then
        actual=0
      fi
    elif [[ $code == 1 ]] && grep -Fq 'type mismatch' "$stem.log"; then
      actual=0
    elif [[ $code == 1 && $name == unary-*-to-i64 ]] &&
        grep -Fq 'cannot use - on ' "$stem.log"; then
      actual=0
    elif [[ $code == 1 && ( $name == key-i64-to-str || $name == key-i64-to-bytes ) ]] &&
        grep -Fq 'slice argument expects bytes, slice, or string literal, got i64' "$stem.log"; then
      actual=0
    else
      actual=error
    fi
  fi
  echo "$name $actual" >> "$work/boundary.actual"
  if [[ $actual != "$expected" ]]; then
    echo "$name expected $expected got $actual" >> "$work/boundary.failures"
  fi
done < "$work/boundary.expect"
if [[ -s "$work/boundary.failures" ]]; then
  cut -d- -f1 "$work/boundary.failures" | sort | uniq -c >&2
  echo "Number boundary discrepancies in $work/boundary.failures" >&2
  exit 1
fi
cmp "$work/boundary.expect" "$work/boundary.actual"
echo 'All 1102 number boundary checks matched'
