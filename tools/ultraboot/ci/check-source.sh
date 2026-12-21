#!/bin/sh
# Setup-only Git/configuration checks, before the offline native proof.
set -eu
files=$(git ls-files '*.rs' '*.py' 'Cargo.toml' 'Cargo.lock' '*.c' '*.h' '*.cc' '*.cpp' '*.cxx' '*.hpp')
[ -z "$files" ] || { printf 'forbidden tracked implementation files:\n%s\n' "$files" >&2; exit 1; }
if grep -R -n -i -E 'cargo|rustc|python3|scripts/bootstrap' .github/workflows; then
  printf 'legacy workflow dependency remains\n' >&2
  exit 1
fi
[ -z "$(git status --porcelain)" ] || { printf 'proof requires a clean exact-HEAD checkout\n' >&2; exit 1; }
printf 'pure-source contract: zero legacy implementation files or workflow dependencies\n'
