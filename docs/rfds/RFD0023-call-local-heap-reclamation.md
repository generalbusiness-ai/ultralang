# RFD0023 - Conservative call-local heap reclamation

- Feature Name: `call-local-heap-reclamation`
- Status: Implemented (partial mitigation; integration proof pending)
- Author: `issue-1`
- Start Date: `2026-12-23`
- Extends: `RFD0004`, `RFD0018`

## Summary

Mitigate [issue #1](https://github.com/leostera/ultralang/issues/1) by reclaiming
allocations only in functions whose complete optimized IR proves that their
bytes/vec allocations remain local. Native ARM64, x86-64 and RISC-V restore a
saved cursor only when its slab has not changed. Wasm/WASI restore the linear
heap cursor, including after successful memory growth. Unknown effects opt out.

This is **not full auto-reclaim-on-return parity**. Escaping allocations,
functions outside this proof, and native slab transitions retain the existing
allocator lifetime. The previous unconditional promise in `ultra spec` was
incorrect for the self-hosted toolchain. Reclamation across arbitrary calls,
object graphs, fibers and slab chains requires a separate design. Wasm OOM
failure behavior is an independent change, not a consequence of cursor rewind.

## Motivation and scope

The self-hosted runtimes allocate collection descriptors and backing buffers
with bump allocators. An ordinary helper that creates a 4096-byte bytes buffer,
formats a number, and returns only its length previously retained that memory
on every call. Repeated calls in a loaded Wasm instance have the same problem.

Blindly restoring every function's entry cursor is unsafe: a callee may return
an allocated handle, store it in a caller-owned collection, grow a borrowed
collection, or publish memory to a worker. This increment proves the narrow
case instead of guessing which untyped integer values are live pointers.

No seed, external compiler, native runtime ABI, allocation builtin ID or IR
opcode is added or changed. The proof is shared in
[`lifetime.ultra`](../../lib/compiler/lifetime.ultra).

## Guide-level model

A helper such as this can reclaim its temporary memory:

```ultra
io work (n:i64) -> i64
  b = bytes_new 4096
  bytes_push_i64 b n
  return b.len
end
```

Returning `b`, storing it in a borrowed vec, or growing a caller-owned bytes
buffer instead disables the optimization for that entire function. Nested
handles stored only in a local vec are allowed, but extracting a collection
element and returning it is conservatively rejected.

There is no new annotation or manual free operation. Programs must not assume
that every syntactically local allocation is reclaimed: maps, raw buffers,
structs, ordinary calls and many otherwise safe functions remain outside the
proof. Long-running applications using those paths still need bounded reuse.

## Reference-level contract

### Eligibility

The proof examines the optimized function, not source spelling:

1. Require at least one `bytes_new` or `vec_new` builtin.
2. Permit only scalar instructions, control flow, static literals, returns,
   argument setup and the explicitly enumerated bytes/vec methods.
3. Reject ordinary calls, raw pointer operations, arrays/struct memory access,
   state access, atomics, probes, FFI, fibers, thread operations and every
   unknown instruction or builtin. An optimizer-lowered tail call that has
   become a loop has no remaining call effect and can qualify.
4. Compute a flow-insensitive fixed-point origin union for every local slot:
   local allocation, external/scalar, or both. Parameters are external;
   allocation results are local; MOV aliases preserve origin. Collection
   content reads are conservatively both. Lengths and zero-valued mutator
   results are scalar, not handle origins.
5. Reject allocation-derived unary/binary computations and comparisons.
   Provenance of a computed address is not proof of an exact owned handle.
6. Reject allocation-derived branch conditions. Otherwise control flow could
   encode an address in a branch-selected scalar or collection length.
7. Require every collection receiver to be exclusively local. Mixed aliases
   and borrowed receivers opt out, including scalar-only mutations that can
   grow their backing storage. Reject allocation-derived `bytes_push` copy
   lengths, `vec_trunc` lengths and `bytes_push_i64` values: these influence
   descriptor lengths later exposed as scalar `bytes_len`/`vec_len` results.
8. Reject every return value that may derive from a local allocation.

The conservative arithmetic, branch and metadata restrictions are essential
parts of the proof, not optional optimization quality improvements. Future
builtins do not qualify automatically.

### Native lifecycle and zero initialization

Reserve two private stack words in each eligible function: entry cursor and
entry slab end. Save them after the prologue, before body execution. At the
shared epilogue, preserve the return register, compare current and saved slab
ends, then zero `[saved_cursor, current_cursor)` and restore the cursor only
if the ends match. Fresh allocation therefore continues to observe zero-filled
memory, including descriptors and unused payload bytes.

A shrink-wrapped early return before the prologue does not allocate and does
not visit this epilogue. Body returns and outlined cold returns use the shared
epilogue. A tail-call loop does not overwrite the entry marker. The mark is
outside argument and local spill slots.

A slab transition deliberately skips both zeroing and rewind. The current
allocator has no recoverable slab chain, so restoring only its old cursor would
mix unrelated mappings. This increment neither unmaps those slabs nor claims
a bounded heap for a function that repeatedly crosses slabs.

### Wasm lifecycle and zero initialization

Reserve a separate i64 local for the entry `$hp`. Restore it before each explicit
return and at function fallthrough, preserving the return value on the operand
stack. The saved local is distinct from compacted locals and CFG-dispatch state.

Wasm memory growth preserves existing linear addresses. The allocator already
zeroes every aligned allocation before returning it; bytes/vec descriptors and
backing storage both go through that allocator. Rewound storage is cleared on
its next allocation, not on function return. Memory pages are not shrunk.

### Concurrency and suspended execution

Native worker trampolines initialize private allocator contexts: `x28` on
ARM64 and `r15` on supported x86-64 workers. Their cursor/end words are not the
parent's metadata. Eligible functions cannot publish local memory through a
shared receiver, raw store, call or thread operation. Current Wasm MVP memory
is unshared and OS thread spawning is unsupported. RISC-V's thread operation
remains unsupported; no new concurrency support is implied.

Fiber creation, stepping and suspension do not qualify. This increment does
not introduce lifetime management for suspended frames or change ownership of
caller-provided shared memory.

## Validation

[`heap_lifetime_test.ultra`](../../tests/compiler/heap_lifetime_test.ultra)
contains compile-only rejection checks and bounded generated-native checks for
transient allocation reuse, all return paths, collection growth, nested local
handles, zero-filled reuse, native slab-transition opt-out, portable worker
isolation, and returned/stored/borrowed-growth/recursive escape preservation.
Rejection fixtures are compiled for eligibility only, never executed.

[`heap_lifetime.ultra`](../../tests/fixtures/heap_lifetime.ultra) provides public
entrypoints for independent generated Wasm/WASI checks: retained-byte probes,
early returns, growth, escaped handles, constructor zeroing and repeated entry
calls in one loaded instance. Compare identical bounded workloads with stock
`7d43e7f` and the candidate compiler; do not run an exhaustion stress test.

Use a compiler rebuilt from the changed sources and retain actual artifacts,
raw journals and source identities. A portable test that allows unsupported
`thread_spawn == 0` does not establish that a native worker launched; supported
host evidence must separately assert a positive handle and correct join result.
No scheduling-overlap claim follows from a successful spawn/join alone.

Final integration still requires the clean committed three-host primary CI
contract. Cross-emission, Rosetta execution, an unconfined development preflight
or S2/S3 equality alone is not that proof.

## Alternatives and limitations

Doing nothing preserves unbounded retention for even simple nonescaping helpers.
Changing only the documentation would describe the bug without mitigating it.
Blanket rewind is smaller but invalidates escaped objects and borrowed backing
storage. Per-object ownership, reference counting, tracing GC or linked arenas
could cover more cases, but require a broader runtime/FFI/async design and
cannot be substituted for this small proof without review.

The chosen scope deliberately trades coverage for conservative rejection. It
adds stack/local storage and clearing work to eligible native functions, does
not reduce Wasm's allocated page count, and leaves many real allocation-heavy
programs with process/thread-lifetime retention. Issue #1 must not be closed as
fully resolved on the strength of this mitigation.
