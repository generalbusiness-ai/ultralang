# RFD 0072 · Executable language semantics

## Decision

Keep a reference semantics and its proofs under [formal/](../../formal/). Start at resolved expressions, direct calls, transactions and scalar checkpoints. The proofs are written in Lean 4 and have no dependency on the Ultra compiler. The compiler, bootstrap and shipped programs have no dependency on Lean.

When a language rule changes, update the relevant definitions, recheck the theorems and compare the same observations against native Ultra. Cite the rule, state the assumptions and include a case that must fail. A disagreement may expose a compiler error, an ambiguous contract or a modeling error. Reproduce it before deciding which to change. Keep the reproducer and resolution in the issue tracker.

## What a theorem covers

For a resolved expression the model judges typing and evaluation independently. The scalar theorem proves that typing implies a fitting result under a fitting environment. The constructor rule connects a checked payload to that environment. The effects model takes a graph of direct calls and the requirements of primitive operations as input. It proves permission containment along arbitrary finite call paths. Translating source to these inputs remains a separate obligation.

A transaction may reject without changing state or commit a successor. A region is safe to resume when its states satisfy the invariants and every commit stays inside and satisfies the step invariants. A finite certificate also needs proof that the action list includes every possible commit. This obligation prevents an omitted parameter from turning a partial search into a proof.

The [checkpoint contract](RFD0013-native-cli-contract.md#explicit-checkpoint-live-namespace) checks invariants on the migrated store. The stronger condition for continued execution is modeled separately. The [live update paper](../../formal/papers/02-live-updates.md) gives an example where they differ. This decision changes no accepted Ultra program or checkpoint format.

## Trust and tests

The proof build uses a pinned Lean version and no third-party proof packages. The audit checks imports and transitive axiom dependencies. The native comparison runs separately after the normal bootstrap, against the checkout's actual transactions and CLI. Agreement on those observations provides evidence for the translation. A theorem about an executable model alone cannot establish compiler correctness.

A new formal module must be imported by the package root. Give a theorem a reusable statement with its assumptions visible. An executable example establishes one instance. A proof by induction or a checked finite certificate can cover arbitrary finite histories. Keep each result at its actual scope, including the limits of any abstraction for machine words, allocation or errors.

## Alternatives and cost

Executable regression tests alone are cheaper and remain essential for target-specific behavior. They leave arbitrarily long sequences open. Starting with a full proof of the lowering pipeline would postpone useful checks on existing language rules. Small fragments let us test the assumptions between layers first. They create an ongoing risk of drift, so each paper links its proof obligations to code and the native comparisons run in CI.
