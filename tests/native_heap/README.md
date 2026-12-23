# Native overflow-slab lifecycle check

This is an independent **macOS ARM64 OS oracle**, not a compiler/backend,
performance benchmark, Wasm test, or replacement for three-host primary CI.
The fixture is `../fixtures/native_slab_lifetime.ultra`; do not blanket-execute
fixture trees or foreign outputs.

First authenticate the unchanged pinned S0 and finish the exact clean-HEAD
primary proof in `tools/ultraboot/ci/README.md`. Build the fixture with that
proof's actual S3 into a fresh external directory, under a supplemental
Seatbelt profile preserving source/seed-write, network and forbidden-tool
denials and allowing the exact S3/new generated binary. Retain the source
commit/status, fixture/source hashes, full build argv/log and producer hash.
Do not retry failed confinement outside its profile.

Run the independent oracle **outside** compiler confinement (Node and ps are
not granted to the compiler or generated program):

```sh
node tests/native_heap/run-slab-mapping-check.mjs \
  /absolute/new-output/native-slab-fixture \
  /absolute/new-output/supplemental.sb \
  /absolute/absent-results-directory candidate-1 FULL_COMPILER_SOURCE_SHA
```

The adapter accepts only native ARM64 Mach-O on macOS ARM64 and always launches
through Seatbelt. It caps child CPU/wall time at 15 seconds and captured logs at
64 KiB; no unsandboxed/foreign fallback exists. The fixed workload warms one
call, then makes six calls with two 64 MiB temporary payloads each. A deliberately
returned 64 MiB caller buffer remains live throughout. Peak candidate temporary
payload is 128 MiB, not an exhaustion workload. The stock producer's negative
control can retain up to fourteen temporary payload mappings over the complete
warmup/window; do not increase the counts into a stress test.

At stdin barriers, the parent reads the target PID's `ps -o vsz=` before and
after the measured calls. The fixture separately verifies scalar returns,
cursor/zero reuse and the live caller handle. Success requires exit0, exact
protocol output and **zero net VSZ growth after warmup**. VSZ is KiB, not RSS;
this does not measure throughput, latency, scheduling overlap or general
escaping-object reclamation. Warmup bounds stack-path variation. Preserve
`progress.json`, both raw ps samples, stdout/stderr, the exact copied profile,
input hashes and final `results.json`, including failures.

For a bounded negative control, rebuild the same fixture using the separately
qualified stock `7d43e7f` S3 into another fresh output, under the same boundary.
Pass its full compiler commit and a `baseline-*` label. A nonzero result is
expected: retained mappings/cursor mismatch must not be relabeled a pass.
Repeat fresh-process candidate runs before interpreting resource observations.
Native Linux mapping evidence requires its own authorized offline adapter;
this macOS-only launcher must not be weakened to accommodate it.
