# RFD 0076 · What a lowering can assume

## Decision

This records the optimizer contract. Keep a fact next to the operation that establishes it and limit its use to the part of the program where it holds. Recompute facts when code changes. The existing four-word instructions and calling convention suffice. A declared type can guide lowering, but an optimization that depends on a particular value also needs evidence about that value. See [checking the program that runs](RFD0075-checked-programs.md) and [memory contracts](RFD0074-memory-contracts.md).

## What survives lowering

A constructor knows the extent of its object. [The front end](../../lib/compiler/ir.ultra) puts that extent in the spare final word of the size argument to a typed allocation. The argument remains a single word at runtime. The hint contributes nothing to the structural hash. A raw allocation of the same size carries no such evidence.

[Local replacement](../../tests/compiler/small_returns_test.ultra) checks the size against the actual constant and argument, requires a single definition and entry, and accounts for every use. It can replace an object of one to eight whole words with local slots. A read needs a previous store to that offset in the initial straight-line block. At most one direct naming copy can follow the allocation. A returned address, a call using it, a partial initialization with a possible read of a zero field or an unrecognized use keeps the allocation. A program using a custom allocator can observe allocation calls, so the pass skips the program when it sees `alloc_set`. Limits on function and local counts bound the work. Existing pair returns still run first.

A signed conversion survives as two shifts. [ARM64 emission](../../lib/compiler/arm64.ultra) can select one sign extension when the left shift and arithmetic right shift use the same proven constant, the intermediate has one definition and one use, and no branch can enter between them. Other targets can execute the original operations. [Tests](../../tests/compiler/sign_extension_test.ultra) cover unequal counts, a shared intermediate and signed boundaries. This rule works for raw inputs too. Dropping the conversion altogether would require a range proof.

## When a fact expires

* **Field reads.** [Local common subexpression elimination](../../lib/compiler/range.ultra) treats the field offset as an immediate. A store preserves a previous read only on the same version of the base at a disjoint, aligned word offset. Two different pointers could designate overlapping storage. Calls, unknown writes and block boundaries end reuse. [Tests](../../tests/compiler/field_alias_test.ultra) include a second pointer displaced by exactly one word.
* **Array views.** [Stack promotion](../../lib/compiler/reclaim.ultra) can reuse a loop allocation when every old view is overwritten before use. Track copies and offsets, reject parameter aliases, and require a straight-line reconstruction before a branch, call or other operation. Ordinary escape and stack limits still apply. [Eliding zero initialization](../../lib/compiler/memory.ultra) requires a separate overwrite proof. Reading through the original slot before writing through its copy defeats that proof. See the [array regressions](../../tests/compiler/stack_array_test.ultra).
* **Collection lengths.** For a positive integer bounded by a collection's length, division by at least two produces a nonnegative index strictly below that length. A right shift by a nonzero effective count has the same property. The proof stays attached to the same live handle and collection kind. Empty input, a possible unit divisor, a zero shift, an unrelated handle or a possible shrink still need a check. [Partition tests](../../tests/compiler/range_partition_test.ultra) exercise the range verifier on both paths.

## Costs and alternatives

Retaining types for every temporary would require tracking replacements, merges and live generations. A smaller experiment cached the most recent width-extended load and avoided an immediate second conversion. It reduced some instruction counts but added no repeatable runtime gain on top of instruction selection. Keeping just the ARM64 rule also avoids a second source of width evidence. The remaining conservative limits miss optimizations across calls and joins. Extending them requires a proof about those paths.

Use the [focused workloads](../../bench/typed/README.md) to separate changes to generated programs from changes to compiler cost. A speedup on a loop does not predict a faster self-build. Require the bootstrap fixed point, negative cases and full primary CI. The tests exercise these implementations. They do not establish a general machine-code correctness theorem.
