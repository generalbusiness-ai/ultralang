# Ultra language semantics

This directory contains executable definitions and Lean 4 proofs about selected parts of Ultra. The first two questions are whether a well-typed match can miss every arm and whether a safe checkpoint can become unsafe on the next transaction. Both led to native reproducers.

Read [Scalar safety and direct calls](papers/01-scalar-safety.md), [When is a migrated checkpoint safe to resume?](papers/02-live-updates.md) and [What can the compiler preserve through lowering?](papers/03-checked-core.md). The project contract is [RFD 0072](../docs/rfds/RFD0072-executable-semantics.md).

## Check the proofs

Install [Elan](https://github.com/leanprover/elan) and run this from the repository root.

```sh
bash formal/check.sh
```

[lean-toolchain](lean-toolchain) pins Lean. Lake builds [Ultra.lean](Ultra.lean) with warnings treated as errors. [Audit.lean](Audit.lean) checks that the root imports every model file under `Ultra/` and audits the declarations, including private helpers. The only permitted axioms are `propext`, `Classical.choice` and `Quot.sound`. An unfinished proof, a user axiom or reliance on native evaluation as proof fails the audit. The script also runs `leanchecker` over the Ultra library. Ordinary execution of the reference definitions for tests is separate from proving theorems.

## Map of results

All names below are in `Ultra.Semantics`. Start with the theorem statements. The definitions above them give the precise input language.

| Module | A result to inspect | Boundary |
| --- | --- | --- |
| [NumberBoundary](Ultra/Semantics/NumberBoundary.lean) | `no_implicit_address`, `no_implicit_reference` | Finite paths through typed transfers |
| [Address](Ultra/Semantics/Address.lean) | `run_keeps`, `after_zero`, `nonbyte_offsets_rejected` | Address views and nullability through primitive operations |
| [CheckedCoreSafety](Ultra/Semantics/CheckedCoreSafety.lean) | `progress`, `preservation`, `run_sound` | Resolved functions, calls, wrapping words and a growing heap of cells |
| [CheckedCoreWire](Ultra/Semantics/CheckedCoreWire.lean) | `decode_iff`, `verify_iff`, `verified_run` | Exact input consumption and safety after verification |
| [CheckedBridge](Ultra/Semantics/CheckedBridge.lean) | `run_lowered`, `wire_run`, `uninitialized_rejected` | Straight-line word assignments, checked execution and the wire fuel budget |
| [LiveMetadata](Ultra/Semantics/LiveMetadata.lean) | `packed_recover`, `rejected_activation`, `published_rollback` | Signature projection and immutable generation changes |
| [Narrowing](Ultra/Semantics/Narrowing.lean) | `return_original` | Eliminating a signed extension under a proven interval |
| [Scalar](Ultra/Semantics/Scalar.lean) | `sound`, `match_covered`, `case_roundtrip_iff` | Resolved expressions with wrapping 64-bit addition, bindings, conditionals and payload-free enums, including sparse discriminants |
| [Resolution](Ultra/Semantics/Resolution.lean) | `local_first`, `imported_iff` | Resolution under module visibility and shadowing |
| [Compatibility](Ultra/Semantics/Compatibility.lean) | `merge_sound`, `merge_principal`, `constantFits_iff`, `Operand.order_independent` | Resolved generic arguments, signed and unsigned constant widths |
| [GenericADT](Ultra/Semantics/GenericADT.lean) | `constructor_sound`, `select_sound` | Arbitrary arity, flat patterns, total guards |
| [Contracts](Ultra/Semantics/Contracts.lean) | `caller_valid`, `renumber` | Declared memory rights and effect bounds across edits |
| [Primitive](Ultra/Semantics/Primitive.lean) | `caller_access`, `alias_reads_owner` | Consistency of effect masks, loan access and alias flags |
| [RegisterDomain](Ultra/Semantics/RegisterDomain.lean) | `accepts_iff`, `declared_case` | Fieldwise checkpoint admission for intervals and sparse enum cases |
| [Resume](Ultra/Semantics/Resume.lean) | `verified_safe`, `accepted_safe`, `no_commit_iff`, `observed_growth`, `retry_status` | Finite worklist from an explicit start given complete action coverage |
| [Packing](Ultra/Semantics/Packing.lean) | `width_64_iff`, `roundtrip`, `distinct` | Signed register encoding, including spans that overflow signed subtraction |
| [TypeArguments](Ultra/Semantics/TypeArguments.lean) | `private_preserves_split`, `local_comparisons_shift` | Nested type arguments with private names and adjacent closing brackets |
| [Property](Ultra/Semantics/Property.lean) | `verified_all`, `first_failure`, `incomplete_bound` | Enumeration of finite intervals, first counterexamples and budgets for total predicates |
| [Ownership](Ultra/Semantics/Ownership.lean) | `move_safe`, `view_safe`, `linear_exactly_once` | Loan certificates under a supplied graph, read/write sets and conservative aliases |
| [PairReturns](Ultra/Semantics/PairReturns.lean) | `preserves`, `address_visible` | Replacement of nonescaping tag and payload reads with fresh locals after production |
| [Payload](Ultra/Semantics/Payload.lean) | `bind_sound`, `Issue177.missing_arm` | Constructor payloads transferred into a pattern binding |
| [Effects](Ultra/Semantics/Effects.lean) | `check_iff`, `path_safe`, `narrow_replacement` | Explicit effect bounds, nominal slots, direct calls, recursion and replacement under fixed identities |
| [Transition](Ultra/Semantics/Transition.lean) | `Machine.verified`, `Machine.resume`, `Machine.reject_unchanged` | Guarded atomic transitions, state and step invariants, finite certificates and arbitrary finite executions |
| [Live](Ultra/Semantics/Live.lean) | `swap_safe`, `swap_preserves`, `rollback_after_swap` | Decoded scalar checkpoints, complete invariant checks, migration by name and bounded rollback |
| [Continuation](Ultra/Semantics/Continuation.lean) | `continue_after_swap`, `Examples.rejects_seven` | Proposed sufficient condition for safe resumption after migration |
| [Stock](Ultra/Semantics/Stock.lean) | `never_oversold`, `reachable_iff` | Every sequence of FILL and SELL from `ultra spec`, including arbitrary integer requests |
| [Redis](Ultra/Semantics/Redis.lean) | `closed`, `resume_safe`, `reachable_iff` | Exact reachable set for the [five lifecycle registers](../examples/ultraredis/schema.ultra), including all ten invariants and three step invariants |

For example, `Machine.verified` accepts a finite region and a list of actions. It checks the states and every outgoing edge. The user of the theorem also proves that the list covers every action that can commit. In Stock, requests outside 1 through 3 always reject. The 21-state certificate covers every reachable pair, even for unbounded input lists.

In UltraRedis, induction proves that the register predicate is closed. A converse proof constructs a trace to every admissible tuple. There are two serving modes with 257 possible connection counts each, plus one initial state, one loading state and five stopped states. This count concerns full register tuples. The native checker now visits these 521 tuples in one graph because the schema includes step invariants. State-only models can still use several projections.

## Compare the implementation

After the [native macOS ARM64 proof](../tools/ultraboot/ci/README.md#local-macos-arm64), point `PROOF` at the fresh proof directory and run the following from the repository root. Choose a new, absolute output path outside the checkout.

```sh
export ULTRA="$PROOF/current-s3/native-cli/ultra-S3"
export ULTRA_ULTRAC="$PROOF/bootstrap/stages/S3"
bash formal/conformance/check.sh "$PROOF/../semantics"
bash formal/conformance/boundary.sh "$PROOF/../boundary"
bash formal/conformance/checkedcore.sh "$PROOF/../checkedcore"
bash formal/conformance/bridge.sh "$PROOF/../bridge"
```

The script uses the repository's [macOS sandbox](../bench/macos.sh). [Oracle.lean](conformance/Oracle.lean) runs the same definitions used in the proofs. The native side tests the actual Redis schema and the stock example extracted from the CLI. Each attempt starts from a freshly seeded tuple. The comparison includes the return status and the full register file, even for rejected calls.

* Redis covers all 8,224 tuples in the declared register ranges, including unreachable inputs, and all nine actions.
* Stock covers all 21 reachable tuples with six FILL arguments and SELL.
* The direct-call matrix crosses nine caller clauses with nine callee clauses. Two distinct user effects test nominal separation.
* Small compiled cases exercise both directions of enum conversion, the payload of an `Option`, distinct discriminants and an actual ULIV rejection, accepted migration and rollback. Rejection and rollback compare checkpoint bytes as well.
* 515 caller observations exercise two-word results. Another 231 cases compare finite-domain outcomes and the first failing input with the native library.
* The signed boundary case forces an unsafe continuation from the minimum signed integer. The test checks rejection and compares the original checkpoint bytes.

The comparison retains its raw files in the requested directory. It tests concrete observations. It does not establish parsing, code generation or runtime equivalence for arbitrary programs. The comparison also checks 317 builtin ID positions, including gaps, and replays module shadowing and the safe and unsafe checkpoint successors. The historical counterexamples [#176](https://github.com/leostera/ultralang/issues/176), [#177](https://github.com/leostera/ultralang/issues/177) and [#178](https://github.com/leostera/ultralang/issues/178) have executable regression cases. Their Lean witnesses remain useful after native fixes.

## Next proof obligations

1. Connect the source language to these fragments through name resolution, elaboration and explicit typing rules for calls, functions, polymorphism, containers and pattern compilation.
2. Derive transactions from commands. Prove agreement of expressions, guards, register writes and checked helper calls with the transition system. Check certificates emitted by the native model checker and account for incomplete exploration.
3. Specify heap objects, pointers, failure, resource ownership, fibers, scheduling and observable I/O. Give concurrency and liveness claims explicit fairness assumptions.
4. Relate decoded checkpoint transitions to serialization and execution. Treat code replacement, schema migration and file persistence as distinct operations.
5. Prove simulations between typed source, IR transformations, target code and their observable behavior. Extend the pair-consumer proof to producer lowering, dominance checks and one backend.

These are open obligations. Ultra programs and the toolchain continue to build without Lean.
