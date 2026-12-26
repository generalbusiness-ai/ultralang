#!/usr/bin/env bash
set -euo pipefail

# Build and deploy `sites/ultra-pkg-proxy/` via the `cf` CLI (never CLOUDFLARE_API_TOKEN).
#
# --mode catalog selects the isolated read-only /pkg/catalog Worker.
# Usage:
#   bash sites/ultra-pkg-proxy/deploy.sh [--profile personal] [--mode staging|production|catalog] [--engine ultra|js] [--ultrac <path>] [--dry-run]

DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROFILE="personal"
MODE="staging"
ENGINE="ultra"
ULTRAC_BIN="ultrac"
DRY_RUN=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --profile) PROFILE="$2"; shift 2 ;;
    --mode) MODE="$2"; shift 2 ;;
    --engine) ENGINE="$2"; shift 2 ;;
    --ultrac) ULTRAC_BIN="$2"; shift 2 ;;
    --dry-run) DRY_RUN="--dry-run"; shift ;;
    -h|--help)
      printf 'Usage: %s [--profile <name>] [--mode staging|production|catalog] [--engine ultra|js] [--ultrac <path>] [--dry-run]\n' "$0"
      exit 0
      ;;
    *)
      printf 'deploy.sh: unknown option: %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

cd "$DIR"
node "$DIR/build.mjs" --mode "$MODE" --engine "$ENGINE" --ultrac "$ULTRAC_BIN"

# Enforce cf CLI OAuth session profile (never CLOUDFLARE_API_TOKEN)
env -u CLOUDFLARE_API_TOKEN XDG_CONFIG_HOME="$HOME/.config" \
  cf deploy --prebuilt --profile "$PROFILE" --mode "$MODE" ${DRY_RUN:+$DRY_RUN}
