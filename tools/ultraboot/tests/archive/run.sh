#!/bin/sh
# Test-time orchestration only; the produced archive module invokes no subprocess.
set -eu
umask 022
repo=$(CDPATH= cd -- "$(dirname -- "$0")/../../../.." && pwd -P)
seed=${ULTRABOOT_SEED:-/tmp/ultralang-bootstrap-v083-seed}
proof=$(mktemp -d /private/tmp/ultraboot-archive-proof.XXXXXX)
printf 'archive proof: %s\n' "$proof"
env -i PATH='' "$seed" build --native "$repo/tools/ultraboot/tests/archive/main.ultra" -o "$proof/test" --lib-dir "$repo/lib"
env -i PATH='' "$seed" build --native "$repo/tools/ultraboot/tests/archive/interop.ultra" -o "$proof/interop" --lib-dir "$repo/lib"
mkdir "$proof/run"
env -i PATH='' "$proof/test" "$proof/run"
bun "$repo/tools/ultraboot/tests/archive/verify.mjs" "$proof/run" "$proof/interop"
# Independent system tar is a test oracle only, never a runtime dependency.
tar -tzf "$proof/run/bundle.tar.gz" > "$proof/listing.txt"
printf 'all archive tests PASS; artifacts: %s\n' "$proof"
