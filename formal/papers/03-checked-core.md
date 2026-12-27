# What can the compiler preserve through lowering?

Two values can occupy the same machine word and admit different operations. This distinction matters even for a function that only forwards an argument.

```ultra
fn twice (n:i64) -> i64 effects(pure)
  return n * 2
end

fn relay (x) effects(pure)
  return twice x
end
```

The call `relay "abc"` fails at the caller. Checking the body of `relay` for arithmetic would miss the error. Checking its numeric parameter before storing or passing a value makes declaration order irrelevant. The [native fixtures](../../tests/lang/compatibility_test.ultra) cover copies, field reads, typed collections, constructors and branch joins.

## What a declaration establishes

A source parameter or result without an annotation follows the numeric convention. In a typed transfer a number cannot silently acquire a reference type, and a reference cannot become a number. One literal can play two roles. Writing `0` in a destination that permits a missing handle is a special case. A variable that can evaluate to zero still carries its own type.

[NumberBoundary](../Ultra/Semantics/NumberBoundary.lean) proves both exclusions by induction over sequences of typed transfers. The abstraction groups references by whether zero is allowed. The implementation separately checks the exact destination, including payload arguments and array widths. [Address](../Ultra/Semantics/Address.lean) shows how compatible views and nullability survive joins and primitive offsets. Offsets on typed pointers wider than a byte use `ptr_add` so the displacement is in elements. A subtraction of two addresses produces a number.

The raw interfaces have different obligations. `ptr_to_i64(p)` exposes an address. `ptr_cast(i64, n)` constructs a pointer to a word. `ptr_cast(Vec<bytes>, n)` expects the address of a live vector with that layout. An untyped ABI handle, a cast or a foreign routine can supply bad storage. The transfer theorem excludes those operations.

## What remains in the image

The [signature API](../../lib/compiler/ir.ultra) looks up a function and a parameter position in the current image. The ABI kind and existing flags recover distinctions such as signed and unsigned words, booleans, defaulted numbers, array elements and pointer nullability. An erased generic argument loses its original signedness. A consumer can still use its representation, subject to its own preconditions. A generated slot without a source type remains raw.

A lookup can fail. A downstream consumer that requires an exact declaration must reject missing, inconsistent or weaker evidence. For example, a defaulted word has 64 bits. It cannot certify a source annotation of `i64`. [LiveMetadata](../Ultra/Semantics/LiveMetadata.lean) proves the projection criterion, recovery of a packed signature and the effect of publishing, rejecting and rolling back a modeled generation. The model assumes correct encoding and isolation during staging. A native callback that mutates unrelated external state falls outside it.

The range pass illustrates why a type alone has limits. A signed byte arriving in a machine register may still need normalization. Once the actual operand has a verified interval within the destination bounds, a final left shift followed by an arithmetic right shift can return the original word. [Narrowing](../Ultra/Semantics/Narrowing.lean) proves this identity on 64-bit vectors. The first positive value outside the signed byte range, 128, is a counterexample without the interval. Recognizing the instruction sequence, validating the range and relocating branches are separate implementation obligations.

## What is proved about execution

[CheckedCore](../Ultra/Semantics/CheckedCore.lean) accepts untrusted function tables with local slots, direct recursive calls, explicit continuations, branching, wrapping arithmetic, signed division, allocation, loads and stores. A reference denotes a cell containing a word. Allocation appends a cell. The checker visits all bodies and both arms before execution.

[CheckedCoreSafety](../Ultra/Semantics/CheckedCoreSafety.lean) relates local values and suspended callers to their expected types. A new allocation keeps references in older frames valid because the heap only grows. A call checks the argument list against the selected signature, then pushes the caller's return obligation. A return supplies a value of that type.

For every accepted program and every step budget, the machine produces a typed result, reports division by zero at a reachable division, or makes the allowed number of transitions. It cannot get stuck on an ill-typed operand or missing cell. A self-call can consume every finite budget. This is a safety result, with no termination claim.

## How the implementations meet

[CheckedCoreWire](../Ultra/Semantics/CheckedCoreWire.lean) proves exact decoding and applies the execution theorem to accepted word streams. The [Ultra verifier](../../lib/compiler/checkedcore.ultra) checks the same format independently. The ordinary front end uses its transfer predicate for resolved number checks. The full verifier is available on demand.

The [projection](../../lib/compiler/checked_bridge.ultra) takes one lowered, pure function with exact signed word parameters and result. It accepts constants, copies, addition, subtraction and a final return. Each assignment records a new immutable binding after reading its operands. A later write to the same slot cannot change an earlier copy. Unsupported operations, absent evidence and reads before a definition stop projection.

[CheckedBridge](../Ultra/Semantics/CheckedBridge.lean) proves this translation correct for the resolved instruction shapes. The induction relates each mutable slot to the latest immutable binding for that slot. The theorem `run_lowered` proves that successful projection yields a program accepted by the checker and that execution returns the same 64-bit word, including on overflow. The program needs one step per assignment, one for the entry call and two for returns. For representable encodings, `wire_run` proves that the word count covers this budget. An uninitialized read forces projection to fail.

The [conformance harness](../conformance/CheckedBridge.lean) compares concrete executions in the native binary, production IR interpreter and Lean. The other harnesses compare [source diagnostics](../conformance/Boundary.lean) and [admission of encoded programs](../conformance/CheckedCore.lean). Run all four checks using the [instructions in the proof index](../README.md#compare-the-implementation).

Agreement on a finite corpus leaves an open proof obligation. The production parser, full type elaboration, closure of every optimization under these invariants and native code generation still need simulations. The core heap omits deallocation, foreign memory and concurrency. These assumptions limit which safety claims apply to running Ultra programs.
