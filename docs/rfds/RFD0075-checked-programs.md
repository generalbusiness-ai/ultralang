# RFD 0075 · Checking the program that runs

## Decision

Share declaration lookup, constructor evidence and primitive contracts at the points where each fact becomes known. Keep a separate executable specification in [Lean](../../formal/README.md). Check continued safety of a scalar live update from the tuple the driver will actually install.

## A name has one meaning

A module can declare its own `LIMIT`. A helper in another module sees the declaration at its definition site, even when called in a transaction in the first module. A global dictionary indexed by spelling alone let [the checker prove a false invariant](https://github.com/leostera/ultralang/issues/180). Both consumers now use [the symbol index](../../lib/std/symbols.ultra). The compiler and the model still have different expression evaluators. Unifying the entire parser or executable IR would require an account of model operations and bounded evaluation first.

Live replacement must compare the right declarations too. A loader can renumber modules and the compiler can prefix executable names. Keep the original spelling and loader path across activation and rollback. Registration checks that positive module IDs and paths correspond one to one, so a swap can reuse the symbol index. Look up that path in the candidate and use its local symbol table. A moved or missing declaration cannot satisfy a retained memory obligation. Renaming files that carry such obligations may require a fresh start.

## Checking a value

An absent constructor argument can acquire a type from context. An existing payload fixes its type, including a known integer width. A join of two immutable applications recursively joins their evidence. Mutable storage requires the same element type. A constant assigned directly to a narrow payload must fit, including through a short constructor spelling. The [compatibility model](../../formal/Ultra/Semantics/Compatibility.lean) states the order law and its scope. At field and collection writes, preserve the width of typed locals. A parameter or result without an annotation has a numeric calling convention. Check an argument against the signature even if the callee only forwards it. A copy of a narrow integer still has numeric evidence. Inline and multiline branches must satisfy their declared destination.

The [number boundary](../../formal/Ultra/Semantics/NumberBoundary.lean) distinguishes a literal zero at an allowed destination from a variable whose current value happens to be zero. An integer cannot be indexed. Take a byte view explicitly or use `ptr_add` to offset a wider element. The [address model](../../formal/Ultra/Semantics/Address.lean) tracks the view through operations and joins. Casts, raw ABI storage and the lifetime of an address remain the caller's responsibility. See [the checked core](../../formal/papers/03-checked-core.md) for the exact proof boundary.

A constructor carries a signature with one entry per field. [GenericADT](../../formal/Ultra/Semantics/GenericADT.lean) proves the typing of bindings and selection for covered flat arms. The [scalar payload proof](../../formal/Ultra/Semantics/Payload.lean) applies it to Option and Result. The native compiler continues to reject nested patterns that it cannot lower.

## Checking a replacement

An unchanged caller can reuse a valid interface proof when a replacement narrows the effect bound and preserves the memory contract. Argument rights and the source of a returned view are positional. Growth permissions and heap and stack limits may shrink. A promised region cannot be lost. Whole-program compilation rechecks caller effects, so it can admit a wider declaration where every caller permits it. The [formal substitution result](../../formal/Ultra/Semantics/Contracts.lean) assumes stable effect identities.

[Primitive descriptions](../../lib/compiler/primitives.ultra) group effects, memory access by argument, result aliases and the form of a literal charge. Borrowing requires explicit access. A missing classification grants no loan. The conformance check compares all encoded positions with the Lean decoder and checks that effective permissions cover the access. Proving that the underlying operations obey the classification is a further obligation.

## Checking a checkpoint

Suppose the new initial score is 0 and the only action changes 7 to 8. An invariant limiting the score to 7 holds at 0 and at 7. Installing 7 enables a violation. Requiring reachability from 0 would also reject 6, which is safe.

`checker_verify_from` takes register values in declaration order. The live driver checks all reachable scalar tuples and successful transitions including self-loops. It publishes only a `Verified` result. A `Counterexample` contains evidence in the checker's violation and trace buffers. `Incomplete` includes exhausted search budgets and unsupported evaluation. `Invalid` includes a malformed start. The older `checker_run` interface remains available, with its separate exhaustiveness flag.

For ordinary models with only state invariants, property slicing reduces work. An action that leaves a state unchanged can still violate a step invariant. With any step invariant, the checker uses one graph of complete tuples and checks every committed action before discarding duplicate destinations. A new root invalidates assumptions about the declared initial state, so live checking uses whole tuples. Exhaustive exploration may be more expensive and can refuse a safe update when a limit is reached. A previously verified closed region could amortize repeated checks if it were tied to the exact transition semantics and action domains. The current driver rechecks instead. See [the live contract](RFD0013-native-cli-contract.md) and [the worklist proof](../../formal/Ultra/Semantics/Resume.lean).

A migrated enum field must name a [declared case](../../formal/Ultra/Semantics/RegisterDomain.lean). The interval between two tags can contain invalid values. A missing transition establishes deadlock only with complete coverage. A search budget of eight never makes a queue of capacity twenty full. A write that would require a ninth slot stops that branch and marks the run incomplete. An exhausted helper leaves the parsed model available for another check.

A visited key must distinguish the states it represents. For example, subtracting the minimum signed integer from zero overflows a signed word. Use the [full register width](../../formal/Ultra/Semantics/Packing.lean) in this case. Truncating an offset can erase a path to a counterexample.

## Checking a pure function

Use [finite intervals](../../bench/finite/README.md) to check a total pure predicate in an ordinary test. Supply an explicit budget. A pair of intervals is traversed in declaration order with the second coordinate varying fastest. [The proof](../../formal/Ultra/Semantics/Property.lean) relates success to every input and failure to the first failing input. A pure annotation alone cannot establish termination. A budget bounds the number of predicate calls, not the time spent inside a call.

## Checking ownership and a lowering

A move must protect the old contents of a slot even if a later read is textually earlier in a loop. Follow control flow until replacement or return. [Ownership](../../formal/Ultra/Semantics/Ownership.lean) proves the safety of certificates given a sound control-flow graph, accesses and alias sets. Establishing those inputs from actual instructions remains open.

For a two-word result, the caller may only read the tag or payload. With a single dominating producer and fresh locals, [PairReturns](../../formal/Ultra/Semantics/PairReturns.lean) proves identical observations for the modeled consumers at every fuel bound. An escaping address falls outside that rule. The proof excludes producer inlining, allocation failure and target code generation.

## Measuring the cost

Build each revision from the pinned seed and check byte equality between compiler stages two and three. Time an offline self-build into a fresh directory with an empty cache each round. For live code, [the compiler workload](../../bench/evolution/compiler.ultra) rejects a new effect, changes a lexical rule and restores the original behavior. Validate the new and restored behavior on each round. If the baseline refuses the valid edit, record it as a failure and use the isolated identity fix as the first comparable revision. Separately measure the [checkpoint workload](../../bench/lab/main.ultra) with the CLI. A compiler swap and a durable state migration have different costs and guarantees.
