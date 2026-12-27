# When is a migrated checkpoint safe to resume?

A live update can preserve every register, satisfy every state invariant at commit, and still let the next transaction violate an invariant. The missing fact is which states the checker explored. A proof from the new program's initial state applies to a migrated state only if the proof covers that state too.

## One register, one step

[Issue 176](https://github.com/leostera/ultralang/issues/176) records this native reproduction at `ffc7bcd9`. The old program in `old.ultra` starts with seven points.

```ultra
reg score 0..10 7
inv within score <= 10
```

The replacement in `next.ultra` starts at zero and allows a single move from seven to eight.

```ultra
reg score 0..10 0
tx STEP () effects(state)
  guard score == 7
  score = 8
end
inv within score <= 7
```

Run these commands in a fresh directory with the two files.

```sh
ultra check next.ultra
ultra live init trial.uliv old.ultra
ultra live swap trial.uliv next.ultra
ultra live inspect trial.uliv
sed '1s/10 0/10 7/' next.ultra >resumed.ultra
ultra check resumed.ultra
```

The first check exhausts one reachable state. At zero the guard always fails. At the original revision the swap preserved seven, which passed the tighter invariant. Inspection showed epoch 1. The current CLI rejects the swap with `unsafe continuation (within)`. Inspection still shows epoch 0 and the file is unchanged. The final check independently reproduces the trace `init -> STEP`. Eight fits the register's range but violates `within`. Replacing the initializer reproduces the migrated starting point for the checker. The checkpoint commands themselves never run `STEP`.

[Migration.migration_gap](../Ultra/Semantics/Transition.lean#L114) proves all three facts together. The replacement is safe from zero, its invariant holds at seven, and it is unsafe from seven. The same example would pass strict range compatibility because the bounds never changed.

## What migration guarantees

[RFD 0013](../../docs/rfds/RFD0013-native-cli-contract.md#explicit-checkpoint-live-namespace) describes the scalar checkpoint contract. The [migration check](../../lib/cli/live_migration.ultra) matches registers by name. Existing values must fit their new bounds. New names take their declared defaults. The evaluator must return a complete, successful check on the resulting store.

In [Live.lean](../Ultra/Semantics/Live.lean), `swap_preserves` proves that existing names keep their values. `swap_safe` proves that the new values fit their declarations and that the supplied checker accepted the migrated store. `rejected_unchanged` covers failed swaps. With positive history capacity, `rollback_after_swap` restores the previous active snapshot. If the history was full, its oldest entry was evicted. `rollback_exact` proves equality of the entire host when there was room.

The [store-level witness](../Ultra/Semantics/Live.lean#L217) also inserts a new register before `score`, initializes it to three and narrows the score range to `0..9`. Ordinary migration keeps seven by name. Strict widening rejects this variant. The same successor violates the invariant in ordinary mode.

These proofs concern decoded scalar stores and in-memory decisions. Invariant evaluation is a parameter of the model. Correspondence with the native evaluator, file integrity and crash recovery require separate arguments.

## A sufficient condition for continued execution

Let **m** be the migrated state. Find a region **R** of states under the replacement program with these properties.

1. **m** belongs to **R**.
2. Every state in **R** satisfies the state invariants.
3. Every successful transaction from **R** stays in **R** and satisfies the step invariants relating its old and new states.

By induction on execution length, every state visited from **m** stays in **R**. [Machine.resume](../Ultra/Semantics/Transition.lean#L51) formalizes this argument. For a finite region, [Machine.verified](../Ultra/Semantics/Transition.lean#L83) derives properties 2 and 3 from a successful certificate check plus a proof that the action list covers every possible commit, including all relevant parameter values.

The replacement's original region `{0}` excludes seven. Any closed region containing seven must contain eight, so none can meet property 2. By contrast, migrating six would be safe even though six is unreachable from zero. The singleton `{6}` suffices.

The native CLI establishes a fresh region from **m** before commit. Reusing a previous certificate would require binding its region to this exact model, action domain and set of obligations.

## Connecting the two proofs

[Continuation.lean](../Ultra/Semantics/Continuation.lean) gives an executable policy for this example. `restrictTo` keeps the candidate's existing checks and also requires successful decoding into a certified region. `continue_after_swap` composes the commit theorem with the closure theorem. Every accepted checkpoint decodes to a state from which the new machine is safe. The instance with region `{0, 6}` accepts six and rejects seven. This policy assumes a trusted region. The next argument constructs the region by exploring successors.

[Resume.lean](../Ultra/Semantics/Resume.lean) defines a worklist starting at the decoded tuple. Every visited state satisfies its invariant. Each committing action from it has an approved edge to a visited or pending state. Checking edges before deduplication catches violations on self-loops. Once the queue empties, the visited set is closed. `verified_safe` requires that the action list covers every committing action. `accepted_safe` applies this result to the tuple installed by the swap. `incomplete_unchanged` rules out a commit when the action enumeration is incomplete.

## Native admission

The [checker](../../lib/std/checker.ultra) exposes `checker_verify` for ordinary verification and `checker_verify_from` for a full register vector in declaration order. Both return `CheckerVerdict`. Only `Verified` permits checkpoint admission. `Counterexample` retains the trace, `Incomplete` covers truncated exploration or unfinished evaluation, and `Invalid` covers malformed models or starts. The numeric `checker_run` interface remains for compatibility.

Ordinary verification can project each property onto its relevant registers and skip stuttering in that projection. Live admission checks all commits on the complete scalar tuple, including self-loops. A schema can therefore pass an ordinary check and fail live admission. The live commands use the existing bound of 4,096 states, the default limit of six values per parameter and a ceiling of 256 argument combinations per transaction. Exceeding coverage rejects the operation before any write. This stronger check can cost more than verifying one projected invariant.

The Lean worklist counts state expansions. The native implementation bounds stored states, detects some violations before enqueuing their targets and also evaluates goals and liveness. The proof concerns safety under complete enumeration. Agreement of the evaluators and the native state encodings remains a separate obligation.

[UltraRedis](../Ultra/Semantics/Redis.lean) illustrates the special case where a point check suffices. Its lifecycle predicate includes register domains and all ten state invariants. The theorem `closed` proves that every committed transaction preserves that predicate and all three step invariants. Moreover `reachable_iff` proves that every tuple satisfying the predicate has a trace from startup. These results concern the five lifecycle registers. A server also has sockets, buffered commands and a database, all outside that model.
