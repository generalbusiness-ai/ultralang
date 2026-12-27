#!/usr/bin/env bash
# Kernel checks have no dependency on an Ultra binary.
set -euo pipefail
cd "$(dirname "$0")"
lake build
lake env lean -DwarningAsError=true Audit.lean
lake env leanchecker Ultra
