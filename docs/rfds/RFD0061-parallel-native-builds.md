# RFD 0061 · Parallelize a single native build

## Decision

The macOS arm64 build commands can overlap work on one immutable source graph. This change targets the cost of rebuilding an entire program from scratch. No intermediate result is read from an earlier build. Small inputs continue to use serial passes. The compiler library keeps its serial in-memory emitters, and the command layer explicitly requests workers through an entry point with IO and state effects.

## Work before code generation

The [loader](../../lib/compiler/loader.ultra) records which lines to omit during import resolution and copies contiguous source spans after dependency traversal. It preserves line boundaries, source digests and resolution order. The [compiler](../../lib/compiler/ir.ultra) reuses tokens on simple statements, indexes literal spellings before looking up visible names, and decodes operand roles once per simplification pass. Simplification stays ordered because later functions can depend on earlier decisions.

For large builds, [ultrac](../../examples/ultrac/main.ultra) checks scalars concurrently with compilation. The [native CLI](../../lib/cli/native.ultra) also checks declaration coverage and runs the model with the requested bounds on the same covered graph. The worker returns one success bit. On failure, the caller repeats verification with diagnostics in the original order. Source bytes stay alive through the join. Check commands that need the graph itself retain serial ownership.

## Work after optimization

[Range analysis](../../lib/compiler/range.ultra) distributes live functions among at most 16 lanes. Each worker rewrites private IR with local jump addresses. Publication follows function order, relocating any appended bodies. Overlapping input, recursive function splitting and exhausted reservations take ordered paths. The second invocation respects the per-function completion mask.

The [ARM64 emitter](../../lib/compiler/arm64.ultra) sizes the frame and entry tables before lowering. Each job owns a contiguous range of function IDs and private scratch space, including its forwarding registers and floating-point diagnostics. A job copies instructions and fixup columns into bounded caller storage. Joining releases worker memory, so pointers into that memory cannot represent a result. The coordinator rebases offsets in source order. If a job cannot launch or its result outgrows the reservation, the coordinator emits that range itself. Tracing and register verification retain the serial emitter.

Packing the macOS source capsule overlaps lowering. The uncompressed source length plus the 60-byte envelope bounds its storage. The coordinator embeds the completed capsule before signing. A failed launch leaves the ordinary packing path intact.

## Cost and validation

Copying IR and relocation tables increases memory pressure. Parallel execution also uses more CPU at once. Reusing prior artifacts would help an incremental workload while leaving a first build unchanged.

Compare [range rewrites](../../tests/compiler/range_parallel_test.ultra) and [native images](../../tests/compiler/arm64_parallel_test.ultra) byte for byte. Bootstrap from the authenticated historical seed. Require stages two and three to match, then time individual launches building `examples/ultrac` with a new destination and empty package cache each time. Include loading, checking, emission and writing. Record first launches separately, alternate the two command lines and verify each result outside the timer. An empty package cache does not evict filesystem pages.
