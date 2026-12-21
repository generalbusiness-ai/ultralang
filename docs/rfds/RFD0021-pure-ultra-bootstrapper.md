# RFD0021 - Pure-Ultra Bootstrapper

- Feature Name: `pure-ultra-bootstrapper`
- Status: Proposed (Candidate Implementation Snapshot)
- Author: `ultraboot`
- Start Date: `2026-12-21`
- Extends: `RFD0005`, `RFD0008`, `RFD0012`

## Summary

`tools/ultraboot/` implements seed verification, current-source bootstrap, behavioral
verification, ten-target container validation, deterministic release packaging,
secure bounded extraction, and installed-only regeneration in UltraLang. The
runtime needs no Python, Rust/C compiler, linker, host hashing, tar, or gzip tool.
A small macOS ARM64 shell adapter remains an explicit **native security boundary**:
it supplies Seatbelt profiles, a minimal environment, umask, and a required profile
handoff. This candidate does not change stable releases, replace Rust, publish
artifacts, or put the bootstrap tool into the compiler's producer graph.

## Motivation

RFD0012's candidate removed the Rust/C execution dependency but retained Python
for orchestration, byte parsing, hashing, archive handling, and installation.
Those operations can now be checked by a native executable compiled directly
with the pinned historical seed. Keeping them in a separate tool avoids changing
the compiler merely to build or verify its release artifacts.

## Goals and Non-goals

- Verify the committed v0.83.0 macOS ARM64 pin, execute a private checked S0 copy,
  build exactly S1, S2, and S3, and require byte-exact S2==S3 on the first comparison.
- Exercise all three stages and port the eight selfhost verification gates without
  running `scripts/bootstrap.py` or `scripts/selfhost-verify.sh`.
- Structurally validate the exact ten outputs; make ten self-contained source/library
  capsules, a deterministic bundle, and sorted `SHA256SUMS` using Ultra only.
- Execute the installed compiler without readable access to the original checkout,
  original seed, private source/stages/targets/packages, or driver-control directory.
  Recover and regenerate the compiler and all ten seeds exactly.
- Fail closed and preserve machine-readable errors, actual statuses and raw logs.
- No new builtins, compiler backend, native runtime, arbitrary chmod, stable CLI
  cutover, downloads, foreign execution, instruction/type validation, signature
  authenticity, diverse compilation, or bootstrap-from-nothing claim.

## Guide-level Explanation

Start with an **already independently verified** pinned native seed. The first
execution of any compiler is necessarily a trust-root decision; a verifier built
by an untrusted compiler cannot authenticate that compiler retroactively.

```sh
sh tools/ultraboot/run-macos.sh \
  --source-root "$PWD" \
  --seed /private/tmp/ultralang-bootstrap-v083-seed \
  --out /private/tmp/my-new-ultraboot-proof
```

The output must be absent and outside the checkout. Success requires the complete
wrapper flow, not a successful build command or an empty `PATH`. `report.json`
contains `success:true` only after installed verification and final auditing.
The native control directory is printed and retained outside the checkout too.
See [`tools/ultraboot/README.md`](../../tools/ultraboot/README.md) for outputs,
subcommands, tests, and explicit limitations.

## Reference-level Explanation

### Boundaries and Producer Graph

`base.ultra` provides first-error preservation, subtraction-based spans, checked
endian reads, byte equality, and paths. `runtime.ultra` owns checked reads/writes,
JSON/shell quoting, command journaling, and the native exclusive-directory helper.
`seed.ultra` uses the existing standard JSON and SHA-256 libraries; decoded duplicate
JSON keys are rejected, including escape aliases. The published dirty seed provenance
is preserved verbatim, never relabeled a clean-source build.

`inventory.ultra` captures sorted relative paths, lengths, SHA-256 values, and bytes
for `lib/**/*.ultra`, `examples/ultrac/**/*.ultra`, and `bootstrap/seed.json`.
Verification-only example inputs have a separate inventory. Both sets are copied
into a private frozen tree; readback and inventories are checked before/after stage
transitions and after verification. Original and frozen inputs must remain unchanged.
Only these declared producer inputs create S1/S2/S3. No `tools/ultraboot` source is
added to `examples/ultrac`, and Rust never produces a native bootstrap stage.

`validate_native*.ultra` and `validate_wasm.ultra` port bounded container checks
from `scripts/bootstrap_targets.py`. Checks cover architecture, tables/ranges,
entries/exports, signature **layout**, and declared import ABI. File offsets reject
negative/high-bit values; virtual addresses retain unsigned 64-bit semantics.
Structural acceptance is deliberately not a loader, instruction validator,
cryptographic signature verifier, or foreign execution proof. The release WASI
compiler gate additionally requires the exact 19 unique Preview1 imports and all
name/signature pairs emitted by `lib/compiler/wasm.ultra`; the generic reference
parser remains a separate, deliberately broader structural API.

`verify.ultra` checks native compile/execute/run/check/test and intentional failures
under S1/S2/S3, then spec, COI, all native library tests, fixed point, cross seeds,
pull/rebuild identity, live schema lifecycle, and deterministic simulation tests.
Failure assertions require both the expected exit and diagnostic, not merely any
nonzero exit.

### Mandatory Native Profile Handoff

macOS permits an already-confined process to reapply its existing Seatbelt profile
but rejects the tested switch to a different stricter profile (`sandbox_apply:
Operation not permitted`). There is **no unconfined fallback**. The native adapter
therefore has three explicit phases:

1. **Build:** an Ultra driver under the build profile verifies S0, freezes inputs,
   proves S2==S3, verifies behavior/targets, packages and extracts the host capsule.
   It writes `success:false`, `status:awaiting-installed-verifier`, and exits **75**.
2. **Installed:** the adapter launches the **extracted** `bin/ultraboot` under a new
   mandatory installed profile. Its source/seed denial probes, network probe,
   compiler self-rebuild, exact ten-target regeneration, and ten seed pull/rebuilds
   must pass. Every compiler/program descendant inherits that profile.
3. **Finish:** under the original build profile, the pure finalizer consumes the
   actual installed child status and log. It rechecks both source inventories,
   stage/target bytes, all archive/bundle digests, checksum inventory, installed
   policy, regenerated compiler, and all ten installed seed artifacts. Only then
   does it publish `success:true`. `build-report.json` preserves the pending phase.

The build and installed profiles deny networking and use executable allowlists.
Absolute Python, Rust, C and linker attempts are probed, including seed-byte aliases
with forbidden tool names. A successful ephemeral-port TCP bind by the same driver
outside Seatbelt calibrates the syscall that must fail inside. Native execution
is not inferred from `PATH`. Normal filesystem access remains available for library
test fixtures; installed mode explicitly denies the named original input trees.
This is not a general filesystem jail or a defense against a concurrent same-user
filesystem writer. Optional lipo/codesign/Rosetta oracles are unavailable and reported
as unexercised; `/usr/bin/file` is the allowed optional external inspector.

The pinned runtime's `proc_exec` uses `/bin/sh`; commands quote every argument.
A normal shell dispatch inside Seatbelt sets `_` to the actual compiler image,
which permits native host detection without an unauthorized `uname` fallback.
The adapter supplies `env -i PATH=''`; shells may introduce their own `_`, `PWD`,
and `SHLVL`. The adapter changes into private control/install directories rather
than inheriting a potentially dirty checkout as the children's working directory.
Logs record the actual wrapper argv, combined output, expected/actual
status, output length/digest, and native installed-profile handoff.

### Deterministic Release and Extraction

`release.ultra` sorts member names and emits ten `ultralang-TARGET.tar.gz`
capsules. Each contains its compiler plus libraries, compiler sources, seed
manifest, canonical source inventory, and a deterministic ten-target manifest.
The host capsule also contains the verified driver as `bin/ultraboot`.
`ultralang-bootstrap-bundle.tar.gz` contains all capsules, their checksums, source
inventory, and manifest. Top-level `SHA256SUMS` includes ten raw targets, ten
capsules, and the bundle; the checksum file does not hash itself. Every capsule
and the bundle are independently built twice and compared byte-for-byte.

`archive.ultra` implements USTAR plus bounded gzip/DEFLATE extraction. UID/GID/mtime
are zero; gzip has fixed metadata. Raw/compressed bytes are capped at 128 MiB and
explicit entries at 100,000. Full validation precedes filesystem mutation. Unsafe
paths, case aliases, duplicate paths, links, devices, conflicting ancestors,
malformed headers/numbers/checksums, truncation, trailing gzip data/members, CRC/size
mismatch, and expansion beyond the cap are rejected. Extraction requires an absent
destination under the private exclusive output root; failures can leave partial
new output, never merge into an existing installation.

S0 has no general chmod or descriptor-relative no-follow API. `/bin/mkdir -m700`
atomically claims the output root; recursive `dir_create` alone cannot do that.
With adapter umask022, extraction supports the runtime's exact modes: directories
0755, Mach-O/ELF-magic files0755, other files0644. Unsupported requested extraction
modes fail before mutation. PE/WASM capsule binaries use0644; archive headers do
not falsely promise arbitrary permission preservation. Same-user mutation of the
private tree is excluded from the threat model and cannot be solved by lstat checks.

### Failure, Compatibility, and Rollout

Error codes/offsets retain the first failure. Output roots and finalization claims
are exclusive. Missing seed, unsupported host, invalid policy, unexpected child
status, source/artifact drift, pending/failed installed phase, and failed exact
regeneration cannot produce success. Failed proof trees and native control logs
remain external for inspection; no retry-until-stable loop exists.

The Python scripts remain historical/reference and existing workflow entrypoints;
this tool supplies a replacement **candidate path**, not an unauthorized production
release migration. No `ultra = ultrac` alias or stable command removal occurs.
Linux/Windows host adapters, downloading, signatures and publication require separate
work. Promotion should follow an independent review of the clean commit and retained
native proof, not this document's implementation status alone.

## Drawbacks and Alternatives

- Maintaining bounded format/archive parsers in Ultra adds substantial code and tests.
- Full in-memory snapshots/archives consume more memory than streaming tooling;
  library/CLI tests still use native temporary fixture paths.
- The explicit native profile handoff is more complex than a single unsandboxed
  Python parent, but exposes rather than hides the actual kernel boundary.
- Using Python/host tar/hash tools is simpler but does not remove those dependencies.
- New runtime primitives could provide atomic descriptor-relative extraction and
  chmod; they are intentionally not smuggled into this bootstrap change.
- Doing nothing retains the RFD0012 Python dependency and does not meet this task.

## Validation and Open Questions

Direct pinned-S0 unit drivers cover checked helpers, duplicate JSON keys, seed
mismatches without stage execution, mandatory isolation, existing-output preservation,
pending-status behavior, source drift and artifact drift. Native/WASM fixtures include
fresh compiler positives, malformed/truncated structures and declared ABI mutations.
Archive tests include independent test-time system-tar/JavaScript interoperability;
those oracles are not runtime dependencies. End-to-end proof additionally requires
all behavioral gates, deterministic packages, installed read/exec/network denial,
and byte-exact compiler/all-seed regeneration.

Before production promotion: independently review parser/resource limits and native
handoff provenance; decide the stable release workflow migration separately. Future
host adapters and stronger filesystem primitives remain non-binding follow-ups.
