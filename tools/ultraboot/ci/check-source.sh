#!/bin/sh
# Setup-only Git/configuration checks, before the offline native proof.
set -eu
files=$(git ls-files '*.rs' '*.py' 'Cargo.toml' 'Cargo.lock' '*.c' '*.h' '*.cc' '*.cpp' '*.cxx' '*.hpp')
[ -z "$files" ] || { printf 'forbidden tracked implementation files:\n%s\n' "$files" >&2; exit 1; }
if grep -R -n -i -E 'cargo|rustc|python3|scripts/bootstrap' .github/workflows; then
  printf 'legacy workflow dependency remains\n' >&2
  exit 1
fi
bad_docs=$(
  {
    git ls-files 'docs/*.md' 'docs/**/*.md'
    if [ -d docs ]; then
      find docs -type f -name '*.md' | sed 's|^\./||'
    fi
  } | sort -u | grep -Ev '^docs/rfds/RFD[0-9]{4}-[^/]+\.md$' || true
)
[ -z "$bad_docs" ] || { printf 'forbidden non-RFD markdown under docs/ (only docs/rfds/RFDNNNN-*.md allowed):\n%s\n' "$bad_docs" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { printf 'proof requires a clean exact-HEAD checkout\n' >&2; exit 1; }
printf 'pure-source contract: zero legacy implementation files, workflow dependencies, or non-RFD docs\n'
