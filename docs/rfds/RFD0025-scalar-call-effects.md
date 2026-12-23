# RFD0025 - Scalar call effects

- Feature Name: `scalar-call-effects`
- Status: Draft (experiment on `exp/effects`)
- Start Date: `2026-12-23`
- Extends: `RFD0004`

## Summary

Keep this change experimental. The compiler can prove that repeating some
direct scalar calls will return the same value without producing an observable
effect. A deliberately repetitive workload took 46% less time. UltraModel
showed no meaningful end-to-end benefit. The experiment adds no language
annotations, runtime cache, ABI changes or persisted effect metadata.

## Motivation and guide-level model

Suppose an agent generates two calls to a helper larger than the inlining limit.

```ultra
io pair (x, y)
  a = weight x y
  b = weight x y
  return a + b
end
```

If `weight` computes a quantity entirely from its arguments, the second
call can read the first result. If a live edit makes `weight` increment a
counter, both calls must run. The compiler must reconsider the whole proof
even when the caller's text stays the same.

## Reference-level contract

[IR simplification](../../lib/compiler/ir.ultra) checks the preceding direct
call in the same basic block. The callee, argument versions and saved result
version must still match. It reads input versions before assigning the result
because a destination can alias an input. A qualifying second call becomes a
move, with its private argument instructions removed before compaction.

`__u_repeatable` checks one or two arguments, at most 62 local slots,
defined operands, an explicit list of scalar operations and a return.
Nested direct calls require the same proof. A depth guard limits recursive
inspection to eight levels. Unproven callees, cycles, control flow, memory,
state, probes, dynamic dispatch, division and remainder prevent reuse.
Uncertainty keeps the original call. New opcodes require explicit review.

The summary array lasts for one activation. Swapping source reruns
simplification using fresh facts. Rollback restores the previous optimized
program and its register layout while retaining live values by name.
[Compiler tests](../../tests/compiler/call_effects_test.ultra) exercise
changed inputs, overwritten results, joins, indirect effects through helpers,
probes and the counter swap followed by rollback.

## Validation and rollout

The [measurements and workload definitions](../../bench/effects/README.md)
compare `75a9184` with `f49bc9f` on one Apple M1 Ultra. Both include the
same corrections for shifted constants, strength reduction and VM rollback.
Twenty paired observations per render configuration produced identical PNGs.
The 100-pair follow-ups showed median changes of +0.26% for the UltraModel
build and +0.33% for a CLI checkpoint swap. These measurements cannot
establish zero overhead or latency bounds for a running service.

## Drawbacks and alternatives

Doing nothing costs no analysis time. A source-level local binding avoids
duplicate work in a known hot loop with an obvious owner. It also keeps
sharing after a later edit introduces effects. The compiler can recheck its
decision on each activation, at the cost of a per-function fact table and
additional IR inspection. Like [RFD0023](RFD0023-call-local-heap-reclamation.md),
this proof favors declining an optimization when an operation is unknown.
The two proofs establish different properties. Allocating a temporary that
can safely be reclaimed does not establish that a call can be skipped.

## Unresolved questions

Which application spends significant time repeating eligible calls? Before
proposing integration, measure call frequency and time saved in that workload,
check tail latency on more hosts and define how tracing should represent
eliminated calls. A user-facing effect system would need its own proposal.
