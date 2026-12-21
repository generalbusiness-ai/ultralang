# RFD0012 - Offline Rust-Free Bootstrap Candidate

- Feature Name: `rust-free-bootstrap-candidate`
- Status: Proposed (Candidate Implementation)
- Author: `bootstrap-cutover`
- Start Date: `2026-12-20`
- Extends: `RFD0005` (`zero-toolchain-bootstrap-cutover`), `RFD0008` (`any-to-any-cross-compilation`)

## Summary

Introduce an explicitly **candidate**, macOS ARM64 developer/release path: retrieve a
pinned native seed once, then rebuild the **current workspace compiler** and verify,
package, install, and use it offline with kernel-enforced executable/network restrictions.
Reuse the existing release bootstrap and selfhost verification; do not replace stable
`ultra`, remove Rust/Cargo/tests, or pretend subcommand names establish behavior parity.
Rust-free means no Rust/C toolchain execution, not dependency-free or source bootstrap
from nothing. Python 3, POSIX host utilities, and macOS Seatbelt are explicit dependencies.

## Motivation

`examples/ultrac` already self-hosts. Repeating its historical fixed-point demonstration
does not remove the Rust dependency from everyday development or release packaging.
Current stable releases still build `ultra` using Cargo and bundle both `ultra` and
`ultrac` (`.github/workflows/release.yml`, `scripts/build-release-artifacts.py`). The
standalone `selfhost-only` CI job supports native tests on both macOS and Linux today,
but its optional download checksum and PATH-only isolation are not an executable-access
boundary. The remaining work is trustworthy seed selection, current-source rebuilds,
enforced isolation, actual CLI parity, and usable packages/installations.

The website's `sites/ultra.leostera.dev/build.sh` is **already zero-cc**, including checker
and compiler WASM with `--all`; its actual dependency gap is unpinned compiler discovery
(including `/tmp`) and reuse of existing bundles, not a mandatory Rust WASM build.

## Goals and Non-goals

- Build exactly one current-source bridge S1 using historical pinned **S0**; then
  S1 builds current-source S2 and S2 builds the identical current-source S3.
  Require **S2 == S3** on that first comparison. Never demand S0==S1 or S1==S2;
  compiler backend evolution can change generated code. No retry-until-stable loop.
- Fail closed on absent/mismatched seeds, unsupported proof platforms, isolation failure,
  checker/test failures, determinism failures, or malformed artifacts.
- Package a functional, truthful `ultrac` candidate, including libraries needed outside
  the source checkout, and smoke-test the installed local archive.
- Preserve stable CLI/release/install behavior while an independent native CLI closes
  behavioral gaps (RFD0013). No `ultra = ultrac` alias or silent command removal.
- This slice does not prove Linux/Windows execution or full stable-CLI equivalence,
  publish releases, modify the website, or delete the Rust implementation.

## Guide-level Explanation

Fetch is the only networked operation; build never downloads any compiler:

```sh
python3 scripts/fetch-ultrac-seed.py --dest /tmp/ultra-seed
python3 scripts/bootstrap.py build --seed /tmp/ultra-seed --out /tmp/ultra-candidate
python3 scripts/bootstrap.py install \
  --archive /tmp/ultra-candidate/ultralang-candidate-macos-arm64.tar.gz \
  --sha256 <archive-sha256-from-report.json> --prefix /tmp/ultra-installed
/tmp/ultra-installed/bin/ultrac build --native app.ultra -o /tmp/app \
  --lib-dir /tmp/ultra-installed/lib
```

The output directory and installation prefix must not already exist. Failed runs retain
`report.json` with raw commands, outputs, exit codes, gates, input provenance, and digests;
a failed run is never marked successful. The archive is local and explicitly candidate.
It contains `candidate-manifest.json` (ultrac-only command/flag contract), `bin/ultrac`,
`lib/**/*.ultra`, `share/smoke.ultra`, all ten compiler target
outputs under `targets/`, and available README/license files. There is **no `bin/ultra`**.
Only the macOS ARM64 compiler and its installation are execution-tested in this slice;
foreign outputs receive bounded container/table/section/import-ABI validation, not
instruction/type validation, signature verification, OS-loader validation, or execution parity.

## Reference-level Explanation

### Trust Root and Data Boundaries

`bootstrap/seed.json` pins release version, artifact filename, target, HTTPS release URL,
SHA-256, size, and source revision. Its provenance records the release manifest digest.
The v0.83.0 release manifest reports revision
`53fae9faa2dcff69c7b78df326841ebe537624a0` **and `dirty:true`**. Preserve that fact: the
pin trusts maintainer-published bytes, not an assertion of a clean source build. Tags
and GitHub assets can be administratively changed; the committed digest, not the URL
alone, anchors identity. This is not diverse double compilation or a compiler derived
from nothing. The native executable is an honest binary trust root.

`fetch-ultrac-seed.py` validates the manifest before network effects, bounds the download,
checks size/digest before atomic no-clobber publication, and never replaces a mismatched
cache file. `bootstrap.py build` performs no retrieval, verifies the seed again, and
executes a verified private snapshot. New seeds are outputs for review, not automatic
changes to the committed trust root.

### Reuse and Current-source Rebuild

The driver declares exactly one cold bridge S0→S1 before calling
`bootstrap_and_verify_cross_seeds`, which remains the single implementation of S1→S2→S3 and
cross-seed verification. Its optional runner callable is invoked for **every** existing
stage/cross invocation; the original default and callers remain unchanged. Inputs are
the supplied current source tree's `examples/ultrac` and `lib`, not the seed's capsule.
A historical seed can generate the new compiler using an old backend, while the new
compiler generates itself using its new backend. Therefore bridge S1 and current-generated
S2 need not be byte-identical; this is not permission for nondeterministic S2/S3 output.
Retain and hash every bridge/current artifact, compare source inventories before and after
every compile, and require identical recovered source capsules and compiler check results
across S1/S2/S3. Run compile/run/check/test fixtures against all three. Preserve initial
cross-version drift as raw data, including prior diagnostic stage labels; never silently
reinterpret an earlier failed same-version gate as a pass. Any S2/S3 mismatch fails on the
first attempt. Unit tests explicitly simulate cold codegen transition and corrupt/nonconvergent
current stages; integration tests change real compiler source and compare the new artifact
to a separately rebuilt baseline.

The helper's existing inventory provides bootstrap seed outputs and compiler-library
WASM. The rebuilt compiler's existing `--target all` emits the ten-target inventory;
this driver does not reimplement the backends. Existing reproducible archive helpers
package those outputs. `scripts/bootstrap_targets.py` first parses bounded readers into
precise container, architecture, and declared-import ABI values, then matches each expected
target. WASI identity requires its actual import section and `_start`, including required
function signatures, never a `wasi_snapshot_preview1` substring in embedded source. Every
supported native container's required headers/load commands/tables/file-backed sections
are bounded before indexing/iteration. Unsupported emitted layouts fail closed. Packaging
re-parses and binds exact target digests before writing its manifest/archive. This remains
structural validation, not proof that foreign instructions execute correctly.

`scripts/selfhost-verify.sh --runner <executable>` forwards explicit compiler-path/argv
values unchanged, including execution of its emitted next-stage compiler. The default
without `--runner` stays compatible; it is not strengthened merely by PATH stripping.
The candidate invokes it on the freshly rebuilt S3, so its seed==next gate checks a
current-source fixed point, not equality to the historical trust-root seed.

### Enforced Isolation

Every compiler invocation runs under `/usr/bin/sandbox-exec` with networking denied and
process execution denied except the pinned private seed, private stage/output directories,
`/bin/sh` (and its macOS `/bin/bash` dispatch) needed by `proc_exec`, the non-compiler
`/usr/bin/file` inspector needed by existing inline tests, and the compiler's narrow generated `/tmp/ultrac_test_`
and `/tmp/ultrac_run_` numeric filenames. The policy is inherited by descendants. There
is no unrestricted `/tmp` executable allowance and no Python interpreter allowed inside
the compiler sandbox. Host orchestration/checksum/archive work uses Python outside it.

Before compilation, actual installed compiler/linker/signing executables are attempted
by absolute path from an allowed child shell, and must receive execution denial. A
separate trusted Python probe adds only interpreter execution to the same policy and
requires network permission denial, not DNS failure or an unreachable endpoint. Missing
Seatbelt or failed probes stop the build; there is no PATH-only fallback. This is a
dependency/execution proof, not a hostile-program filesystem sandbox: general file reads
and writes are not restricted, and the seed and generated compiler outputs remain trusted.

The mandatory profile consistently models unavailable Apple developer capabilities:
`lipo`, `xcrun`, `codesign`, and `arch` have both metadata and execution inaccessible.
Probe that absence explicitly and report the **unexecuted** optional fat-Mach-O external
oracle and Rosetta/codesign oracle branches in raw JSON. This does not change test source,
ignore a failing assertion, or imply that a conditional test returning success executed
its optional oracle. In-process structural/native library checks still run. A separate
optional interoperability profile may permit the exact lipo shim and selected real lipo
inspector, never a developer-tool directory, and record actual invocations/general exec
permission; it is not a dependency of the mandatory source-build proof. The candidate
workflow currently exercises only the mandatory profile.

### Portable Enforcement Boundary

A typed `NativeHost` selects one backend and derives registered host artifacts/native
flags for the bridge, shared release helper, selfhost runner, installation, and installed
regeneration. Backends are cohesive objects with exactly `write_policy`, `execute`, and
`probe` methods, plus name/target metadata. `execute` returns actual byte-buffered process
results and elapsed time even for nonzero exits; only the shared runner logs results,
raises `CommandFailure`, and transparently forwards streams/status. Enforcement/setup
errors are distinct from child exit failures. Adapters do not import the core exception
class or duplicate orchestration, avoiding cyclic imports and exception-identity traps.

The macOS backend retains the same minimal Seatbelt policy. The Linux adapter is assigned
to `6bac4ef4` and must provide actual Landlock/seccomp execution/network restrictions and
installed-only `unreadable_roots` enforcement; normal compiler execution must not allow
Python merely because a trusted Python launcher exists outside confinement. Recognizing
Linux ARM64/x86-64 as native target values is not a claim of exercised kernel/platform
support: adapter availability/ABI/architecture checks fail closed, and Linux installation
or default workflow support is not accepted until its real proof passes. Fake-backend
contract tests establish only orchestration/API behavior, never Linux enforcement.

The three-value candidate host enum does not interpose on stable legacy release-helper
callers. Without an explicit host descriptor, the helper retains its existing platform
detection and native flag sets; explicit non-bootstrap Windows ZIP and macOS x86-64 TAR
packaging remains supported as before. Those reference-packaging behaviors do not imply
candidate isolation support on Windows or macOS x86-64, which remains explicitly unsupported.

### Scoped Linux ARM64 Candidate Boundary

The selected Linux candidate design is a thin `LinuxBackend` using inherited Landlock
EXEC/read restrictions plus architecture-checked seccomp network/io_uring denial. It
reuses the shared driver for every producer stage, selfhost gate, archive and installed
regeneration; it does not own a second `Sandbox`, exception type or bootstrap pipeline.
The Linux leaf lives in `scripts/bootstrap_linux.py` and `scripts/test_bootstrap_linux.py`;
its independent scoped review is not permission to change stable workflows or a claim
that an arbitrary combined source/controller checkpoint has been validated.

The initial platform contract is **native Linux ARM64 inside the pinned Python-only
container**, not generic bare Linux or x86-64. The proposed image is
`python@sha256:5b5fe805d367f8f5a359ded6ab2652b7f9a206453ee6ee789c0045ba6ec15016`.
Require nonroot execution, zero effective capabilities, no-new-privileges, default outer
seccomp, networking disabled, read-only root/source/seed/controller mounts, and private
writable output/stage/tmp locations. Availability, architecture, policy and kernel-ABI
checks must fail closed without privilege or PATH-only fallbacks. Actual image/kernel/
mount/capability/controller/source identities and probes belong in raw JSON.

EXEC grants are exact seed, generated private roots, resolved shell and its exact pinned
ELF interpreter. **EXEC denial alone is insufficient:** an allowed dynamic loader can
interpret a forbidden executable using READ permissions. Read grants therefore name
only trusted source, exact seed, private generated locations and necessary pinned OS
library/data roots. Never grant a broad ancestor such as `/`, `/work`, `/usr` or
`/usr/local`. Installed-phase grants exclude the old checkout, with a real existing
checkout file required to produce read-denial before regeneration.

Mandatory calibration uses present harmless ELF and actual Python images: unrestricted
positive baselines, kernel direct read/exec denials, allowed-loader denials and allowed
shell-to-loader denials, plus generated compiler-child probes. Network tests require
permission-denied errno, not unavailable routing. Physical toolchain absence is a
separate check. A readable ELF deliberately placed in a **trusted source** root may still
be interpreted by the allowed loader; record this as a positive trust-boundary control,
never as forbidden-image denial. This proves scoped existing-tool/Python-image denial
for trusted repository/compiler inputs, not generic hostile-code isolation. In particular,
it does not prevent a hostile trusted compiler from copying or creating executable code
inside generated-output grants. Setup failures remain distinct from real child statuses;
neither a status number nor setup-looking stderr alone identifies an enforcement error.

Full Linux candidate acceptance still needs a fresh committed combined-core/leaf proof,
including first-comparison fixedpoint, source-change sensitivity and checkout-denied
exact installed regeneration. Controller provenance must bind the actual executed blobs;
Git unavailable inside the minimal image remains honestly `unknown`, with any external
immutable input envelope separate—not a fabricated clean-revision readiness result.
Foreign target structure remains distinct from execution and native CLI parity.

### Candidate Archive Contract and Installation

The candidate is `ultrac`-only. `build`, `run`, and `test` require `--native` to avoid the
existing C99/cc defaults. No facade supplies missing Rust behavior. Installation verifies
the exact local archive digest before writing, rejects traversal, links, special files,
and duplicate members, refuses existing prefixes, and preserves full library sources.
The gate compiles/runs/tests/checks an import-using fixture from the installed prefix,
outside the checkout, with explicit installed library resolution.

A second installed-only phase installs the same verified local archive into a temporary
prefix outside the checkout (even when build output was inside it). Its inherited policy
**denies all checkout reads**, and an actual installed-compiler check of the existing
checkout must fail before regeneration begins. The installed compiler pulls its own source
capsule, requires byte-identical capsule digest to the source-built compiler's capsule,
rebuilds an identical executable and runs it, then emits all ten targets using only the
installed toolchain/libraries and recovered source. Every target's exact filename/digest
must match the original same-source/options output; no stripping, normalization, copied
prebuilt replacement, or convergence retry is allowed. Raw JSON distinguishes this policy
phase, retains commands/outputs and regenerated files, and does not label foreign targets
executed merely because structure/digest checks passed.

### Explicit Stable CLI Parity Matrix

The implemented Rust behavior below is read from `crates/ultra-cli/src/main.rs`
at `2fa7e4c` (unchanged from `fc5917a`), not inferred from the agent manual.

| Stable Rust command/behavior | Current selfhost equivalent or gap | Cutover gate |
| --- | --- | --- |
| `spec` | Implemented, different spec text | Audit grammar/builtin coverage, not just nonempty text |
| `check <path>` typecheck + COI + JIT verification | Native frontend + COI; no Cranelift/JIT verification | Equivalent rejection/soundness corpus and honest bounded results |
| `check --against <pid\|sock>` | No live-process equivalent | Implement live patch compatibility behavior |
| `test <paths...> --filter --aot` | One path, `--native`, additional `--dst`; filter/multipath absent | Preserve discovery/filter/error semantics; native replaces JIT only after equivalence |
| `run` main/entry, pure-fn JSON arguments | Native main + program argv; other entry/function forms absent | Equivalent entry selection/results/errors |
| `run --repl`, `--bench`; ordinary `run` watches its source path and uses a live socket (including `ULTRA_LIVE_SOCK`) | Missing state-machine REPL/bench/live socket behavior | Implement required command contracts |
| Rust embedded-runtime executable `--watch <path>` / `--live <sock>` flags and environment settings | No equivalent embedded live-control path | Preserve this runtime contract separately; these are not flags parsed by `cmd_run` |
| `build` native AOT or embedded-JIT fallback, live `--from`; current `cmd_build` has no target dispatch | Explicit `--native` supports ten targets; default uses cc; live snapshot absent | Native default + AOT/fallback behavior + live snapshot parity |
| `inspect`, `swap`, `rollback` PID/socket, patch/replace | Implemented for persisted ULIV checkpoints, not running processes | Real live process state/swap/rollback parity |
| `pull` live process and artifact | Artifact extraction exists; live socket form missing | Source recovery across actual stable inputs |
| Stable installers and archives | Candidate prefix includes `ultrac` + libraries, no `ultra` | Genuine native `ultra` and stable archive/install contract tests |
| Cargo-hosted regression/torture suites | Inline library suite exists but is not all Rust integration coverage | Migrate executable coverage without deleting meanings |

The manual advertises Rust `ultra build --target wasm/js`, but this revision's
`cmd_build` does not implement that dispatch. Preserve the discrepancy as an open
advertised-contract decision/test requirement, not a claim of verified existing Rust
CLI behavior. The selfhost ten-target API is implemented separately; that does not
resolve the advertised JS contract.

### Rollout and Validation

The candidate workflow is independent of stable release publishing and uploads only
candidate archives/raw JSON. It exercises Python contract tests, separate pinned seed
retrieval, offline bootstrap, reused eight-gate selfhost verification, ten-target emission,
and archive installation. It also requires a known counterexample and deliberately failing
inline test to be rejected with meaningful diagnostics/status. Tests cover runner forwarding (including spaces and emitted
next stages), runner failure propagation, changed-source acceptance with a different seed,
manifest integrity, unsupported isolation, and unsafe archives. Facts live in executable
tests and raw JSON, never an evidence Markdown document.

Stable defaults can change only after the genuine native CLI passes its parity gates,
required target executions and installer contracts pass, and the coordinator approves the
cutover. The eventual action is a clean replacement and removal, not a perpetual facade
around Rust. This candidate is a first vertical slice, not completion of RFD0005.

## Ready-only Native Ultra Cutover

The user's standing decision is to integrate the fully bootstrapped system and switch
normal development to the **native `ultra`-only toolchain as soon as it is ready**.
This authorizes a tested, reviewed cutover, not a premature rename, copied final binary,
feature deletion, or default switch on the strength of this `ultrac` candidate. Candidate
PASS and full-cutover READY are distinct results. The final source-built `ultra` must
pass every required contract, or an explicit reviewed retirement decision must replace
that contract before the acceptance suite changes. There is no manual "green" override.

Readiness proofs must identify the exact combined source revision, source inventory,
producer/native-entry revision, artifact bytes, and generation tested. Security/command
proofs must run against the current-generated final S2/S3 artifact, **not only the S1
old-generator bridge**. A passing suite from another revision/generation is not evidence
for the candidate being switched. In particular, native loader source-identity/dedup
coverage and genuine checker exploration must be exercised with distinct local/external
library paths; metadata or an aggregate all-tests boolean is insufficient.

| Blocking acceptance area | Current owner | Required executable acceptance |
| --- | --- | --- |
| Bootstrap candidate review findings | Bootstrap lead; independent reviewer `703566f8` | Byte-faithful failing runner; bounded ten-target parser; actual WASI imports; current source/stage provenance; installed-only compiler/seed regeneration |
| Native CLI review fixes and actual command coverage | Native CLI owner `3c0d8ae4` | Final-generation tests for source/output aliasing, resolved source identity/conflicts, imported-state checker coverage, argv/exit behavior, and all required command contracts in the matrix above |
| Exclusive native runtime writer / exec result primitive | Runtime owner `b5b16442` | Source-built producer bridge followed by final native consumer proofs; no-clobber semantics, failure-vs-program-127 distinction, no old-seed consumer fallback |
| Linux isolation and local installation | Linux owner `6bac4ef4`; shared hooks owned by bootstrap lead | Actual inherited kernel execution/network/read-denial policy, absolute tool calibration, source/stage/installed regeneration using shared orchestration; fake-backend tests are not Linux proof |
| Other supported release/install environments | Unassigned; coordinator must reserve ownership | Source-built native CLI execution and installer contracts on required non-macOS platforms; emitting headers is not running foreign binaries |
| Rust-hosted integration/torture test migration | Unassigned; coordinator must reserve ownership | Enumerated existing coverage mapped to native executable replacements, preserving soundness/live behavior and negative cases; no silent deletion or Cargo fallback in normal CI |
| Final pinned-seed provenance / refresh decision | Unassigned; maintainer/coordinator decision required | Reviewed immutable trust-root/source provenance, explicit treatment of historical dirty-release pin, verified separate retrieval and offline rebuild/upgrade path |
| Website compiler seed pin and fresh WASM gate | Unassigned; coordinator must reserve website ownership | Pinned source-built compiler selection, forced current-source app/checker/compiler bundles, mismatch/absence rejection; website build is already zero-cc |
| Atomic normal-workflow switch | Coordinator; default-file ownership not yet reserved | Proposed combined branch tests actual source-built `ultra` across developer instructions, primary CI, release archives and local installers before integration; no default Rust/Cargo fallback or misleading alias |

The coherent cutover sequence is deliberately small: first land focused reviewed
bootstrap/runtime/CLI primitives without changing stable defaults; then combine reviewed
**source commits**, rebuild the native CLI and run the revision-matched acceptance suite;
then reserve and prepare one consistent default-workflow change in which contributors
see only native `ultra` commands, primary CI/release/installers consume the same verified
source-built artifact, and replaced Rust implementation/default hooks are retired cleanly.
Validate that complete proposed tree before integrating it. No production/default docs,
CI, release, installer, or website edits are authorized merely by this candidate RFD.
The coordinator retains integration sequencing; no push/tag/deploy occurs from this
concurrency worktree without authorization.

## Executable Cutover Acceptance Protocol

`scripts/test_bootstrap.py --cutover-matrix SEED --out NEW_DIRECTORY` is an acceptance
**tool**, not cutover authorization. It runs the contract tests and a fresh isolated
producer build before replaying any consumer proof. The output must be outside the
checkout and must not exist. It never stages, resets, pushes, edits defaults or changes
source files; Git metadata queries disable optional index refresh locks. The result is:

- `candidate_pipeline: PASS` only for the freshly executed producer candidate gates;
- `full_cutover: READY` / exit 0 only when every required case is satisfied;
- `BLOCKED` / exit 2 for missing, unapproved, unknown or unsupported mandatory contracts;
- `FAIL` / exit 1 for malformed, stale, mismatched or failed executable evidence.

An unclean/unknown source revision blocks before producer execution (`NOT_RUN`). A
producer failure cannot become candidate PASS. `readiness.json` retains the gate owners,
missing case IDs, failures, blockers, exact source revision/inventory and replay records.
The optional `--json-output` must also be new and outside both the source checkout and
reserved proof output tree in matrix mode. No force/skip-to-green
flag exists. A native entry absent from this source tree necessarily blocks full cutover.

### Registry and Trust Boundary

Production accepts only canonical paths in `CUTOVER_HARNESSES`: a reviewed Python
harness **and** its separate reviewed expected-observation JSON, both tracked at the exact
clean combined source. Each requires a registry-pinned SHA-256 matching its source blob;
being tracked, having a recognizable filename, or self-reporting approval is insufficient.
The current entries are **pending slots, not approvals**: their fingerprints are unset.
The proposed paths and scopes must be confirmed by their owners and independently
reviewed before registering actual native-cutover proofs. `--proof-harness` only selects
among those slots; it cannot introduce a script, registry, expected values or fixture.

The trust basis is reviewed controller/harness code plus approved concrete expectations,
not adversarial attestation of that code. A dishonest approved controller could fabricate
process records; this protocol does not claim otherwise. Registry approval must examine
fixture contents, actual execution/environment selection, isolation and coverage, not
only the JSON reader. Positive protocol fixtures are synthetic **unit/internal data**,
explicitly rejected by production evaluation, and cannot be selected through CLI flags.
They demonstrate that the evaluator can derive READY from a complete valid protocol,
not that any native CLI currently satisfies it.

### Fresh Harness Interface and Source-Built Consumer Lineage

The driver invokes the registered harness as:

```sh
python3 -B REGISTERED_HARNESS --cutover-context CONTEXT.json --cutover-result RESULT.json
```

`CONTEXT.json` contains a fresh nonce, exact revision, full compiler/library/native-entry
inventory and its digest, byte-exact committed Python-controller fingerprints, canonical
`examples/ultra` native entry, producer S3 path/hash,
reviewed harness/observation fingerprints, and an exclusive harness output directory.
`RESULT.json` uses schema version 1 and echoes the nonce/revision/tree/harness/observation
bindings. It contains individual `artifacts`, `cases`, and optional `unsupported_cases`;
aggregate booleans, assertion strings and inherited test totals do not qualify a case.

Each native CLI artifact records **exactly S1, S2 and S3** with distinct fresh regular-file
paths, actual file hashes, current source bindings and `produced_by` process records.
The fresh producer S3 builds the actual current native entry into consumer S1; consumer
S1 builds that same entry into S2; consumer S2 builds it into S3. Initial S1 compilation
uses canonical `ultrac SOURCE --native ...` argv; subsequent consumer stages use
`ultra build SOURCE ...`. The producer also supports the `build` verb (used by the
existing selfhost/release helpers); this consumer-proof protocol selects its valid
direct-source form. The entry may be its canonical directory or `main.ultra` file.
Current S2/S3 use the same source/options and must be byte-identical on the first
comparison. The fresh producer report's S3 hash is immutable: check its on-disk bytes
before bundle validation and final readiness, and bind consumer S1's executable hash
to that pin, never to a newly accepted live-file hash. Consumer stage paths/inodes
cannot alias the producer, and final consumer bytes cannot be a producer alias.
This requirement is the developer CLI's own source-build contract: ordinary fixture programs and website
bundles are **not** required to self-build, and repeatedly compiling a generic fixture
cannot stand in for consumer lineage. Canonical source-build argv has one actual native
entry input, explicit `--lib-dir` for current source libraries and explicit `-o`; source
build environment is exactly `PATH=""` plus `_` naming that actual previous compiler.
Rust/reference/oracle processes cannot occupy a native-build stage. The final consumer
must not be a renamed producer, and its registered container/architecture is revalidated.

Native execution records include role, explicit argv array, absolute cwd, actual minimal
environment, executable digest at invocation, actual isolation-profile digest, integer
exit status and byte-faithful
base64 stdout/stderr. Each case names its actual final consumer S3 artifact/hash and
runs that registered S3 path, not an earlier generation with a new label. Installed
proofs must retain this final-generation identity through the actual installation.
The old-stage security-regression test remains mandatory even if stage bytes converge.
Fixture/installer/oracle orchestration is separate from native producer lineage; trusted
host environment secrets are not serialized as if they were compiler environments.

### Concrete Expected Observations and Coverage

The registry-owned JSON has `schema_version: 1` and a `cases` map. Each case specifies
ordered `commands` with concrete `argv_tail`, expected integer `returncode`, and expected
`stdout`/`stderr` observations (`exact`/`contains` base64 bytes, or a reviewed full-match
byte regex). Literal arguments remain literals; approved `work_path`/`source_path`
descriptors bind dynamic paths without shell interpolation. Optional `files` require
actual approved bytes or a SHA-256; `absent_paths` observes cleanup. Paths cannot escape
the exclusive proof directory or read-only current source root. Expected outcomes come
from the reviewed registry file, never from the harness's own claimed expected status.
The evaluator checks actual command modes, scenario minima, safe-and-negative outcomes,
source-preservation bytes, cleanup and migration/install file observations. A nonempty
`assertions` list or a wrong program that merely exits successfully cannot satisfy these.

The mandatory inventory retains final-generation alias/namespace/imported-checker/exec/
temporary-lifecycle regressions and every public CLI/live contract listed above. It also
requires both glibc and musl installer environments for each supported Linux architecture,
macOS ARM64 and Windows x86-64 native installation, Rust-regression migration, explicit
seed provenance, fresh pinned website WASM, source-matched default dev/CI/release/install
contracts and independent review. Ten emitted compiler targets still receive structural
checks; that is not ten foreign full-CLI execution claims. Adding/retiring a public
platform or feature requires an explicit reviewed contract/registry change, not a skip.
Current checker/runtime/live or lifecycle limitations must be reported as unsupported
and keep the gate BLOCKED. No manual status can retire these promises.

READY proves the registered executable acceptance for the proposed combined source.
It neither grants review clearance nor automatically changes main, release or defaults.

## Drawbacks and Alternatives

- Python and POSIX orchestration remain dependencies; porting the driver to UltraLang is
  possible later but does not justify weakening the initial correctness boundary.
- Seatbelt is macOS-specific and deprecated as a general application API. Linux needs a
  separately exercised enforced boundary before claiming the same proof there.
- A trusted compiler could write an executable into an allowed generated-output path;
  isolation proves absence of existing toolchain execution, not seed non-maliciousness.
- **PATH-only testing:** simpler but cannot prevent absolute tool paths or inherited
  subprocess escapes; rejected as proof.
- **Delete Rust now:** removes required live CLI/checker/test behavior; rejected.
  The separately advertised JS contract also needs an explicit resolution.
- **Download the final compiler:** avoids rebuilding current changes and is not bootstrap;
  rejected. Only the explicitly pinned S1 is retrieved.
- **Reimplement bootstrap/packaging:** duplicates already-correct mechanisms; instead
  inject the execution boundary and reuse the existing helpers.
- **Do nothing:** leaves reproducible selfhosting disconnected from contributor/release
  workflows, and provides no safe path to the requested eventual Rust removal.

## Unresolved Questions

- Which additional Linux architectures/host contracts can satisfy the scoped boundary before expanding beyond the ARM64 container candidate?
- When can a successor seed with clean-source provenance replace the historical dirty-release pin?
- RFD0013 owns the native CLI behavior replacement; this RFD cannot waive its gates.
