# RFD 0074 · Memory contracts for Ultra

## Proposal

Let the author of a function say which arguments it reads, which it changes, which it keeps, and where it may allocate. Make an incompatible implementation a compile error. A caller can then lend a source buffer to the parser, keep a small result and recycle temporary tables before compiling the next unit. This is a proposal and experiment. The acceptance conditions below apply even to examples the prototype cannot check yet.

## Why the compiler

A source file exists in several forms during a build. The loader reads bytes, the compiler keeps the merged program for diagnostics and recovery, and several parallel passes build temporary tables. A copy can survive until process exit even if its last use was a few microseconds after allocation. Reserving every worker's largest possible table can make an otherwise quick build too large for a small host.

[The allocator library](../../lib/std/alloc.ultra) already provides arenas, marks, reset and explicit allocation. [Reclaim analysis](../../lib/compiler/reclaim.ultra) can prove call-local lifetimes and [layout control](RFD0028-struct-layout-control.md) describes a single record. The missing information is what callers may rely on when a body changes. A faster build achieved by returning a stale pointer would be a failure.

## Reading a signature

```
@memory(borrow input, mut counts, heap 0, stack 0)
fn histogram (input:bytes, counts:i64[]) effects(read,write)
  for i in 0..input.len
    counts[input[i]] += 1
  end
end
```

The caller supplies 256 counters and keeps them. A second argument derived from the same storage as the first would violate exclusivity. Replacing a counter update with a growing collection would require a different contract. A stack limit covers explicit local array payloads, rounded to eight bytes. It excludes register spills, return addresses, ABI bookkeeping and the rest of the call stack.

* `borrow x` lends read access for the call. `mut x` lends exclusive access. Neither permits retaining an alias after return. A growable loan must say `grow x` to replace the backing store. No resizing is legal while a view is live.
* `own x` transfers ownership at the call. This is a move, including through another local name. The callee may retain the value. It must transfer, drop or return it exactly once for linear types. Ordinary owned data can expire unused. Copying requires an explicit operation that creates independent storage.
* `borrow x, view x` ties the result to the lifetime of x. A byte view keeps an offset and length in a specific source. Validate both limits before forming any pointer. A copied result is independent. Reject storing a view in longer lived state, yielding it, sending it to another worker, or returning it without a matching result contract.
* `region` makes the call a scratch scope. Returning, taking an early exit or unwinding a defer closes the scope. The existing checked reclaim contract is the first implementation. Scratch must stay inside the call. Publish through a parent-owned destination or an explicit copy into the parent. A region may contain smaller regions. Each worker owns its own scratch.
* `heap 0` forbids transitive heap allocation. Positive budgets charge payload bytes, including repeated allocation, even if a later reset would reclaim them. Unknown sizes, loops and recursion require a proof or a bounded allocator that fails before the budget is exceeded. Failure must leave the parent intact. A stack allocation that falls back to the heap must be charged there.
* `uninit` requires a proof of complete initialization before any read, exposure or escape of the affected arrays. A full counted store loop is a useful first proof. Early breaks, self-reads and partial writes fail. A target may still zero storage.

`effects(alloc)` remains the outer permission. Memory clauses refine it. A named region parameter should ultimately admit `alloc(scratch)` independently of `alloc(parent)`, with separate rights for growth and reset. A callee cannot silently spend a caller's budget or reset a borrowed arena. Existing raw pointers, foreign calls and user allocator callbacks are explicit trust boundaries. A checked loan crossing one requires a checked adapter. Untyped aliases cannot establish independence.

## Representation

An inline value record stores its scalar fields in the container. Appending or reading a value copies those fields. A row layout uses one stride per record. A column layout stores each field in a separate contiguous span. Demand identical logical results and preserve the alignment of every column. A reference to a whole row has no address in column storage. Bounds checks precede offset arithmetic. Reference fields need a separate ownership rule before they can be treated as independent values.

## Checking and evolution

Resolve names against parameters and check the actual lowered operations before dead code elimination. Follow aliases through assignments and control flow joins. A possibly moved value is unavailable. Check direct calls against their declarations and reject unsupported indirect uses. Reuse stack eligibility and escape analysis at the target's conservative limit. Give errors at the offending function and name the violated obligation. Keep the contract in the canonical program identity.

[Live replacement](RFD0072-executable-semantics.md) has two obligations. First check the whole candidate. Then preserve existing callers' rights at every surviving boundary. A loan cannot become a move, a view cannot silently change owners, a scratch result cannot become persistent and a budget cannot grow. Start with exact agreement where substitutability is uncertain. A rejected candidate leaves the old program and epoch intact. Rollback restores contracts along with code. No native pointers enter a ULIV checkpoint.

Use `@memory(...)` above a function. The self-hosted sources also need the reserved line `//@memory(...)` while the pinned seed predates attributes. Only the seed may ignore it during bootstrap. Loaders and formatters must preserve it. Test both spellings through the native CLI and compiler. A future seed can retire this spelling. Public use should prefer the ordinary attribute, which older compilers reject.

## Costs and alternatives

Keeping only the current allocator library is simpler and sufficient for a trusted local buffer. It cannot invalidate an alias after a move. Automatic escape analysis alone has no visible contract that survives refactoring. Whole-program inference also makes a seemingly private edit change the requirements of distant callers. Explicit annotations cost source space and conservative checks can reject correct programs. An arena that reserves its worst case for each thread can make both memory use and build times worse.

## Acceptance and open questions

Use a clean baseline and experimental compiler, each rebuilding itself from an empty compilation cache. Also compile identical inputs with both producers. Alternate execution order, keep every timing, peak resident set and output size, and compare the digests outside the timed region. Require byte-identical second and third stages, equivalent application outputs, targeted rejection tests, a real swap and rollback, and the full host matrix before adoption. The initial goals are an uncached self-build under 400 ms and peak RSS under 200 MiB on the M1 Ultra. Report regressions even when a different measure improves.

Decide before stabilization how to express parent destinations in generic signatures, how much alias precision the build budget permits and whether a loan ends at its last use or at a lexical boundary. Measure whether smaller code and fewer allocations justify each representation change. Keep the experiment off the release path until the unsupported cases are explicit.

## Experiment scope

The first implementation attaches rights to concrete function declarations and checks calls in UltraIR. The first 63 argument positions can carry rights. Passing an annotated entry through an untyped function reference or thread entry is rejected. A move occurs when calling a function that takes ownership. There is no new standalone move expression. The analysis follows local assignments, typed field projections, offsets and direct view results. It cannot recover arbitrary aliases created outside checked code. Low-level pointer operations, untyped callbacks and previously published data remain trust boundaries. These checks are opt-in. They do not prove safety of every pointer in an existing program.

The fixed allocation domains are `alloc(stack)` for heap-free calls, `alloc(scratch)` for checked call-local reclamation and `alloc(persistent)` for ordinary allocation. Positive heap budgets accept a restricted set of literal sizes and bounded calls. They count payload, excluding allocator overhead. The stack bound covers local promoted arrays. `uninit` checks all local array allocations of a function and rejects unsupported shapes. [WordRegion](../../lib/std/scratch.ultra) limits scratch dynamically. A child borrows the unused tail until it closes. The parent cannot advance or reset during that loan. A checked span records its generation. Reads, writes and copies after reset or close fail. The raw pointer API still requires manual lifetime discipline. Named lifetimes and general parent destination syntax remain open.

Reserve the result before opening the child. A deferred close also runs on early return. The parent keeps its original contents if a size or lifetime check fails.

```
fn produce (parent:WordRegion, dest:WordSpan, x) effects(alloc)
  child = region_child parent 16
  if child == 0; return 0; end
  defer region_close child
  tmp = region_span child 1
  if !(span_set tmp 0 x); return 0; end
  return region_copy_out dest tmp
end
```

[ByteView](../../lib/std/byte_view.ultra) carries source bounds and a backing address. Its runtime check cannot detect an in-place edit or a clear and refill that preserves both length and address. [InlineVec](../../lib/std/packed.ultra) uses a checked `inline_size` and opt-in row or column storage for plain scalar records. Regular structs retain their existing representation. Treat the storage descriptors as opaque. Ultra does not prevent direct changes to their fields.

The self-hosting experiment transfers merged source ownership at the compiler and CLI boundary, sizes IR and loader buffers from actual input, recycles parser frames, reuses per-function alias tables, and uses phase or worker-local scratch for loop analysis, range analysis, register allocation and native and Wasm emission. The live compiler retains a snapshot when it only borrows the input. The compiler library and standalone driver declare memory contracts on every function. The [coverage test](../../tests/compiler/compiler_memory_test.ultra) checks the parsed declarations, including the artifact writer that is outside the bootstrap graph. Projects importing the library can adopt contracts incrementally.

## What the compiler port checks

Each implementation declares a local stack-array limit. The compiler checks both frame sizes when a heap allowance or an overwrite proof depends on promotion. A `stack 0` declaration alone allows heap allocation and says nothing about the rest of the machine frame. Additional clauses describe specific operations the checker can verify, including reading a borrowed argument, mutating or growing a buffer, transferring source ownership, reclaiming a region, avoiding heap allocation and fully overwriting a temporary. Drivers and indirect calls can rely on locally checked limits. They cannot erase argument rights by turning a function into a reference or a thread entry.

A declaration describes its checked operations. It does not prove that every address in the implementation is safe. Existing raw pointers, external handles and object fields can still require manual lifetime reasoning. Changing a buffer's representation or lifetime can have a larger effect than the cost of checking its contract. Measure a complete, uncached self-build and separately ask both compilers to build the same source.

## Lifetimes in a native build

The loader shares successful lookups under an explicit library root for one dependency traversal. Generated runtime declarations use their own source block. The parser retains offsets into the two blocks and the original merged bytes remain available to live updates.

The native driver checks disjoint batches of functions with private proof storage. A violation triggers a serial check in declaration order so the user sees the same diagnostic. Simplification reads a fixed set of callee facts. Each worker writes only its assigned function bodies. The coordinator expands shifts and restores definitions in source order after every successful join. Range analysis likewise publishes rewrites in order, replaying transformations that need fresh function IDs. The ARM64 backend lends bounded emission buffers to successive workers only after linking the preceding result. The [parallel compiler tests](../../tests/compiler/compile_jobs_test.ultra) compare diagnostics, active instructions, function locations, local counts and behavior against synchronous compilation.

For large native CLI builds the model checker reads the same immutable merged text as the compiler. The loader transfers ownership to the compiled program after the model worker joins and all checks succeed. Per-file digests can run alongside compilation. The loader reserves the result buffers, hashes the original bytes before target selection replaces a file, and finishes the remaining digests from the retained first-read buffers before checking coverage. A worker never publishes a pointer into its own heap. [The digest test](../../tests/compiler/target_declarations_test.ultra) changes both files on disk before the worker runs, then checks the results after its heap is gone.
