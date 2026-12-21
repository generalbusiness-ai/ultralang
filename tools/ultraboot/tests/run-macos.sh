#!/bin/sh
# Test-time adapter. Runtime entrypoint is ../run-macos.sh, which never uses Bun/tar.
set -eu
umask 022
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/../../.." && pwd -P)
SEED=${1:-/tmp/ultralang-bootstrap-v083-seed}
SEED_NAME=${SEED##*/}
SEED_PARENT=$(CDPATH= cd -P "${SEED%/*}" && pwd -P)
SEED=$SEED_PARENT/$SEED_NAME
PROOF=$(/usr/bin/mktemp -d /private/tmp/ultraboot-tests.XXXXXX)
printf 'ultraboot tests: %s\n' "$PROOF"
cd "$PROOF"
for unit in base runtime host inventory seed policy link; do
  /usr/bin/env -i PATH='' "$SEED" build --native "$ROOT/tools/ultraboot/tests/$unit/main.ultra" --lib-dir "$ROOT/lib" -o "$PROOF/$unit"
done
/usr/bin/env -i PATH='' "$PROOF/base" > "$PROOF/base.log"
/usr/bin/env -i PATH='' "$PROOF/runtime" "$PROOF/runtime-output" > "$PROOF/runtime.log"
/usr/bin/env -i PATH='' "$PROOF/host" "$PROOF/host-output" > "$PROOF/host.log"
/usr/bin/env -i PATH='' "$PROOF/inventory" "$ROOT" > "$PROOF/inventory.log"
/usr/bin/env -i PATH='' "$PROOF/seed" "$ROOT" "$SEED" > "$PROOF/seed.log"
/bin/mkdir "$PROOF/policy-control"
/usr/bin/env -i PATH='' "$PROOF/policy" "$ROOT" "$SEED" "$PROOF/policy-output" "$PROOF/policy-control" > "$PROOF/policy.log"
/usr/bin/env -i PATH='' "$PROOF/link" > "$PROOF/link.log"
/usr/bin/env -i PATH='' "$SEED" test --native "$ROOT/tools/ultraboot/tests/behavior/main.ultra" --lib-dir "$ROOT/lib" > "$PROOF/behavior.log"
/usr/bin/env -i PATH='' "$SEED" test --native "$ROOT/tools/ultraboot/tests/linux/policy.ultra" --lib-dir "$ROOT/lib" > "$PROOF/linux-policy.log"
/usr/bin/env -i PATH='' "$SEED" test --native "$ROOT/tools/ultraboot/tests/pure/main.ultra" --lib-dir "$ROOT/lib" > "$PROOF/pure-driver.log"
/usr/bin/env -i PATH='' "$SEED" build --native "$ROOT/tools/ultraboot/main.ultra" --lib-dir "$ROOT/lib" -o "$PROOF/ultraboot"
/usr/bin/env -i PATH='' "$SEED" build --native "$ROOT/tools/ultraboot/tests/contracts/main.ultra" --lib-dir "$ROOT/lib" -o "$PROOF/contracts"
/usr/bin/env -i PATH='' "$PROOF/contracts" "$ROOT" "$SEED" "$PROOF/ultraboot" "$PROOF/contracts-output" > "$PROOF/contracts.log"
OUT="$PROOF/native" SEED="$SEED" sh "$ROOT/tools/ultraboot/tests/native/run.sh" > "$PROOF/native.log"
ULTRABOOT_SEED="$SEED" sh "$ROOT/tools/ultraboot/tests/wasm/run.sh" > "$PROOF/wasm.log"
ULTRABOOT_SEED="$SEED" sh "$ROOT/tools/ultraboot/tests/archive/run.sh" > "$PROOF/archive.log"
printf 'PASS: helpers, JSON/seed/driver contracts, behavior, native, WASM/WASI, archive suites\nproof: %s\n' "$PROOF" | tee "$PROOF/summary.txt"
