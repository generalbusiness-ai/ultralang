# Bounded WASM/WASI allocation-failure regression (#1)

This is a dedicated host-driven harness, **not** a native positive test root.
It does not change the shared corpus lists, bootstrap seed, or confinement rules.

## Run

First authenticate the unchanged host-specific S0 using `bootstrap/seed.json`
and authenticate the retained producer against its successful bootstrap report.
On macOS ARM64, supply the existing CI supplemental Seatbelt template from
`tools/ultraboot/ci/run-candidate.sh`, parameterized with this checkout's source
path and your fresh external output parent. Keep every denial and executable
capability unchanged; the new output must lie under its private `current-s3`
allowance. Do not grant Node to the compiler sandbox.

```sh
sh tests/wasm_alloc_oom/run-alloc-oom.sh \
  /absolute/verified/proof/bootstrap/stages/S3 \
  /absolute/private/supplemental.sb \
  /absolute/private/current-s3/new-oom-run
```

The adapter builds a fresh native `ultrac` from **this checkout**, then emits
both fixtures with that compiler. Every Ultra compilation runs confined, with
empty PATH and an explicit library path. Node's WebAssembly engine and actual
`node:wasi` Preview 1 implementation are independent test-only execution
oracles outside that compiler sandbox. They are not compiler substitutes.
Each command, build log/exit code, source HEAD/status and full SHA-256 file
manifest, retained producer/seed-manifest/profile hash, generated-artifact
hash, allocator diff, capped module, WASI stdout file and individual test result
is retained in the fresh output. OS hashing utilities run only in the outer
setup/evidence adapter, never in the compiler sandbox. This is a pre-build
input ledger, not a frozen tree or a concurrent-mutation proof. Use an isolated
checkout without concurrent writers. The retained baseline producer's frozen
source and build journal must come from its separate authenticated proof; this
adapter does not create that baseline proof.

The oracle can also run against already-emitted artifacts on a Node host:

```sh
node tests/wasm_alloc_oom/run-bounded-alloc-oom.mjs \
  /absolute/program.wasm /absolute/program.wasi.wasm /absolute/new-oracle-output
```

## Contract

Only the module's memory-section maximum is lowered: initial pages and all
instructions, data, globals and exports remain unchanged. Unexpected memory
layouts fail closed. Each instance is limited to at most 32 pages (currently
16 for failure and 17 for growth, about 1 MiB), even for enormous requested
sizes. An external Node parent kills the oracle subprocess after 30 seconds,
including a stuck synchronous Wasm loop. There is no allocation-pressure test
and no 4 GiB memory reservation.

The 36 cases cover:

- non-positive sizes still allocate eight bytes; positive sizes align and zero;
- successful one-page growth and an exact-page-end allocation;
- failed growth traps with explicit `unreachable`, never null/normal return or
  an incidental bounds trap, and preserves the cursor, existing data and an
  explicit sentinel at address zero before the next valid exported call;
- signed-i32 alignment boundaries, wasm32 truncation, end-pointer wrap and
  oversized positive i64 sizes;
- `bytes_new` propagating allocation failure;
- repeated exported user calls reaching bounded exhaustion;
- real WASI startup success, repeated `_start`, and failure/retry without a
  misleading completion line;
- two failed then two valid `_start` calls on the **same** WASI instance. That
  case wraps only real WASI `args_get` to change argv[1] from the failing size
  to equal-width zero-padded `64`; code, globals, heap pointer and all other
  WASI imports remain untouched.

WASM's direct runtime `alloc` export intentionally tests the primitive without
function-return reclamation. The user-call test returns its allocation handle,
so an independent reclamation change must preserve that escaping allocation.

## Initial evidence

Baseline: `7d43e7f5862e9788cdc93f476e25c7d668c56b39`. Retained producer source:
`80e6af1` (not this baseline); therefore both baseline and patched native
producers were rebuilt from the working checkout before fixture emission.

Authenticated S0: SHA-256
`37be1d7e670f50c19aff14db8a84f1c52182368c460ec03db644332f38d15bf4`,
3,052,354 bytes. The historical release manifest declares `dirty:true`; this
is the explicit published trust root, not clean-source/diverse attestation.
Retained S3: SHA-256
`b75e9cd7b81a7626d17c089160038d68ca4d8937116b3661d29267d3baae4422`,
matching the successful retained S2==S3 report. No seed bytes were changed.

Initial local raw evidence is under
`/private/tmp/ultra-wasm-oom-run.9a4752d6/`:

- baseline oracle: **10/35**; failed growth returns null, WASI completes
  normally, and oversized requests can shrink to eight bytes;
- patched oracle: **35/35** (`current-s3/patched-harness/oracle/`);
- native compiler invocation: **19/19**, including imported fmt tests;
- native Wasm binary-format tests: **12/12**.

The follow-up sentinel/recovery/watchdog harness passes **36/36** on the patched
producer, versus **10/36** on the original baseline artifacts. Raw results are
in `current-s3/recovery-harness/oracle/` and `baseline-recovery-oracle/`.

The final code/test proof is tied to clean commit
`acc573054218b706219e8426d1e04d0de75e582b`. It instead uses the CI owner's
fresh exact-baseline S3 from
`/private/tmp/ultralang-positive-discovery.U0iKPI/bootstrap-baseline/`, SHA-256
`4414487982e3f7a3afd9ac26fd3637abdcab9465b9203222cecea5537f855a06`.
Its `report.json`, `calls.jsonl`, `source-inventory.json` and frozen `source/`
record the baseline build separately from this adapter. Every frozen source
file was independently byte-matched to the exact `7d43e7f` Git archive.

That producer rebuilt the patched native compiler from the clean proof commit;
the patched compiler then rebuilt itself byte-identically. Final oracle,
compiler and binary-format results are **36/36**, **19/19** and **12/12**.
The final patched and baseline receipts are respectively under
`current-s3/exact-baseline-producer-patched-harness/` and
`current-s3/exact-baseline-artifacts/` in the OOM evidence root above.
`final-proof-summary.json` records full hashes, commands and lineage.
These receipts remain evidence for that exact code/test commit, not a later
documentation-only commit or a new patched S0-to-S3 bootstrap.

Two incorrect supplemental compiler-suite launches are retained, not hidden:
11/19 with the build-only empty-PATH profile (missing fixture helpers), then
18/19 with the documented test profile but wrong working directory (relative
example path). The final invocation uses the unchanged documented test-only
profile/environment and the checkout working directory, and passes 19/19.
A denied `/usr/bin/uname` diagnostic on native `test` remains in its raw log;
no executable permission was added to suppress it.

## Limits

The zero-byte assertions inspect fresh, zero-initialized Wasm memory. They do
not independently demonstrate the explicit allocator clearing loop; its
correctness here is supported by static review under the aligned nonzero heap
cursor invariant. No dirty/reused-memory clearing test is claimed.

Likewise, oversized requests under the small page cap establish explicit
failure without shrinking the request. They do not establish successful
allocations above 2 GiB or actual full-4-GiB behavior.

This fixes only the emitted allocator primitive. It does not implement memory
reclamation, add recoverable OOM handling, or undo earlier allocations in a
multi-allocation operation. Upstream helper arithmetic (for example
`arr_alloc` multiplication or collection-capacity arithmetic before calling
`alloc`) is outside this change: an already-wrapped value cannot be recovered
by this primitive. Actual 4 GiB memory, engine/resource-specific failures,
other emitters, and the full three-host primary CI proof are not tested here.
The i32 cursor deliberately cannot represent an exclusive end of 2^32; that
request traps instead of wrapping the cursor to zero.
