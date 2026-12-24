# RFD0001 - ultralang Architecture and Eval Plan

- Feature Name: `ultralang-architecture`
- Status: Draft
- Author: `leostera`
- Start Date: `2026-12-17`
- Updated: `2026-12-17`
- Discussion PR: `TBD`
- Tracking Issue: `TBD`

## Summary

`ultralang` is an agent-native programming language and live runtime implemented
in Rust. It targets five constraints simultaneously: native CPU/GPU execution,
sub-millisecond compilation, BPE token efficiency for off-the-shelf LLMs,
safety by construction with built-in bounded model checking, and atomic
on-the-fly modification of running programs. This RFD defines the core IR,
type and verification system, hot-reload runtime, and a double-blinded
evaluation comparing smaller LLMs writing `ultralang` versus C.

## Motivation

Mainstream languages (Rust, C, Python, Lisp) optimize for human text editing in
flat files. When LLM agents write software in them, agents burn most of their
token budget and iteration cycles on syntactic boilerplate, slow compile-test
loops, bounds and ownership errors, unverified state-machine edge cases, and
cold restarts to deploy updates.

If humans never need to read the implementation language—and instead interact
through specifications, invariants, resource budgets, and live behavior—we can
strip away human syntax compromises and build a language optimized strictly for
Transformer mechanics, machine-checked correctness, native hardware lowering,
and live hot-swapping.

## Goals

- **Native CPU/GPU speed:** Pure array kernels lower directly to fused SIMD
  (ARM64 NEON / x86 AVX) and GPU (Metal / SPIR-V) without heavy LLVM pass
  pipelines.
- **Sub-millisecond check & compile loop:** Type, shape, range, linearity, and
  single-pass JIT compilation complete in single-digit milliseconds so agents
  get an interactive `<5ms` oracle over standard tool calls.
- **BPE token efficiency:** Flat, depth-0, fixed-arity SSA wire format using
  common 1-token ASCII opcodes and implicit line numbering, learnable from a
  ~500-token spec by off-the-shelf models without inference-engine access.
- **Safe by construction + model-checkable:** Total kernels (no unbounded
  loops, no raw pointers, no aliasing), symbolic shapes, interval range types
  (no overflow or out-of-bounds), linear buffers, and compile-time bounded
  model checking over finite-state protocol transitions (`@inv`).
- **Live on-the-fly modification:** Agents can hot-swap pure kernels,
  transitions, and verified state migrations into a running program atomically
  at step boundaries with instant hash-based rollback.
- **Empirical validation:** Prove or falsify the thesis with a double-blinded,
  executable benchmark comparing smaller models (e.g., DeepSeek) on `ultralang`
  versus C with sanitizers.

## Non-goals

- Human readability or ergonomic hand-authoring of the wire format.
- Supporting arbitrary unbounded recursion, raw pointer arithmetic, or
  unmanaged multi-threaded shared memory inside user code.
- Requiring custom tokenizers, logit masking, or white-box inference access
  (though the IR remains compatible with constrained decoding when available).
- Replacing external host I/O stacks (sockets, TLS, `io_uring`/`kqueue`); those
  remain in the thin Rust host runtime feeding typed event batches.

## Guide-level explanation

An `ultralang` program separates **immutable compute** from **bounded live
state**:

1. **Schemas (`state`)** declare bounded relational tables and fixed-cap
   buffers identified by nominal UUIDs.
2. **Kernels (`fn`)** are pure, total, linearly-typed, rank-polymorphic array
   transforms identified by BLAKE3 content hash.
3. **Transitions (`tx`)** are total, bounded step functions
   `(State ⊸, EventBatch) -> (State, Effects)` checked against protocol
   invariants (`inv`).
4. **Live runtime (`ultra-rt`)** owns the state arena and an atomic dispatch
   table (`UUID -> compiled hash`). Agents patch a kernel or transition via a
   tool call; the compiler verifies types and invariants, JITs native code, and
   swaps the dispatch pointer at the next quiescent step boundary.

### Example: Fused array kernel (Game of Life step)

Lines are implicitly numbered `@1..@8`; `@0` is the input `[H,W]0..1`:

```text
fn [H,W]0..1 -> [H,W]0..1
pad 0 @0
win 3 3 @1
sum 2 @2
sub @3 @0
eq @4 3
eq @4 2
and @0 @6
or @5 @7
```

The compiler returns inferred shapes, exact integer intervals (`@3:[H,W]0..9`,
`@4:[H,W]0..8`), and the content hash (`hash:9c4f`) in `<1ms`, emitting a
single fused native kernel with zero heap allocations.

### Example: Live hot-swap with model checking (IRC `DROP`)

When an agent submits an incomplete `DROP` transition that deletes a client
from `clients` (`@0`) without cleaning `members` (`@1`), the bounded model
checker rejects it before hot-swapping and returns a minimal counterexample:

```text
ERR inv#2 violated: all (c,_) in @1 => c in @0
trace (MAX_C=2, MAX_CH=1):
  1. JOIN(c0, ch0)
  2. DROP(c0) -> (c0,ch0) in @1, c0 not in @0
```

The agent submits a 1-node patch (`del_where @3 @1 0 == @2`). All invariants
pass, native code compiles, and the running IRC server atomically switches to
the new `DROP` handler on the next event tick with zero dropped connections.

### Diagram

```mermaid
flowchart TD
  A[Agent emits flat SSA patch] --> B[Parse + Type / Shape / Range / Linear Check]
  B -->|Error| A
  B --> C[Bounded Model Checker on @inv]
  C -->|Counterexample trace| A
  C --> D[Single-Pass Native JIT: CPU SIMD / Metal GPU]
  D --> E[Atomic Dispatch Swap at Step Boundary]
  E --> F[Live Running Program]
  F -->|Telemetry / Runtime Guard| A
```

## Reference-level explanation

### Architecture and boundaries

The repository is organized as a Rust workspace of thin, focused crates:

- `ultra-ir`: Canonical flat SSA graph, nominal UUIDs, BLAKE3 content hashing,
  BPE-minimal text codec, and graph patch operations.
- `ultra-check`: Symbolic shape checker, interval range analysis, linear
  ownership checker, and bounded explicit-state model checker for `inv`
  properties.
- `ultra-jit`: Fast native codegen. Phase 1 lowers directly to native machine
  code via Cranelift (CPU scalar + SIMD). Phase 2 adds fused Metal / SPIR-V
  GPU kernel lowering for pure array kernels.
- `ultra-rt`: Preallocated state arena, epoch-reclaimed native code cache,
  atomic dispatch table, hot-swap coordinator, verified schema migration
  runner, and shadow/rollback controller.
- `ultra-cli`: Thin CLI + JSON/MCP tool server exposing `put_schema`, `put_fn`,
  `put_tx`, `patch`, `check`, `run`, `hotswap`, and `rollback` to agents.
- `ultra-eval`: Double-blinded benchmark harness comparing models on
  `ultralang` versus C (`clang -O2 -fsanitize=address,undefined`).

### Data model and interfaces

- **Identity vs. label:** Every persistent entity has an opaque ID:
  - Nominal `UUID` for schemas, tables, fields, transition slots, and distinct
    domain types (preventing structural confusion such as `Nick` vs `Channel`).
  - Structural `BLAKE3` hash for pure kernels, types, and immutable transitions
    (enabling deduplication, caching, equivalence proofs, and instant rollback).
  - Human/domain labels (`"clients"`, `"nick"`) live in optional sidecar
    metadata and are surfaced in the agent's local `@0..@k` alias header.
- **IR structure:** Depth-0 flat 3-address SSA instructions. No nesting, no
  operator precedence, no raw pointers, no unbounded loops. Iteration uses
  structured array combinators (`map`, `fold`, `scan`, `win`, `gather`,
  `scatter`) and bounded fueled loops (`fix<N>`).
- **Type system:**
  - Scalars carry exact closed intervals `lo..hi` (e.g., `0..1`, `0..9`) or
    fixed IEEE floats (`f32`, `f64`).
  - Arrays carry symbolic dimensions `[H, W]` with linear arithmetic constraints
    checked statically.
  - Buffers and state handles are linear (`⊸`), guaranteeing single ownership
    and zero aliasing for safe in-place reuse.
  - Relational tables carry static row caps (`<= MAX`) and typed foreign-key
    indices (`Id<Table>`).

### Lifecycle and failure semantics

1. **Step execution:** The host runtime invokes `step(state ⊸, event_batch)`
   synchronously per tick/shard. Because `step` is total and bounded, every
   tick completes within a statically bounded worst-case step count.
2. **Code-only hot-swap:**
   - Compile & verify new `fn` or `tx` off the hot path.
   - Verify signature and schema hash match the active slot.
   - Atomically update the slot's function pointer (`ArcSwap` / atomic table)
     so the next step boundary executes the new code.
   - Retain old machine code in the epoch cache until in-flight steps finish,
     and keep its hash pinned for instant rollback.
3. **Schema-changing hot-swap:**
   - Agent supplies `new_schema`, `new_txs`, and a total linear migration
     function `migrate: OldState ⊸ NewState`.
   - Model checker verifies that for all bounded reachable `s` satisfying
     `old_inv`, `migrate(s)` satisfies `new_inv`.
   - At a quiescent step boundary, the runtime executes `migrate` into a fresh
     preallocated arena, atomically swaps `(state_ptr, dispatch_table)`, and
     resumes.
4. **Failure & rollback:** Any failed check rejects the update without touching
   the live runtime. If a runtime budget guard or external health check fails
   after a code-only swap, `rollback(slot, prev_hash)` flips the pointer back
   in one atomic store.

### Invariants

- **Soundness:** No program accepted by `ultra-check` may trigger memory
  corruption, integer overflow, out-of-bounds access, data races, or
  non-termination inside a single `step`.
- **Quiescent atomicity:** A live step never observes a half-swapped set of
  transitions or a schema/code mismatch.
- **No silent drops:** Bounded buffers/tables require explicit overflow policy
  (reject, drop, or disconnect) enforced by the type and model checker.
- **Determinism:** Given identical `(initial_state, event_log, swap_log)`,
  replay produces bit-identical states and outputs.

### Compatibility and migration

Pre-1.0, IR opcodes and wire format may break freely. Once benchmarks stabilize,
the IR will carry an explicit version byte in every content hash so incompatible
code artifacts can never be linked or hot-swapped across versions.

### Security, privacy, and observability

- **Trust boundary:** Agent-generated IR is untrusted input. `ultra-check` and
  `ultra-jit` act as the sole safety gate before native code is made
  executable (`W^X` memory permissions on JIT pages).
- **No ambient authority:** `ultralang` code cannot issue arbitrary syscalls;
  all I/O crosses typed effect outputs inspected by the host runtime.
- **Observability:** Every check, compile, model-check state count, hot-swap
  hash transition, step latency histogram, and rollback is emitted as
  structured events so agents and humans can inspect live behavior.

### Rollout and validation

1. **Vertical slice 1 (Core IR + Checker + Cranelift CPU JIT):** Parse,
   type/shape/range/linearity check, and natively execute pure array kernels
   (including Game of Life and SIMD-style byte scans) with unit + property
   tests.
2. **Vertical slice 2 (Bounded State + Model Checker + Live Hot-Swap):** Add
   relational tables, `tx` transitions, explicit-state `@inv` model checking
   with counterexamples, and atomic hot-swap + rollback while a program runs
   live traffic.
3. **Vertical slice 3 (Double-Blinded Eval: `ultralang` vs. C):**
   - 15–20 balanced tasks across array/numerical, byte-parsing, and stateful
     protocol domains (plus live-patch tasks).
   - Identical problem specs, retry/tool-call budgets, and hidden executable
     test + fuzz suites.
   - Fair C baseline compiled with `clang -O2 -Wall -Wextra
     -fsanitize=address,undefined`.
   - Measured metrics: hidden test pass rate, sanitizer/UB failure rate, total
     input + output BPE tokens (including spec overhead), wall-clock time to
     green, and native execution latency.
4. **Vertical slice 4 (Metal GPU backend):** Lower pure fused array kernels to
   Apple Silicon Metal shaders directly from `ultra-ir`. *(Superseded and
   specified in full — covering dependency-free Metal MSL and CUDA PTX backends —
   by [RFD0031](RFD0031-gpu-backends.md).)*

## Drawbacks

- **Zero LLM pretraining prior:** Off-the-shelf models know C deeply and know
  zero `ultralang`; the ~500-token spec + cookbook must overcome massive
  pretraining inertia.
- **Bounded capacity friction:** Requiring explicit caps and backpressure
  policies upfront increases initial design overhead for simple scripts.
- **Model-checker state explosion:** Naive explicit-state model checking only
  scales to small downscaled bounds (`MAX_C=3`) unless paired with symmetry
  reduction or symbolic checking.
- **Custom JIT maintenance:** Avoiding LLVM buys `<1ms` compiles at the cost of
  owning lowering and SIMD/GPU tiling heuristics.

## Rationale and alternatives

### Proposed design

Combining a flat BPE-tuned SSA IR, range/linear types, bounded model checking,
Cranelift native JIT, and atomic step-boundary hot-swapping directly answers
all five constraints without requiring white-box LLM inference access.

### Simpler or narrower approach

A restricted Rust subset + `cargo` + dynamic libraries (`libloading`) was
considered, but Rust's compile latency (seconds), borrow-checker verbosity,
lack of built-in state-machine model checking, and high token overhead fail the
core goals.

### Other alternatives considered

- **WebAssembly (WASM/WAT):** Fast JIT and sandboxed, but lacks symbolic
  shapes, range types, linearity, relational tables, GPU lowering, and
  built-in model checking.
- **Futhark / Dex:** Strong inspiration for rank-polymorphic array kernels and
  GPU fusion, but neither targets agent-minimal wire IR, reactive state-machine
  model checking, or live hot-swapping.
- **Erlang / BEAM:** Gold standard for live hot code reload, but dynamically
  typed, GC'd, and far from native SIMD/GPU compute speed.

### Do nothing

Continue having agents generate C/Rust/Python, accepting slow compile loops,
high token burn, silent UB/protocol bugs, and cold-restart deployments.

## Prior art

- **Unison:** Content-addressed definitions and decoupling identity from human
  names.
- **Futhark & APL/Q/Uiua:** Rank-polymorphic array combinators, virtual views,
  and fused GPU/SIMD lowering.
- **TLA+ / Quint / Lustre:** Finite-state reactive transition systems with
  compile-time invariant model checking.
- **TigerBeetle:** Fixed-budget arenas, Sans-IO deterministic stepping, and
  strict bounds everywhere.
- **Erlang / BEAM:** Atomic code hot-swapping across module versions.
- **Cranelift:** Sub-millisecond native machine code generation in Rust.

## Unresolved questions

### Before acceptance

- **Q1 (Target eval models):** Which smaller models and inference provider
  should be the primary benchmark subjects?
  - (a) DeepSeek API (`deepseek-chat` / `deepseek-reasoner`)
  - (b) Local `llama.cpp` / Ollama quantized models (e.g., Qwen2.5-Coder / DeepSeek-R1-Distill)
  - (c) Cloudflare Workers AI / OpenRouter multi-model suite
  - *Recommendation:* (c) or (a)+(b) so we test at least one fast API model and one local small model.
- **Q2 (v0 GPU timing):** Should Vertical Slice 1–3 complete CPU native + model
  checker + live hot-swap + eval before adding Metal GPU lowering, or build
  Metal GPU before running the first eval?
  - *Recommendation:* Run the first eval on CPU native + model checker + live
    hot-swap first to validate the language hypothesis before investing in GPU
    tiling. *(Deferred during v0; now designed in [RFD0031](RFD0031-gpu-backends.md).)*
- **Q3 (Wire syntax encoding):** Should the initial wire format use explicit
  `@n` refs (`sub @3 @0`) or purely positional/letter refs (`sub d a`) to save
  ~1 BPE token per ref?
  - *Recommendation:* Measure exact token counts with `tiktoken` and run a
    quick ablation on 3 tasks before freezing v0 syntax.

### During implementation

- Exact symmetry-reduction strategy in `ultra-check` for relational table model
  checking.
- Choice of JIT backend for ARM64 NEON vectorization (Cranelift SIMD intrinsics
  vs. direct ARM64 emitter for fused loops).
- Exact representation of variable-length byte slices inside bounded arenas.

### Out of scope

- Distributed multi-node choreographies across separate machines (single-host
  multi-core + GPU first).
- Visual/2D human projectional UIs (CLI/telemetry views only in v0).

## Future possibilities

- White-box constrained decoding and compiler-injected forced tokens for
  self-hosted open-weight models.
- Compiler-verified equivalence (`equiv(h1, h2)`) allowing agents to
  autonomously search for faster GPU schedules with zero risk of regression.
- Shadow-traffic live A/B execution comparing two kernel hashes on real
  production events before flipping traffic.
