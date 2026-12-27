# RFD0013 - Native User CLI Contract and Cutover Gates

- Feature Name: `native-cli-contract`
- Status: Proposed (macOS ARM64 native routes and shared Linux ABI dispatch authorized; complete portable runtime/production cutover not authorized)
- Author: `native-cli`
- Start Date: `2026-12-20`
- Updated: `2026-12-21`
- Extends: `RFD0004` (`std-self-hosting-compiler`), `RFD0005` (`zero-toolchain-bootstrap-cutover`)

## Summary

Build a genuine native UltraLang user CLI as a thin entrypoint over shared compiler,
loader, and checker libraries. Initially expose an explicitly experimental
`ultra-native-experimental` artifact for macOS ARM64 with native-default `build`,
`run`, and a precisely described `check`/`spec` subset. Do not rename `ultrac` to
`ultra`, silently replace live process commands with checkpoint commands, route to
Rust, or change the production CLI/release defaults. A machine-readable public
command matrix and executable command contracts gate any later cutover.

## Motivation

A Rust-free contributor path requires an actual user CLI, not just a self-hosted
compiler. Matching nine command names does not preserve their behavior.

The source at this proposal's starting revision (`fc5917a`) exposes different
contracts:

- `crates/ultra-cli/src/main.rs` implements `check --against` live patch checking,
  `check_module`, model checking, and Cranelift compilation. Its `run` includes
  watched IO with socket control, alternate entries, pure-function JSON arguments,
  a transaction REPL, and benchmarking. Its `build` selects AOT when eligible and
  otherwise embeds the Rust JIT runtime, including `--from` a live process.
- `crates/ultra-cli/src/test_cmd.rs` accepts multiple targets, recursive discovery,
  substring filters, JIT tests by default, and an AOT mode.
- `examples/ultrac/main.ultra` uses the shared self-hosted compiler/checker, but
  defaults to C99 compilation unless native mode is selected. Its `inspect`,
  `swap`, and `rollback` operate on on-disk ULIV checkpoints, not the Rust CLI's
  live PID/socket protocol. Its source-capsule recovery is not the complete live
  `pull` contract. Its compact specification differs from the Rust specification.

These are semantic differences, not packaging details. RFD0005's historical
command-count parity claim is insufficient as a cutover criterion; this proposal
adds behavior-level gates without rewriting that historical document.

## Goals

- Deliver a small real native CLI artifact built by a pinned native seed.
- Share module loading and compiler/checker mechanisms with `ultrac`.
- Make native emission the only build/run backend, with no toolchain fallback.
- Specify exact argument, output, and exit-status contracts for the experimental scope.
- Preserve outstanding public behavior as concrete decisions, not deleted features.

## Non-goals

- Production CLI replacement, Rust retirement, release-default changes, or deployment.
- Portability beyond macOS ARM64 for the initial executable contract.
- A second language parser, a forwarding shell alias, or a duplicated `ultrac` main.
- Claiming compiler acceptance is Rust typechecker/JIT-verifier equivalence.
- Claiming bounded model checking proves an invariant when `exhaustive:false`.
- Comparative performance claims or changes to native backends/`STATIC_RT_C`.

## Guide-level explanation

The experimental artifact is separate from the stable `ultra` and existing `ultrac`:

```sh
# S0 sees only the producer graph; builtin112 consumer is a separate stratum.
/usr/bin/env -i PATH='' "$SEED" build --native --target macos-arm64 \
  examples/ultrac --lib-dir lib -o /absolute/current-producer-S1
/usr/bin/env -i PATH='' /absolute/current-producer-S1 build --native --target macos-arm64 \
  examples/ultra --lib-dir lib -o /absolute/ultra-native-experimental

/absolute/ultra-native-experimental build 'project with spaces' -o 'out/my tool'
/absolute/ultra-native-experimental run 'project with spaces' -- 'literal $HOME' ''
/absolute/ultra-native-experimental check 'project with spaces'
```

`build` emits a standalone Mach-O directly; there is no C compiler or embedded
Rust fallback. Without `-o`, a file's `.ultra` suffix is removed from its basename;
for a directory, its basename is used. Empty/root/dot basenames use `main`.
Parent output directories are created when missing. Existing destinations of any
kind are rejected with status 1, including old executables. This is an explicit
experimental no-clobber restriction: use a fresh output path, not an overwrite
option. Production `ultra build` compatibility is not claimed.

`run` compiles a zero-argument `main` and passes the arguments after `--` literally.
The shared IR does not retain the `fn`/`io` distinction: both zero-argument forms
are native entries, and their return/exit value becomes the process exit status,
not JSON. This differs from the Rust IO runtime, which does not expose a normal
IO return as the host process status. Alternate entries and pure-function JSON
calls are not accepted in this experimental interface.

`check` prints a deliberately distinct result, for example:

```text
EXPERIMENTAL compiler:accepted jit:not-run states:0 exhaustive:true
```

It runs the shared native compiler and bounded checker. The result is not a claim
of equivalent Rust interval typing, JIT verification, or native instruction
verification. `exhaustive:false` remains false even if no violation is found.

Ordinary verification and live admission share the same rule for
`step_inv`. Every successful transaction must satisfy it, including a
self-loop or a write to another register. A rejected guard creates no
edge. This tightens the former behavior in [#193](https://github.com/leostera/ultralang/issues/193).
A rule like `score != old(score)` now rejects a committed no-op. To allow
it while forbidding decreases, write `score >= old(score)`.

A model with a step invariant uses one search over the complete state and
all transaction arguments. This can expose a state or parameter limit
that independent property slices avoided. A truncated search cannot
establish a proof. State-only models still use dependency slices.

Genuine imported models and helpers are checked on the same full merged graph,
with bidirectional original-line/parser declaration coverage. Rust's local-state
override semantics and full parser/type/JIT equivalence remain separate gaps.
`help` (including `--help`/`-h`) and `spec` now print the complete public Rust help
and authoritative language specification verbatim, ignoring trailing arguments.
These are contract documents, not claims every advertised feature is implemented.
`lib/cli/manual.ultra` owns the native bytes; executable source checks detect drift
against `print_help`/`AGENT_SPEC`, and final S2/S3 raw-stream differentials gate parity.

`check` now follows the Rust last-path-wins argument contract. Unknown option-looking
arguments, including `--json`, are paths, not invented options. A dangling `--against`
is also a path; real `--against <target>` remains explicitly unsupported. `--lib-dir`
is a documented native-only extension. The other commands still reject unsupported
commands/options with status 2 before loading or creating output. For example, `inspect 1234` does not interpret `1234` as a checkpoint file.

## Reference-level explanation

### Architecture and boundaries

- `examples/ultra/main.ultra`: thin entrypoint importing `cli/native`.
- `lib/cli/native.ultra`: command parsing, explicit command configuration,
  orchestration and user diagnostics.
- `lib/cli/manual.ultra`: exact public help/spec data, separate from implementation
  capability/cutover status in `tests/native_cli/parity_gaps.json`.
- `lib/compiler/loader.ultra`: shared loader extracted mechanically from
  `examples/ultrac/main.ultra` (`uc_set_err` through `uc_contains_sub`) plus the
  `UltracLoader` layout formerly in `examples/ultrac/schema.ultra`.
- `lib/cli/argv.ultra`: `NativeArgv`/`NativeByteSpan` ownership boundary retaining
  backing byte buffers and one flat pointer/length vector through `proc_execv`.
  No shell/token encoding or compiler-producer import.
- `lib/compiler/artifact.ultra`: standalone consumer of `file_write_new` (RFD0014),
  with explicit mode 493 (`0755`) for executable output. It is **not** imported
  by `compiler/lib` or the `ultrac` producer graph; S0 cannot parse builtin112.
- `compiler/ir`, `compiler/arm64`, and `std/checker`: the existing compiler and
  model-checker implementations. There is no second language parser or checker.
- `tests/native_cli/contract.json`: command expectations and the Rust/native
  behavior/decision matrix; all nine production command rows remain non-parity.
- `tests/native_cli/test_contract.py` and `fixtures/test_loader.py`: executable
  command and shared-loader/bootstrap contracts.

The mechanical extraction at `42642e0` retains helper names, bodies, field layout,
resolution order, module discovery, and diagnostic prefixes. Its immutable
assertions/proofs are not assertions that later semantic changes retain identical
bodies. A separately authorized ambiguity fix now rejects conflicting inferred
candidates within one search root. Later concurrent compiler CLI changes must
import this shared loader rather than restoring copied helpers.

### Checking coverage and library origin

The loader's historical `is_std` flag means a module was resolved through a
library root (and descendants inherit it). It is **not** proof that the source is
trusted built-in core. The original checker projection omits those modules; a
violating user schema loaded through `use sample` could therefore produce
`states:0 exhaustive:true`, while direct/relative loading found a counterexample.
The reviewed checkpoint reproduction is retained by
`fixtures/test_imported_models.py`, pinned to that immutable artifact.

The immutable8bb/41572/c072 checkpoints progressively contained that omission:
blanket modeled-library rejection, exact raw read retention, conservative lexical
guards and the first real TempArtifact test/run consumers. Their commits and raw
proofs remain unchanged. The current cutover replaces the model-free restriction
with **per-original-line actual-parser declaration coverage**, with no trusted
library exception.

`std/checker` records successful model declarations by one-based input line:
state1, register2, table3, relation4, queue5, transaction6, invariant7. These records
are written by the existing parser at its actual declaration construction sites,
not guessed from source keywords or counts. `cli/model_coverage` uses the SAME
existing tokenizer/classifiers over every retained `LoaderUnit.raw_source`.
Original line N maps to the unit's recorded `merged_line_start + N - 1`; loader
placeholder newlines preserve this relation across stripped comments/use/export.
Every original model head must match the exact parsed kind on that exact merged
line, and every parsed model line must be matched once. No aggregate counts stand
in for that correspondence. No pathname is reread.

Consequently a private-name rewrite cannot erase a false invariant and replace
it with a different counted declaration elsewhere. Indented/context-skipped
declarations, unaccounted merged declarations and unsupported declaration forms
fail closed before compilation/output/workspace effects, even when the parser
reports zero models. The loader now also preserves declaration KEYWORDS at
syntactic heads rather than remapping them to same-named private IO functions;
body references keep ordinary private/alias rewriting. Original test labels
retain the earlier separate preservation rule.

The lexical audit still inventories every Rust/native model/spec introducer.
The old20-token blanket ban is gone: harmless keyword identifiers, struct fields,
typed IO locals, comments and strings are not models. Attached state:i64,
state.field and state[index] syntax is distinct from whitespace-separated
state .x / state [0] declaration heads. The latter numeric/bracket/member Rust
model-name forms remain unsupported by the current model parser and reject,
never become `states:0 exhaustive:true`. Recognized keyword-free state fields
must have an actual register declaration record on the same line.

Verification uses the SAME covered full merged AST for scalar analysis and
`checker_run(4096)`. Genuine imported state/tx/inv are checked, including rules
in an importer referring to an imported schema. Actual actor/actor, actor/link
and net/server model checks yield118 states/exhaustive:true, matching focused
pinned Rust observations. Safe and violating direct/relative/bare/alias imports
and a user package named std/math are treated by content, not names, roots,
permissions or digests. Violations still reject check/build/run under a calibrated
write barrier; unknown full parses reject even with zero model declarations.

This checks every merged model rather than silently dropping imported state.
It does NOT yet claim every Rust local-state override, identical-state
redeclaration or arbitrary parser construct has equivalent semantics. Those
remain explicit compatibility gates. The source-pinned audit and final tests
retain that limitation instead of promoting a stronger native proof as a complete
drop-in contract.

Captured-read mutation tests now run the actual model checker before/after an
on-disk replacement: each loaded graph keeps its original proof/counterexample
and raw digest, while a fresh invocation sees the replacement. The full host tier
runs the368 library tests plus the58 migrated language/compiler/application test
blocks (426 total), with real per-test processes and normal cooperative disposal.
Its raw host records and focused Rust differentials remain separate from confined
native consumer and producer-bootstrap evidence.

### Logical keys and resolved-source conflicts

A logical `lib:<module>` key does not establish source identity. The historical
loader reused its visited status across distinct local and external files with
that key before reading the second source. A relative-first import could hide a
violating external schema even from the new full-merged coverage guard.
`fixtures/test_distinct_module_paths.py` preserves this reproduction on the
reviewed post-bridge S2 artifact, separately from the earlier seed-built findings.

The shared loader now binds every logical key to its first normalized resolved
path **before** any visited-key shortcut. A different path claiming that key
fails loading with deterministically byte-sorted conflicting paths, in either
import order, before checker success or output creation. Equal content digests
are not permission to omit either source: relative import environments can differ.
Normalized aliases to the same path retain deduplication and cycle detection.
This is conservative path-conflict rejection, not filesystem identity discovery:
hardlink/symlink or absolute/relative aliases not unified by existing lexical
normalization can be rejected or read independently, never silently omitted by
a shared logical key. These compatibility limits remain cutover blockers.

### Loader cache key domains

Binding logical names to paths is not sufficient if another cache mixes those
domains. The previous visited and module-ID maps stored both raw normalized paths
and `lib:<module>` strings. A real relative filename such as `lib:sample.ultra`
could collide with the logical key of `external/lib/sample.ultra.ultra`, omitting
its model before the coverage guard. This is a key-namespace defect, **not** a
physical-filesystem alias limitation. Both pre-fix S2 and S3 reproductions remain
executable in `fixtures/test_key_namespaces.py`.

Cache domains are now separate throughout all insertions and queries:

- `visited_paths`: normalized resolved paths only, with DFS status values.
- Context `module_ids_by_path`: normalized resolved paths only, including alias
  binding lookups; there is no logical-key fallback or logical-key insertion.
- `module_paths_by_logical_key`: logical keys only, binding to one path or error.
- `resolution_roots_by_path` and `resolution_kinds_by_path`: resolved paths only.
- Per-module alias, export, and private-name maps use identifier keys in separate
  maps; they do not share storage with source paths or logical names.

No filename prefix is reserved or filtered to simulate this separation. The
regression spans multiple colliding names (including nested paths), both import
orders, relative/absolute entry paths, selected roots, normal aliases, cycles,
and direct path-to-module-ID introspection. Distinct successfully read sources
must retain distinct IDs even when a path equals another source's logical key.
The full-source coverage guard and all unsupported-model limits remain intact.

### Resolved-unit metadata and omitted-source diagnostics

`UltracLoader.units` records each first successfully read unit after the resolved
path conflict/dedup check and **before** rewriting or checker projection. Records
are in first-read DFS order; existing module IDs, exact loaded bytes, source order,
and projection policy are unchanged. A later failed graph can retain its already
read records, but a failed load is never a successful checking result.

Each `LoaderUnit` contains the existing lexically normalized `resolved_path`,
BLAKE3 hex `raw_digest` of the exact unmodified `file_read` bytes,
`resolution_kind` (0=ProjectRelative, 1=LibraryRoot), the actual successfully probed
normalized `search_root`, and `checker_projection` (0=Included, 1=Excluded).
Direct/enumerated targets and absolute imports without a search root record an
empty root. Relative imports record their importing directory. Library probes
record the actual winning root, not an inferred package name or configured default.
A ProjectRelative child of an excluded library can itself be Excluded: resolution
kind and inherited projection are deliberately independent. Later alias probes
cannot replace first-read provenance of a deduped unit. Conflicting logical-key
paths fail before a second source can disappear or inherit another raw digest.

Unsupported-coverage diagnostics retain their first error line and append each
actually omitted unit's path, raw digest, resolution kind, and selected root.
These are audit data, **not** trusted-core classification, filesystem identity,
or permission to weaken the conservative coverage guard. No metadata value grants
an exhaustive-proof claim. Arbitrary external file reads outside the shared
loader graph are not silently attested by these records.
`fixtures/test_loader_metadata.py` checks diamond and alias dedup, actual selected
roots, inherited projection, conflicting paths in both orders, the standard empty
BLAKE3 vector, and comment-only raw changes that leave merged/projected bytes
identical. Its direct digest check reads the source independently of loader
rewriting, using the established shared BLAKE3 implementation; it is not a diverse
cryptographic implementation claim. The final review gate builds this probe from
source with the proved S3 compiler and records that producer digest explicitly.

### Data model and arguments

`NativeCliCommand` holds a command tag, source/output/library-directory byte
buffers, and the index of the first program argument. Tags are a closed choice
established by dispatch: check, build, or run. Source arguments are nonempty;
`-o` is valid only for build; `--lib-dir` is valid for all three. Options may occur
before or after the source, once each. Option values beginning with `-` must be
written as a path such as `./-directory`. Unknown flags never become source paths.
Only run accepts `--`; all following tokens are program arguments, not CLI flags.
Help is top-level only, and help/spec take no additional arguments.

### Lifecycle and failure semantics

1. Parse the entire command boundary before loading source or writing artifacts.
2. Load through the shared resolver, reject uncertain model coverage, compile
   through `ultra_compile`, then run `checker_run` with a 4096-state budget. Never suppress compiler/checker errors.
3. For check, report exactly the separate compiler/checker outcomes.
4. For build/run, reject missing or nonzero-arity `main` and use only
   `ultra_emit_native_arm64_os` with target OS 0 (macOS), followed by the
   standalone `ultra_write_native_exe_new` consumer.
5. For build/run, reject every destination which `path_stat` reports as existing,
   then use OS-exclusive create-new with FD-bound permissions. This protects
   existing destinations even if they appear after preflight, covering aliases,
   imported sources, symlinks, hardlinks, and existing artifacts without pretending
   lexical normalization establishes filesystem identity. For run, use a temporary
   absolute path, inherit stdio, remove it on normal return, and propagate status.

Status 2 means invalid/unsupported invocation. Status 1 covers loading,
compilation, checking/unsupported coverage, native emission/write, and negative
primitive execution errors. The CLI now uses the separately reviewed
`proc_execv` boundary (RFD0015): nonnegative child status is propagated unchanged,
including genuine exit127; negative launch/wait errors produce a diagnostic and
CLI status1. A negative wait error can follow program effects: never automatically
retry or infer that no program ran. Likewise child status2 need not indicate a
CLI parse error, and encoded signal status can overlap an actual positive exit.
`fixtures/test_launch_status.py` denies generated-program execution at the OS
sandbox boundary and distinguishes that negative-error path from a real exit127,
with an allowed-execution control. Its explicit `--expect-legacy` reproduction
retains the old reviewed artifact's indistinguishable127 behavior, not a new
interpretation of genuine program127.

### Execution boundary and residual risks

`NativeArgv` copies each user argument into an owned `NativeByteSpan` and retains
those buffers alongside flat `(ptr,len)` pairs. Only the builder appends positional
words. The public primitive receives no argv0; it prepends the exact program path.
There is no quote removal, tokenization, PATH search, shell fallback, stream
capture, or environment override. Stdio and the inherited environment pass through.
The CLI no longer calls the old `proc_exec`; other callers retain its unchanged
contract. The new primitive is macOS ARM64 only and requires valid live vectors,
stable readable spans/environment, and exclusive compatible child reaping. It can
wait indefinitely, failed-spawn kernel cleanup can be asynchronous, and negative
wait errors do not imply absent program effects. No timeout/signal/process-group
or arbitrary-pointer safety promise is introduced. Regenerating the canonical
assembly's committed instruction table still requires the Apple reference
assembler; normal native bootstrap/consumer builds invoke none. This is not a
fully Ultra-only core-maintainer workflow or a default-cutover approval.

Executable tests deny shell/compiler/linker execution at the OS sandbox boundary
and check actual literal argv, including spaces, quotes, empty strings,
metacharacters, newlines, and Unicode. This establishes the tested native path,
not a universal guarantee for other backends or arbitrary future runtime changes.
A combined source-built consumer verifies writer112/native95 and launch113/native96
in one process, including EEXIST, ENOENT/EACCES/ENOEXEC with no implicit shell,
retained executable residue, and self-hosted VM unsupported results -4/-95.
Executable registry guards preserve all twelve current Rust entries (or additional
explicit entries), native slot bounds beyond96, unchanged `STATIC_RT_C`, and the
canonical-source/generated-table drift fingerprint without invoking an assembler.
Producer graphs exclude the literal consumers and argv library; no copied bridge
or compatibility fallback substitutes for the recorded source build.

The original reviewed candidate's lexical source-only overwrite check was unsafe:
relative/absolute aliases, imported source destinations, directory-entry children,
and filesystem aliases could overwrite loaded source. The separate mitigation
rejects **all** existing destinations before the writer, not just the entry path.
Its isolated source-byte/alias regression is `fixtures/test_source_preservation.py`;
its old-candidate reproduction mode is pinned to the immutable reviewed artifact.
This conservative policy deliberately rejects overwrite of previous build outputs.

The user CLI now consumes the independently reviewed `file_write_new` producer
boundary, preserving the fresh-only policy: O_CREAT|O_EXCL|O_CLOEXEC, initial
permissions no broader than `0600`, checked writes, FD-bound fchmod to `0755` and checked
close. A successful preflight is not authority to replace anything. Status -2
retains the existing-destination diagnostic, -1 identifies invalid/pre-create
failure, -3 warns that an empty, partial, or complete executable may remain
(including a complete requested-mode artifact on close failure), and -4 is
unsupported before effects. No writer-error path blindly unlinks or retries a destination.
The separate existing `ultrac` writer is not silently redefined by this consumer.

`fixtures/test_artifact_write.py` exercises real byte/mode behavior, six existing
object kinds (including dangling symlink), invalid/pre-create failures, actual
kernel EFBIG post-create failure with retained partial artifacts, and concurrent
build attempts with exactly one successful complete executable. It tests the
actual S2 and S3 CLI artifacts, not a mocked writer result.

Temporary run output still uses an absolute timestamp-derived name. Exclusive
creation prevents clobbering, but does not establish pathname ownership after
close; normal pathname cleanup does not cover forced termination or replacement
by another actor. There is no durability/atomic-replacement guarantee. Production
promotion still requires a runtime-owned private workspace/temporary artifact
lifecycle, collision policy, anchored ownership, and signal cleanup tests.
Do not disguise that missing primitive with an application-specific workaround.

### Staged native test frontend (not a runnable test command)

`lib/cli/test_cmd.ultra` parses test options, expands ordinary source targets and
constructs filtered **metadata catalogs** through the existing compiler parser.
It is deliberately absent from both production CLI dispatch and the compiler
producer import graph. No test execution, checker parity, fresh-state runtime,
TempArtifact lifecycle, or native reporter protocol is implied by a catalog.
The planned default is compiled native, not an alias for the Rust JIT; `--aot`
is recorded as explicit native selection. The production `test` matrix row
remains non-parity until its execution/reporting/checking gates are met.

The boundary preserves inspected Rust behavior: raw path order and duplicates,
last filter wins, empty filter selects all, literal substring (not glob/regex),
`-f`/`--filter`/`--filter=`, help short-circuit, and usage status2. Repeated
`--filter=` prefixes retain Rust's inspected `trim_start_matches` behavior.
A directory without `main.ultra` recursively expands in per-directory byte order
while skipping hidden entries; a directory with `main.ultra` is one module of
immediate `.ultra` files, including hidden files. Directory-module loading is
byte ordered, not the existing compiler loader's schema-first convenience order;
that producer/build behavior is unchanged.

Every explicit expanded target gets a **fresh loader/compiler state**. Within a
directory module, files share its graph as Rust does. Thus if A imports explicit
B, A excludes B's tests but B's separate invocation still includes its own tests;
inside one directory module a sibling first loaded as a dependency remains one.
No global input-path deduplication or cross-target test-state reuse is introduced.

`LoaderUnit` retains first-read `load_role` (`0=Target`, `1=Dependency`), independent
of resolution kind and checker projection. Actual merged append boundaries are
one-based **half-open** line intervals `[merged_line_start, merged_line_end)`.
Both fields are -1 until emission starts; the start is filled immediately before
this unit's post-dependency append and the end after it completes. A failed
in-progress append can have a valid start but end -1. Empty emission can have
`start == end`. Bounds count actual emitted LF bytes, including blank/directive
and rewritten lines, not raw source or projected text. The first-read unit list
remains preorder while completed spans describe postorder emission. Alias/dedup
revisits never change role or spans.

The existing `__u_compile_raw` returns `__UComp.fn_hdr_line` (not exposed by public
`UltraEnv`), so catalogs retain that existing compiler state and loader, without
an IR/backend change or second language parser. Every test header, including a
dependency test, must map to exactly one actual unit; gaps/overlaps fail closed
and clear partial selections. Only Target-role tests enter the catalog. Duplicate
target test names fail before filtering; dependency test names do not shadow root
names. Test declaration labels are a separate namespace from private `io`/`fn`
references: the loader preserves test headers verbatim, while still rewriting
private calls in their bodies. A test named `_helper` is not renamed merely
because a private function has the same spelling. Duplicate detection, literal
filters and labels use those original names; no guessed `__mN_` prefix removal
is used (a user may legitimately choose a mangle-looking test name).

The compiler's existing fiber source replacement removes lines before
capturing these headers: unique interval membership alone can therefore map a
root test to a dependency and silently omit it. Catalogs preflight the existing
fiber lowering pass and reject actual source replacement until an original-source
map exists. Identifier-only `fiber` uses remain supported. Append-only regex and
compression runtime augmentation does not shift original headers; newly appended
test declarations would fail the unit-binding check. This containment is not full
fiber-test parity. **Role permits excluding test declarations only: it is never authority to
omit model checking, classify trusted core, or execute unchecked code.**

The shared recursive collector now fails at depth >32 and propagates nested
read/stat failures; callers must discard partial discovery on failure. This
explicit bound (root depth0, descendant depth <=32) is not Rust's unlimited traversal behavior. The weak
`path_stat` and line-delimited `dir_list` interfaces cannot prove full file-kind,
symlink/FIFO, arbitrary-byte/newline-name or race parity; richer checked discovery
remains a cutover gate. Catalog compilation likewise does not replace missing
full parser/checker diagnostics or validate all unsupported language forms.

`fixtures/test_test_frontend.py` tests these metadata/selection boundaries on
source-built final compiler S2 and S3 with a separately pinned Rust observation
oracle. Rust's human PASS text is observed only in that validation harness for
quiet fixtures, **never parsed by native code as a reporter protocol**. Native
selection metadata is not relabeled as native test execution evidence. Separate
`private_test_body_probe.ultra` controls compile fixtures with exactly one test
through the existing native test emitter, exclusively create their executables,
and execute them in fresh processes. Actual exit status and helper-specific
markers verify private IO/pure-function binding; a deliberately failing assertion
calibrates native failure status1. These are narrowly named native body-call
regressions, not a NativeCLI test command. Per-build unit inventories
and generated artifact hashes are retained. Existing native test emitters that
print PASS/summary are not reused as structured IPC.

### Source-pinned Phase 1 parity audit

`tests/native_cli/parity_gaps.json` inventories every actual Rust CLI dispatch,
flag/context, exit domain, REPL request and checking route against native support.
Its executable validator pins the inspected source and fails on unclassified
commands, flags or model/spec keywords. It distinguishes embedded-only
`--watch`/`--live`, native-only `--lib-dir`, and `ultrac` advertisements from actual
Rust `ultra` behavior. Observational differential cases retain raw oracle streams;
live success and embedded runtime protocols are not falsely labeled exercised.

The audit deliberately records remaining mismatches, not only matching controls.
The initial audit demonstrated a possibly-zero divisor accepted natively and
a pure `call` in a transaction rejected by the native compiler. The next slice
closes those specific cases: imported upstream pure-call fixes retain argument
slots through nesting and scoped inline boundaries; `std/scalar_check` rejects
covered scalar division/remainder/modulo/shift totality errors before effects. Rust's return compatibility compares shapes,
not interval containment, so rejecting `fn bad () -> 0..1` returning 2 must not be
invented as existing Rust behavior. Native still has no complete interval/handle/
array/JIT verifier, canonical ULTR recovery or live protocol parity. Existing
check output remains explicitly `jit:not-run`; a successful coverage fixture does
not close those gates. Public native test execution and TempArtifact consumers are a separate
milestone described below; no new builtin is introduced by the audit/slice.

### Scalar pure-function totality slice

*(Removed by [RFD 0064](RFD0064-ranges-belong-to-the-model.md).)*

`std/interval` implements closed i64 intervals with saturating add/sub/multiply,
negation/absolute value and MIN/-1 division, matching inspected Rust interval
arithmetic without relying on overflowing native operations. It is a library,
not a new builtin or compiler primitive. `std/scalar_check` consumes the EXISTING
checker SSA and tokenizer/range parser; it does not fork the language parser.
A sidecar maps scalar parameter and declared return ranges to existing function
IDs. Each supported body is checked, including unused functions and eagerly
checked selection arms. Call sites use declared return intervals, as Rust does;
return interval containment and argument interval containment are not invented.

Strict division/rem reject intervals containing zero, mod requires a positive
lower bound, and shifts require 0..63. The checker SSA now preserves `divz` as
binary tag28 instead of conflating it with strict division (initially23 before
upstream unsigned shift/comparators reserved23..27); evaluation remains
the same zero-tolerant operation. This is not a runtime/builtin slot allocation.
Pure calls reuse upstream c62aa3d/b68263a/e9434b2 rather than a CLI workaround.

Whole-body coverage is established BEFORE interval inference. Unknown/array
signatures, complex/invalid checker bodies, unsupported operations and unknown
callee signatures increment an explicit skipped count, never a checked count.
Arrays and bit-xor remain unverified by this slice; the broader typechecker
and parser cutover gates remain open. The existing experimental check banner
continues to disclaim complete Rust verification. In particular, a Rust-valid
fill/sum function still fails native compilation; this is an executable REMAINING
gap, not a green array-verification assertion.

`test_scalar_check.py` proves dense runtime interval boundaries against declared
arbitrary-precision functional expectations; named Rust/native scalar checks,
pre-creation rejection for build/run; explicit partial coverage; and actual
native images for upstream call fixtures (arity0..8, nested calls, purity,
shadowing and inline delimiter cases) versus the pinned Rust observation route.
The final clean gate runs this independently on actual S2/S3, without changing
or relabeling prior approved evidence.

### Capability-backed native run and test execution

After rebasing onto approved `14e87438`, `cli/process` consumes 114/115/116 and
113 without changing any runtime ABI or frozen C implementation. The later rebase
onto18d35dd preserves upstream atomics/threads117..119 and capacity104; verifier
checks account for the dynamic TempArtifact97..99 calls as well as100..102.
Image emission
and argv preparation precede capability acquisition. The helper returns a
`NativePathLaunchOutcome` preserving phase, actual operation result, policy and
actual cleanup result; it does not report or terminate while holding a live cap.
Every positive creation receives exactly one disposal attempt, including invalid
path, seal error, launch/wait error and nonzero child status. Negative execv
selects LeaveEntriesAndClose1 because a child may have run. Diagnostic path bytes
are never unlink authority. Successful normal cooperative completion selects
RemoveOwned0 under the explicit precondition that all users, including descendants,
have ended workspace use: a reaped PID alone does NOT establish that fact.
TMPDIR supplies the trusted stable absolute parent, otherwise /private/tmp;
this is an operational caller precondition, not a path-based trust inference.
Crash/default-signal/SIGKILL residue and hostile same-UID mutation remain outside
the guarantee. Run no longer uses guessed clock paths or pathname removal.

`cli/test_run` emits a normal-entry image for exactly one catalog-selected fid,
verified against the independently compiled public metadata and original name.
It temporarily selects an entry root map, never rewrites body labels, parses
PASS text as IPC, invokes Rust, or forwards to ultrac. Each fresh process resets
mutable state. The compiler now returns zero for TEST fallthrough rather than
an incidental last temporary; explicit return/exit statements keep their actual
results. This existing semantic fix is necessary for the DNS/actor suites and
adds no language/runtime primitive. Failures do not suppress subsequent cases.
All targets are loaded, checked and model-checked even if filtering selects none.
The reporter prints real status/count/labels and durations; default engine is
honestly `native`, --aot is `aot`. Inherited child stderr is explicitly approved
current scope; captured Rust-style failure reasons are a non-blocking followup,
not a covert change to 113 or a new reserved-slot consumer.

Independent review also found logical &&/|| intervals incorrectly narrowed to
BOOL. Scalar inference now uses Rust's inspected bit-and/bit-or interval rules
for these operators, distinct from runtime boolean evaluation. The x:2..2
logical-and/or divisor examples reject instead of reporting checked success.
Dense interval expectations and final S2/S3 differentials cover this refinement.

Bootstrap and host test subjects are DISTINCT execution tiers. Producer
S0->S1->S2==S3 and confined native consumer proofs retain exactly empty PATH and
shell/compiler/linker denial. tests/cli_harness intentionally launches host tools
and compiled CLI subjects; separately labeled host execution may inherit host
PATH and shell, never substitutes a producer or silently weakens bootstrap policy.
The historical confined full-lib/tests pilot preserves actual failures: imported
actor model coverage remains closed, and shell-based host subjects fail in the
confined tier. These are not fabricated 426/426 successes. The separately recorded host tier executes tests/lang and tests/compiler using
the named native compiler plus host subject tools. Existing tests/lang fixtures
use ultrac's pure-fn return/end extension, rejected by the separately pinned Rust
parser; that mismatch is retained, never described as Rust executing those tests.
The compiler suite remains a direct native/Rust host differential. An explicit
ULTRA_TEST_TMP_ROOT keeps shell fixture work directories beneath the tier's own
created parent rather than shared predictable /tmp prefixes. Full imported-model
checking and complete library/host corpus parity remain active subsequent work.

### Compatibility decisions required before production cutover

The authoritative machine-readable rows are in `tests/native_cli/contract.json`.
No missing feature is approved for removal by authorizing this first slice.

1. **Specification:** choose a single authoritative language specification and
   test `spec` against it. A new capability banner is not language-spec parity.
2. **Verification:** preserve the Rust checker/verifier obligations or explicitly
   replace them with a specified native verification contract and differential
   tests. Implement `check --against` on the real live patch protocol.
3. **Tests:** support multipath recursive discovery, substring filtering, fresh
   test state, and failure reporting; decide how JIT/default versus `--aot` maps to
   a fully native language without pretending the modes are identical.
4. **Run:** preserve or explicitly redesign watched/live IO, alternate entries,
   pure-function JSON arrays/results, transaction REPL, and benchmark behavior.
   Decide the normal IO-return versus native process-exit difference explicitly.
5. **Build:** audit supported native IR/runtime operations and fail closed where
   no native implementation exists. Preserve live `--from`, source recovery, and
   runtime needs or approve concrete replacements; never fall back to Rust/C.
6. **Live control:** implement PID/socket inspect, atomic compatible patch/replace,
   rollback of the previous live epoch/state, and live source recovery. On-disk
   ULIV checkpoints are a distinct API, not substitutes.
7. **Artifact/recovery:** preserve required packed ULTR/executable recovery forms
   or define and test an explicit migration. UPUL-only recovery is insufficient.
8. **Release/contributor path:** the bootstrap/release owner must consume the real
   native candidate entrypoint and its declared experimental scope, not an
   `ultrac` filename alias. Rust retirement remains separately gated.
9. **Module ambiguity:** the initial mechanical extraction preserved native
   first-file priority, which differed from Rust's `module_graph_e2e` contract.
   A separately authorized shared-loader fix rejects the inferred pair when both
   `foo.ultra` and `foo/lib.ultra` exist. Explicit `.ultra` paths still select that
   file. Search-root precedence is unchanged: a unique higher-priority root wins;
   ambiguity in the selected root is terminal and cannot be rescued by a lower
   root. Inferred stems trim trailing slashes, as Rust does. Diagnostics name the
   raw import and both normalized conflicting paths in file/library order.
   Native quoted imports remain an extension: the inspected Rust lexer does not
   strip quotes. Tests record that syntax gap rather than counting an unrelated
   Rust parse failure as matching ambiguity diagnostics.

### Validation and provenance

`tests/native_cli/test_review_regressions.py` is the final stage-lineage gate. It
source-builds S0 -> current producer S1 before parsing any new-builtin consumer,
then consumer C1 -> CLI S2 -> CLI S3 and compiler S1/S2/S3/capsule chains,
then runs every source-preservation, imported-model, conflicting-module-path,
launch-status, and key-namespace regression on the actual **S2 and S3** CLI bytes. Resolver
probes use the actual S3 CLI/compiler. Each result and provenance names the tested
stage and digest, with executable cross-checks against its producer proof.
Copying those already-proved bytes into a child sandbox is an explicit test input,
not another source-build proof. No prebuilt bridge replaces a recorded build.
Standalone consumer safety suites without `--candidate` now explicitly build
and record the current producer S1, then report `current-producer-S1-built-consumer-C1`.
They are not proof about a self-rebuilt S2/S3 candidate. Earlier seed-built-S1
safety runs remain preserved and must not be relabeled as S2/S3 coverage.

Run on macOS ARM64 with a verified pinned seed and new output directories:

```sh
python3 -B tests/native_cli/fixtures/test_loader.py \
  --seed /absolute/ultrac-macos-arm64 --output-dir /absolute/new-loader-proof
python3 -B tests/native_cli/test_contract.py \
  --seed /absolute/ultrac-macos-arm64 --output-dir /absolute/new-command-proof
```

Python and `/usr/bin/sandbox-exec` are trusted orchestration, not compilation
backends. Every tested seed/candidate/program process has PATH empty. The sandbox
allows execution only of the pinned seed, generated test artifacts, and scoped
native run temporary binaries. A calibration invocation must demonstrate that
`/bin/sh` is denied. There is no weaker PATH-only fallback if sandboxing fails.
This excludes execution of Rust/Cargo, C compilers, linkers, and shell even by
absolute path; it does not claim the seed was created without a prior compiler.

The trust root is maintainer-published v0.83.0 native seed bytes, SHA-256 pinned by
the harness. The release manifest identifies a dirty source tree; this is not a
clean-source or diverse-compilation attestation. Record this assumption explicitly.
The bootstrap owner controls the maintained seed manifest and packaging policy.

Loader validation preserves the original mechanical-extraction assertions against
its immutable commit. It compares unchanged pre-extraction/current outputs for
relative imports, directory loading, package discovery, cycles, and failures,
while recording ambiguity rejection as an intentional later semantic delta.
`fixtures/test_ambiguity.py` compares native diagnostics/status and selected values
with an explicitly supplied existing Rust reference binary, never a native
backend dependency. Oracle outputs/provenance are separate from sandboxed native
process records. Native `--lib-dir` roots are projected to the oracle's
`ULTRA_LIB_PATH` for root-level comparison, not claimed as Rust flag parity.
The command harness also has the new native CLI build its own entrypoint twice,
requiring current-source native CLI S2/S3 byte equality before running the command
contracts on S2. Literal-argv testing includes every non-NUL ASCII byte and
seed-replayable combinations, not only example strings.
Bootstrap validation follows one explicit cross-revision bridge:
`S0(old pinned seed) -> S1(current-source bridge) -> S2 -> S3`, requiring `S2 == S3`
on identical current source. There is exactly one bridge, never a loop until
convergence. Keep the old-backend bridge artifact/hash distinct; do not relabel
`S1 != S2` as equality. Source-capsule extraction/rebuild is a separate equality
contract, as are loader diagnostics and command semantics.

Each run stores `provenance.json`, `commands.jsonl` with raw stdout/stderr bytes in
base64 plus readable text, and `result.json`. Results include seed/source/artifact
hashes, invocation arguments, environment, and timestamps. Failure records remain
available for diagnosis. Validation is executable, not a mutable evidence document.

## Authorized native routes (2026-12-21 snapshot)

The owner explicitly authorized native process benchmarking, UPUL binary recovery,
persistent ULIV `live` commands, and all ten zero-cc targets. These contracts are
not aliases for Rust's JIT benchmark, canonical ULTR decoder, or PID/socket live
service. `tests/native_cli/parity_gaps.json` distinguishes implemented native
contracts, intentional retirement of in-process JIT REPL/benchmark modes, and
remaining functional/deletion decisions. No default/package promotion or Rust/
Python deletion follows from the functional counts alone.

### Compile-once process benchmarking

```sh
ultra run --bench 3 project -- 'literal $; argv'
ultra run --bench project               # 10 fresh processes
ultra run --bench 0 project             # verify/emit, no launch
```

`--bench [N]` accepts `0..1000000`, default 10; digit-leading filenames need `./`.
The native entrypoint loads/checks/compiles/emits once. Each iteration calls the
same `native_process_image` lifecycle as ordinary run, using a fresh capability
and copied argv backing. A monotonic `clock_ns` bracket measures ONLY synchronous
`proc_execv`: spawn, execution and wait. Creation/seal/disposal/compilation/reporting
are excluded from samples. There is no unreported warmup or speedup claim. The
question answered is whole-process latency on this host, not kernel/JIT throughput.
The comparison baseline is an ordinary single native process launch, not the
retired Rust in-process function microbenchmark.

JSONL consists of a versioned config (iteration count, platform, actual image
BLAKE3, byte-exact argv hex), each actual sample (phase/status, elapsed nanoseconds,
cleanup attempt/status/policy), and a successful summary. `compile_ns` covers
load/check/IR compilation; native image emission is outside it. Child stdio stays
inherited and may interleave non-JSON lines, so this is not captured-output IPC.
Zero iterations produce config/summary only. Every sample is reported AFTER the
single disposal attempt. First nonzero child result is preserved, including 127;
negative operation or disposal failure returns1. No retries. Negative execv keeps
LeaveEntriesAndClose semantics and possible residue. Summation overflow and a
backwards clock are explicit errors after disposal. Cooperative all-users-ended
requirements remain unchanged; no descendant-quiescence inference was added.

### Direct ten-target build

`lib/compiler/targets.ultra` is an emit-only dispatcher over existing pure-Ultra
backends: `macos-arm64`, `macos-x86_64`, `macos-universal`, `linux-arm64`,
`linux-x86_64`, `linux-riscv64`, `windows-x86_64`, `windows-arm64`, `wasm`, `wasi`.
`ultra build [--native] --target <name|all> SOURCE [-o PATH]` is native-only;
`--native` is an accepted explicit spelling, not a C/Rust fallback selector.
The default follows the running image ABI (see host dispatch below). `all` interprets output as a prefix, using the
existing ultrac suffix convention. Every artifact is exclusively created 0755,
including WASM containers. All destinations are preflighted and all images emitted
before the first creation. Existing output/source aliases remain rejected. Later
I/O failure can leave earlier all-target outputs; there is no multi-file atomicity,
blind cleanup, clobbering, or cross-target execution claim.

### Verified source recovery

`ultra pull BINARY [-o NEW_SOURCE]` reuses `std/pull` UPUL verification and returns
the exact embedded source, not a claimed canonical Rust ULTR reconstruction. It
works across all ten emitted formats, including source capsules before Mach-O code
signatures and inside universal binaries. Missing/damaged/unsupported capsules
fail1 without source output. `-o` uses create-new0644, rejecting aliases/existing
files; writer uncertainty remains explicit with no unlink/retry. No PID/socket or
raw Rust ULTR fallback is invented.

### Explicit checkpoint live namespace

```sh
ultra live init state.uliv schema.ultra
ultra live inspect state.uliv
ultra live swap state.uliv compatible-schema.ultra
ultra live rollback state.uliv
```

`lib/cli/live.ultra` reuses `std/live` schema/history/ULIV codecs. Init/swap consume
the same covered full merged graph used by ordinary verification; imported model
violations fail BEFORE checkpoint writes. Only scalar-register schemas are
accepted; tables, relations and queues are explicitly rejected rather than dropped.
Swap checks register preservation and bounds. Init and swap explore the complete
scalar tuple from the actual starting values, including any migrated values.
Each successful transaction must satisfy the step invariants even if it leaves
the tuple unchanged. Any counterexample, incomplete exploration, failed helper
evaluation or invalid start rejects the operation before publication. See
[the resumption argument](../../formal/papers/02-live-updates.md) for the limits
of this stronger admission check.

Init is create-new 0644, inspect is read-only, and swap/rollback persist the changed
ULIV through the existing cooperative single-writer `file_write` contract. That
persistence is NOT crash-atomic, durable, locked or CAS-protected; write failure may
damage the file and is reported as such. A BLAKE3 checksum is integrity data, not
writer authorization. This namespace does not execute code, watch files, expose a
socket, or implement the six-request Rust REPL/PID protocol. Root Rust inspect/
swap/rollback, `--against`, `--from`, ordinary watched run, pure-function JSON,
return/alternate-entry policy and full type/parser equivalence remain explicit
remaining decisions, not features retired merely to enable deleting a crate.

### Executable evidence

`fixtures/test_native_routes.py` runs each route on the ACTUAL final S2 and S3.
All 10 outputs are format-checked, byte-compared against separate native producer
emitters, recovered through both native CLI and producer, and compared with the
all-target matrix. It also executes the real macOS ARM64 image and rebuilds its
recovered source byte-identically. Foreign execution is not claimed. Tests retain
all commands/raw streams, real benchmark samples/argv/status7/127, kernel EFBIG,
denied execution/close-only residue, corrupt source/checkpoint failures, and
init/inspect/swap/rollback with rejected migrations leaving the old checkpoint
unchanged. Timings are functional clock evidence, not published performance claims.
The full clean gate separately requires producer S2==S3==capsule, CLI C1==S2==S3,
and the 435 native host-subject corpus on each stage. It never substitutes host
shell/tool-permitted subjects for confined producer evidence.

## Shared host-ABI dispatch (2026-12-21 snapshot)

Run, per-case test emission, benchmark emission/platform records, and build without
`--target` share `lib/cli/host.ultra`. Supported execution ABIs are macOS ARM64,
Linux ARM64 and Linux x86-64 (target IDs0/3/4 from `compiler/targets`). Explicit
cross-target build choices remain independent of the current host. An unknown ABI
returns an explicit unsupported error; there is no macOS default assumption.
Default process workspace parent is `/private/tmp` on macOS, `/tmp` on Linux;
an explicitly supplied nonempty `TMPDIR` retains the existing cooperative contract.

### Why image ABI metadata rather than guessed host files

The old ultrac detector tries `/proc/self/exe`, then environment `_`, then shells
out to `uname` or assumes macOS ARM64. Neither `_` nor shell execution is available
under the confined `env -i PATH=''` proof. macOS system executables may be universal,
and Apple Silicon systems can even ship an x86-64 `Kernels/kernel` alongside ARM
kernels. Reading unrelated system-file headers would not establish the current
process ABI. Physical hardware and the ABI used by an emulated process can also
differ. Those guesses are rejected, not relabeled pure host detection.

The native-only I/O expression `native_image_target` lowers to private IR opcode61
(`dst`, no inputs). Complete native image emitters materialize their OWN output ABI
as an immediate:0 for macOS ARM64,3 for Linux ARM64,4 for Linux x86-64. This is never
the compiler/producer host. Other image formats, standalone ARM64 code, VM and C99
explicitly yield-1; no unsupported backend silently supplies zero. Locals and
defined functions retain identifier precedence, so this adds no reserved prefix.
Pure `fn` use is rejected. Def/use, version invalidation and relevant backend
allocation/stackification passes explicitly cover opcode61; it is not folded into
a producer-host constant in shared IR reused by a cross-target matrix.

This is functional image-dispatch metadata, NOT source identity, capability
provenance, host-machine authentication or security authority. No new runtime BID,
registry allocation, runtime112..116 change, Rust code, C runtime edit, environment
probe, process launch or shell fallback is introduced. ARM64/x86 emitter metadata
fields are initialized explicitly in Windows/macOS wrappers to unsupported, rather
than leaking a reused Linux/macOS backend setting into the wrong format.

### Execution evidence and the parallel runtime boundary

`fixtures/host_dispatch.py` extends the EXISTING native-routes suite, preserving
the30-suite gate. Confined native subjects verify macOS selection, VM unsupported,
local/function identifier precedence and pure-function rejection. Actual current
CLI bytes cross-compile themselves and a probe to both Linux ELF machine types.
With `--linux-probe-image <cached-image>` the driver executes those images inside
an immutable-ID Docker image in a separately recorded HOST tier with empty subject
PATH/environment, network disabled and no producer/compiler/tool fallback. Possible
CPU emulation is recorded; this is not Linux confined-bootstrap/fixed-point proof.

The Linux probe executes the ACTUAL shared run emitter and `native_test_emit_case`,
dumps their ELF images as test data, and the host driver executes those images
(status0 for ordinary main,17 for the selected test). The CLI's real benchmark0
must match both the selected platform and emitted-image BLAKE3. Default builds must
select the corresponding ELF machine when the platform writer is implemented.
The tests also record actual run/test/benchmark1 runtime readiness. Unsupported
112..116 remains explicit and sets `full_process_runtime_verified:false`; it is
NEVER counted as full portable runtime acceptance. Linux runtime implementations
are owned by the parallel runtime track, not this host-dispatch patch. Combining
both patches and proving full Linux lifecycle behavior remains a cutover gate.

## Drawbacks

- This first artifact deliberately does not replace production `ultra`; maintaining
  the existing CLI remains necessary until behavior-level gates pass.
- The scoped process primitive and temporary artifact lifecycle need stronger
  runtime boundaries before production portability/security claims are justified.
- An experimental specification/report differs from production output. Clear
  labeling prevents false parity but does not resolve the underlying requirements.
- macOS sandbox-based execution proof is not a Linux/Windows proof.

## Rationale and alternatives

### Rename `ultrac` to `ultra`

Simpler packaging, but preserves different defaults, argument parsing, checking,
and live semantics. Rejected: command-name parity is not a user contract.

### Duplicate the `ultrac` implementation

Would produce a quick fork, but creates two language loaders and large CLI mains
that drift. Rejected in favor of a shared loader and thin entrypoint.

### Forward to the Rust CLI or a shell command

Would preserve some behavior superficially while retaining the dependency being
removed. Rejected: the actual artifact must be native and independently executable.

### Rewrite all CLI/live features before exposing anything

Would delay testing the native pipeline and invite speculative implementations.
A clearly experimental vertical slice gives executable boundaries without approving
feature deletion or weakening production gates.

### Do nothing

The existing compiler remains usable, but there is no honest native user-CLI
candidate or behavior-level migration contract.

## Prior art

RFD0004 established the shared self-hosted compiler direction. RFD0005 established
seed-first bootstrap intent but used command counts as a historical parity proxy.
The Rust CLI and its `live_hotswap_e2e`/`module_graph_e2e` tests are the behavioral
reference, not a permitted native runtime dependency. RFD0009's tracing work
illustrates why target/backend capability needs separate validation; this slice
rejects trace flags instead of silently promising that behavior.

## Unresolved questions

### Before production acceptance

- Which of decisions 1–9 preserve the current contract exactly, and which explicit
  changes does the project owner approve? Experimental scope is not that approval.
- What native verification obligations replace Cranelift verification, if any?
- How should runtime-owned private temporary artifacts compose with the tested
  argv-vector launch boundary, without claiming pathname ownership or signal-safe
  cleanup from an ordinary path API?

### During implementation

- How should existing live-control wire types be represented in native modules?
- Which required backend omissions must become explicit compiler diagnostics?

### Out of scope

- Seed acquisition/maintenance, immutable releases, CI migration, and Rust archival
  are owned by the bootstrap/release workstream, coordinated with this CLI contract.

## Future possibilities

After the declared behavior gates pass, the native entrypoint can become the
production `ultra`, and redundant old entry/transition paths can be removed in an
explicit authorized cutover. This proposal does not pre-authorize that change.
