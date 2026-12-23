# RFD0025 - Scalar call effects

- Feature Name: `scalar-call-effects`
- Status: Draft (experiment on `exp/effects`)
- Start Date: `2026-12-23`
- Extends: `RFD0004`

## Summary

Keep this change experimental. The compiler can prove that repeating some
direct scalar calls will return the same value without producing an observable
effect. A deliberately repetitive workload took 46% less time. UltraModel
showed no meaningful end-to-end benefit. The follow-up checks effect declarations across the compiler itself.
No runtime result cache or calling convention change is needed.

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

## Checked bounds throughout the compiler

The first prototype inferred repeatability on demand. The second adds
explicit, checked upper bounds to all 574 function headers in the compiler
modules and the standalone compiler entry point. Helpers imported from the
standard library contribute their inferred effects even without declarations.

```ultra
io midpoint (a, b) # @effects(pure)
  return (a + b) >> 1

io first_byte (p) # @effects(read)
  return ptr_read_u8 p 0
```

Use `ultrac effects examples/ultrac --lib-dir lib` to print the actual bound
of each resolved function. The bootstrap-compatible syntax reserves the
first header comment when it starts with `@effect`. Both `#` and `//` work.
Previous compiler versions treat the declarations as comments. Use a compiler
that implements this check when relying on a bound. Canonical output
normalizes the order of effects and includes the declared bound.

| Effect | What the checker counts |
| --- | --- |
| `pure` | No tracked effects. This word must stand alone. |
| `read` | Reading storage or obtaining a pointer into existing storage |
| `write` | Changing existing storage, including mutating collection operations |
| `alloc` | Acquiring new storage or growing a collection |
| `io` | External effects including I/O, time, probes and synchronization |
| `state` | Access to live registers |
| `trap` | Explicit checks, exit, integer division and remainder |

The checker scans lowered instructions before inlining. Each function starts
with its own effects. A reverse call graph propagates new bits to callers
until no mask changes, including inside recursive groups. Each function can
gain at most six bits. Unrecognized operations and worker launches receive all
six. Bounds can overstate a function's effects. A missing bit rejects the
program and identifies the offending function, its declared bound and its
inferred bound. A rejected swap leaves the current program and history intact.
The incoming source defines the new bounds. The checker does not impose an old
bound on a replacement that intentionally changes or drops its declaration.

Programs without declarations skip the whole-graph pass unless a report is
requested. For checked programs a nonzero inferred mask vetoes call reuse.
A zero mask still requires the original repeatability proof. In particular
`pure` does not establish termination or safety of invalid raw pointers.
Resource exhaustion and invalid memory access fall outside `trap`. These
declarations describe the compiler's conservative IR categories. They provide
no ownership, aliasing or thread-safety guarantee.

[Self-build measurements](../../bench/effects/SELF.md) separate the original
inference experiment, compiler source growth and the cost of enabling
declarations. [Contract regressions](../../tests/compiler/effect_contracts_test.ultra)
cover recursive propagation, imported calls, live rejection and canonical form.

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
eliminated calls. A stable surface syntax and rules for changing public effect bounds
across program versions remain open.
