# RFD 0075 · Checking the program that runs

## Decision

Share declaration lookup, constructor evidence and primitive contracts at the points where each fact becomes known. Keep a separate executable specification in [Lean](../../formal/README.md). Check continued safety of a scalar live update from the tuple the driver will actually install.

## A name has one meaning

A module can declare its own `LIMIT`. A helper in another module sees the declaration at its definition site, even when called in a transaction in the first module. A global dictionary indexed by spelling alone let [the checker prove a false invariant](https://github.com/leostera/ultralang/issues/180). Both consumers now use [the symbol index](../../lib/std/symbols.ultra). The compiler and the model still have different expression evaluators. Unifying the entire parser or executable IR would require an account of model operations and bounded evaluation first.

Live replacement must compare the right declarations too. A loader can renumber modules and the compiler can prefix executable names. Keep the original spelling and loader path across activation and rollback. Look up that path in the candidate and use its local symbol table. A moved or missing declaration cannot satisfy a retained memory obligation. Renaming files that carry such obligations may require a fresh start.

## Checking a value

An absent constructor argument can acquire a type from context. An existing payload fixes its type, including a known integer width. A join of two immutable applications recursively joins their evidence. Mutable storage requires the same element type. A constant assigned directly to a narrow payload must fit, including through a short constructor spelling. The [compatibility model](../../formal/Ultra/Semantics/Compatibility.lean) states the order law and its scope. This leaves legacy raw handle boundaries in the compiler.

A constructor carries a signature with one entry per field. [GenericADT](../../formal/Ultra/Semantics/GenericADT.lean) proves the typing of bindings and selection for covered flat arms. The [scalar payload proof](../../formal/Ultra/Semantics/Payload.lean) applies it to Option and Result. The native compiler continues to reject nested patterns that it cannot lower.

## Checking a replacement

An unchanged caller can reuse a valid interface proof when a replacement narrows the effect bound and preserves the memory contract. Argument rights and the source of a returned view are positional. Growth permissions and heap and stack limits may shrink. A promised region cannot be lost. Whole-program compilation rechecks caller effects, so it can admit a wider declaration where every caller permits it. The [formal substitution result](../../formal/Ultra/Semantics/Contracts.lean) assumes stable effect identities.

[Primitive descriptions](../../lib/compiler/primitives.ultra) group effects, memory access by argument, result aliases and the form of a literal charge. Borrowing requires explicit access. A missing classification grants no loan. The conformance check compares all encoded positions with the Lean decoder and checks that effective permissions cover the access. Proving that the underlying operations obey the classification is a further obligation.

## Checking a checkpoint

Suppose the new initial score is 0 and the only action changes 7 to 8. An invariant limiting the score to 7 holds at 0 and at 7. Installing 7 enables a violation. Requiring reachability from 0 would also reject 6, which is safe.

`checker_verify_from` takes register values in declaration order. The live driver checks all reachable scalar tuples and successful transitions including self-loops. It publishes only a `Verified` result. A `Counterexample` contains evidence in the checker's violation and trace buffers. `Incomplete` includes exhausted search budgets and unsupported evaluation. `Invalid` includes a malformed start. The older `checker_run` interface remains available, with its separate exhaustiveness flag.

For ordinary checks, property slicing reduces work. A new root invalidates assumptions about the declared initial state, so live checking uses whole tuples. Exhaustive exploration may be more expensive and can refuse a safe update when a limit is reached. A previously verified closed region could amortize repeated checks if it were tied to the exact transition semantics and action domains. The current driver rechecks instead. See [the live contract](RFD0013-native-cli-contract.md) and [the worklist proof](../../formal/Ultra/Semantics/Resume.lean).
