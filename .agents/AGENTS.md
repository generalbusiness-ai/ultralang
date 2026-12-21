# UltraLang — native toolchain agent manual

Read this manual and run `ultra spec` before writing source. The authoritative
implementation is Ultra itself; historical release behavior is not a promise
that an old command or backend is still available.

## Repository rules

- Integrate directly to `main`, without modifying another worker's checkout.
- Keep CLI shims thin; implement reusable behavior in `lib/`.
- Record architectural decisions in [RFDs](../docs/rfds/).
- Preserve the pinned historical S0 and native confinement. Never substitute a
  compiler, mutate the seed, or retry a failed proof outside its sandbox.
- Preflight unit tests may run while editing. Final integration/release proofs
  require an exact committed HEAD with empty `git status --porcelain`.
- Keep declared test identities, actual executions, failures, and raw logs.
  Neither a summary alone nor skipping a broken suite is proof.
- There are no retired host-language implementation files or build manifests.
  `tools/ultraboot/ci/check-source.sh` enforces that source/workflow boundary.

## Bootstrap and native commands

Follow [the primary CI guide](../tools/ultraboot/ci/README.md): authenticate the
host's `bootstrap/seed.json` artifact before executing it, then run the offline
native proof in a fresh external directory. Development/execution hosts are
macOS ARM64, Linux ARM64 and Linux x86_64. Unsupported kernel/security facilities
fail closed. Linux proofs run non-root in the documented minimal container,
with no network and read-only source/seed mounts.

Successful proof outputs include:

- `proof/bootstrap/stages/S3`: actual self-hosted `ultrac`.
- `proof/current-s3/native-cli/ultra-S3`: real native `ultra`, built from
  `examples/ultra/`, not a renamed compiler or shell wrapper.
- Compiler and CLI S2/S3 byte-equality reports, ten-target outputs, installed-only
  regeneration, complete positive test inventories and command journals.

Use absolute verified binary paths, or explicitly put those binaries on PATH.
Set `ULTRA_LIB_PATH` to the checkout's absolute `lib/` path:

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ultra spec
ultra check examples/ultrawc
ultra build examples/ultrawc -o /some/new/external/ultrawc
ultra build examples/ultrawc --target all -o /some/new/external/prefix
ultra run examples/ultrawc -- -l input.txt
ultra run --bench 3 examples/ultrawc -- -l input.txt
ultra test lib
ultra test tests/lang tests/compiler
ultra test examples/ultrawc/tests/suite.ultra
ultra pull /some/artifact -o /some/new/external/recovered.ultra
ultra live init state.uliv schema.ultra
ultra live inspect state.uliv
ultra live swap state.uliv newer-schema.ultra
ultra live rollback state.uliv
```

`ultra test` has no `--lib-dir` option: use `ULTRA_LIB_PATH`. Its `--filter`
selects case names; `--aot` is a native execution spelling, not a separate JIT.
Build/pull create new files; choose absent output paths. Run/test launch the
actual native host image through owned temporary-artifact capabilities.

`ultrac` remains the explicit bootstrap/compiler interface:

```sh
ultrac build --native examples/ultrac --lib-dir lib -o /some/new/external/ultrac
ultrac test --native lib --lib-dir lib
ultrac build --native --target all examples/ultrawc --lib-dir lib -o /some/new/external/prefix
```

Always use `--native` for this compiler interface; the primary `ultra` CLI is
native by default. Ten emission targets are macOS ARM64/x86_64/universal,
Linux ARM64/x86_64/RISC-V64, Windows ARM64/x86_64, Wasm and WASI. Emitting a
foreign artifact is not executing it or proving its full runtime capabilities.

## Honest product boundaries

- No JIT, pure-function JSON invocation, REPL, `--from`, `--against`, or
  PID/socket live-service compatibility is implied. Unsupported routes reject.
- `ultra live` operates on scalar-register ULIV checkpoints. It checks covered
  schemas and migrated current values, but persistence is cooperative
  single-writer, not crash-atomic, durable, or compare-and-swap storage.
- Process benchmark records measure spawn/execute/wait. They exclude compilation
  and temporary-artifact creation/sealing/disposal; functional smoke samples are
  not a comparative performance claim.
- Verification must reject unsupported coverage, never silently prove it.
  Any exploration bound or incomplete evaluation requires
  `exhaustive:false`. Do not generalize a bounded result to a universal proof.
- The historical S0 release manifest says `dirty:true`. The pinned seed is an
  explicit trust root, not clean-source attestation, diverse compilation, or
  bootstrap from nothing.
- OS boundary helpers and test-only independent OS CLI oracles (including
  Perl-backed shasum) are explicit dependencies, not toolchain implementations.
  Core hashing, archives and verification remain Ultra.
- Compiler capsules contain `bin/ultrac`; the build-host capsule also contains
  ultraboot. Native CLI proof binaries are separate retained artifacts, not an
  invented `bin/ultra` alias. Publishing/installer changes require separate
  authorization. Do not claim that a source cutover republishes old releases.

## Language and module essentials

- `arg_ptr 0` is the first user argument, not argv[0].
- Put all `guard` checks before transaction writes. `emit` returns 1; use an
  explicit return when a transaction's return value matters.
- Use named domain structs and typed handles. Never forge handles from raw
  integers or replace complete evaluation with a success-shaped placeholder.
- Prefer `ext:0`; native CLI support does not promise historical FFI examples run.
- `use ./relative`, `use ../shared`, `use pkg/module`, and `use ... as alias`
  resolve module graphs; `lib.ultra` defines package entry points. Library
  discovery supports `ULTRA_LIB_PATH`, explicit compiler library paths and
  ancestor `lib/` directories. No package registration manifest is required.
- Leading-underscore names are file-private. Optional `export name` restricts
  external visibility. Diamond imports deduplicate.
- Inline `test name ... end` blocks use `assert`, `assert_eq`, `assert_ne`.
  Native CLI catalogs execute requested files' tests, not imported tests.
- Read `ultra spec` for exact syntax and `lib/` for public API definitions.

## Source map

| Path | Responsibility |
| --- | --- |
| `examples/ultra/`, `lib/cli/` | Native user CLI, original-source loader/coverage checks, argv, owned process/artifact lifecycle, test frontend, checkpoint/pull/benchmark routes |
| `examples/ultrac/`, `lib/compiler/` | Self-hosted compiler, loader, SSA IR, optimizations and direct target/runtime emission |
| `tools/ultraboot/` | Pinned-seed bootstrap, pure format/archive validators, packaging, installed-only regeneration, test inventory |
| `lib/std/` | Core collections/codecs, checker, scalar checker, live/pull, DST and oracle helpers |
| `lib/{web,crypto,encoding,binfmt}/` | Web protocols, established crypto implementations, codecs and binary/container emitters |
| `lib/{fiber,actor,net,auth,storage,trace}/` | Fibers, OTP supervision, networking, authentication, storage and observability |
| `tests/lang/`, `tests/compiler/` | Positive language/compiler regressions |
| `tests/fixtures/`, `tests/native_cli/fixtures/` | Mixed deliberate negative inputs and retained audit fixtures, never blanket positive roots |
| `tests/cli_harness.ultra`, `examples/*/tests/suite.ultra` | Pure native application/differential tests |
| `sites/ultra.leostera.dev/` | Pure-Ultra site generation and browser Wasm assets |
| `eval/`, `evals/`, `docs/benchmarks/` | Historical evidence and independent evaluation tools; not the bootstrap runtime |

Primary CI discovers every positive declaration: currently 377 library +11
language +8 compiler +39 example tests =435, separately through ultrac and native
ultra. This is an observed baseline, never a discovery cap. Negative fixture
trees are not positive roots. CLI protocol-parser tests run separately.

Historical benchmark/release records remain historical: consult
[the audited scorecard](../docs/benchmarks/c84c86e.md), RFDs and Git history,
rather than treating retired commands as current instructions.
