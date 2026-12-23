# RFD0024 - Call-local overflow-slab reclamation

- Feature Name: `call-local-overflow-slabs`
- Status: Draft (native candidate; validation pending)
- Author: `issue-1`
- Start Date: `2026-12-23`
- Extends: `RFD0023`, `RFD0018`

## Summary

Extend RFD0023's existing conservative eligibility proof to reclaim private
native overflow mappings, rather than retaining every slab transition. Record a
predecessor footer outside each slow mapping's usable bytes. On return from an
eligible physical frame, release only the mappings newer than its entry slab,
then zero and rewind the original slab's call-local suffix.

This is a native-only follow-up. It neither changes the eligibility proof nor
implements general automatic memory management. The separate Wasm continuation,
allocation-failure tests and evidence are not part of this work.

## Motivation and guide-level model

A helper that creates a 64 MiB temporary exceeds the initial native slab even
when its only return value is a scalar length. RFD0023 safely declined to rewind
that transition, but repeated calls still retained large mappings. The same
issue affects smaller temporaries in workers with a smaller initial arena.

An eligible helper now releases its own overflow mappings on return. Returned
bytes, borrowed collection growth, unknown calls, fibers, raw pointer operations
and other effects outside the existing proof still opt out. A caller-owned
large buffer must remain valid across such a helper, including when the caller
already occupies an overflow slab.

The unit of reclamation remains a physical function frame, not a loop or an
optimized tail-call iteration. A function that never returns has no new bound.

## Reference-level contract

### Mapping ownership and layout

The allocator context retains its existing CUR and END words at offsets 0 and
8. Initial process and worker mappings need no footer. Each supported slow-path
mapping reserves 32 bytes after its usable END:

| Offset from usable END | Meaning |
| --- | --- |
| 0 | Mapping base |
| 8 | Full mapping length, including footer and alignment padding |
| 16 | Previous CUR, captured before publishing the new mapping |
| 24 | Previous END, captured before publishing the new mapping |

For aligned request N, map at least N+32 bytes, page-rounded with the existing
minimum slab size. Reject sizes that could overflow request alignment, footer
addition or page rounding. Never write the footer or publish the new context
until mmap succeeds. The usable END excludes all footer bytes on every affected
allocator variant, including the separate macOS x86-64 runtime override.

Ordinary allocations cannot occupy footer storage. Each predecessor is an
older, still-live mapping. These are private implementation details of one
newly generated image, not a serialized format or an old-runtime linking ABI.
Collection layouts, builtin IDs, IR opcodes and context offsets do not change.

### Returning from an eligible frame

Save entry CUR/END in private stack slots. Reserve a separate return-value slot
outside argument/spill storage. At the shared epilogue:

1. Save the scalar return value before any syscall.
2. Compare current END with entry END. Equality stops the mapping walk, even
   when the entry slab itself has a footer.
3. Read all four footer words before munmap. Save the predecessor in the
   allocator context, outside the mapping about to be released.
4. Unmap exactly the recorded base and full length. A failure is fatal; do not
   continue walking or rewind after failure. Reload state on the next iteration
   rather than relying on syscall-clobbered registers or unmapped footer bytes.
5. Once back at entry END, zero [entry CUR, recovered CUR), restore entry CUR,
   and reload the saved return value.

The existing prologue/epilogue rules still apply to shrink-wrapped returns,
outlined cold returns, stack alignment and tail-call loops. Extra allocator
callee-saved registers are saved/restored. Cleanup uses only scratch registers
and the reserved stack storage. Windows retains the old same-slab guard.

### Target and concurrency boundaries

ARM64 and x86-64 compiler contexts carry a private `heap_unmap_nr` initialized
only by supported complete-image constructors. Zero disables overflow release,
so Windows wrappers never inherit Unix cleanup by sharing an emitter. macOS
x86-64 uses its actual syscall namespace, not the Linux number. RISC-V remains
a Linux-only emitter.

Worker CUR/END words remain private to their existing allocator contexts.
Cleanup cannot walk another worker's chain. This does not add thread support to
unsupported ports or establish scheduling overlap. Tracing allocation events
continues to describe allocations; no live-RSS accounting claim is introduced.

Allocation-size, mapping and release failures use a fatal native instruction
before invalid storage can be used. This is not a recoverable allocation API.
The contract assumes valid allocator state and ordinary collection operations;
it is not a guarantee for forged handles or arbitrary raw writes.

## Validation and rollout

Keep the earlier c376 source, reviews and proof directories immutable. This
candidate requires newly rebuilt producers and exact clean committed proofs.
The existing regression suite is extended with qualified-native checks for
multiple overflow mappings, both return paths, entry into an already-live
caller slab, zero-filled cursor reuse, and worker-private overflow chains.
The original cross-slab retention assertion changes to reclamation on supported
native hosts; foreign/unknown host IDs are not treated as capability evidence.

Cursor equality alone does not prove OS mappings were released. Retain a
separate bounded native process mapping-size observation before/after repeated
large calls. This is lifecycle correctness evidence, not a throughput/RSS
benchmark or a universal memory bound. No stale-pointer dereference is needed.

Run the unchanged three-host primary contract: macOS ARM64, native Linux ARM64
and native Linux x86-64. Foreign emission/structural checks and emulation do not
substitute for actual native execution. In particular, do not infer runtime
qualification of macOS x86-64 or RISC-V from successful emission.

## Drawbacks and alternatives

The footer costs 32 bytes per overflow mapping plus page padding. Eligible
frames need additional stack space and syscalls when crossing slabs; zeroing
retained storage still has a cost. The existing conservative proof leaves many
real programs with process/thread-lifetime allocations.

Doing nothing preserves RFD0023's safe partial mitigation but retains large
call-local mappings. Restoring only the old CUR would mix unrelated mappings.
A new context-linked header would require changing initial process and worker
context layouts. General tracing/reference counting or interprocedural escape
analysis is substantially larger and remains out of scope.

## Unresolved questions

- Acceptance requires independent native code review and fresh exact-head
  execution, including OS mapping-release evidence.
- Runtime qualification of additional native execution hosts remains separate.
- General escaping-object, fiber and arbitrary-call lifetimes remain out of scope.
