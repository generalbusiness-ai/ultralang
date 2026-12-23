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
io pair (x, y) # @effects(pure)
  a = weight x y
  b = weight x y
  return a + b
end
```

If `weight` computes a quantity entirely from its arguments, the second
call can read the first result. If a live edit makes `weight` increment a
counter, the compiler rejects the edit until both contracts permit the write.
With those declarations, both calls must run.

## Required contracts

Every `fn`, `io`, `tx` and `fiber` in the merged source must declare its
effects on the header. This includes imported helpers, unused functions and
generated code. A `test` block has no callable source signature. The compiler
still checks every function it calls. Local variables need no effect syntax.
The compiler never fills in a missing declaration.

```ultra
io midpoint (a, b) # @effects(pure)
  return (a + b) >> 1

io first_byte (p) # @effects(read)
  return ptr_read_u8 p 0
```

Use `ultrac effects examples/ultrac --lib-dir lib` to print the declared bound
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

The checker walks lowered instructions once before inlining. For a direct
call it compares the callee's written effects with the caller's written
effects. Each caller must allow every declared effect of every callee, even
inside recursive groups. The check also covers direct operations in dead
branches. Unknown operations and worker launches require all six effects.
No pass infers contracts from bodies or propagates effects around a call graph.

For example, this program fails even though the body of `sample` returns a constant.

```ultra
io sample () # @effects(io)
  return 7

io caller () # @effects(pure)
  return sample
```

The diagnostic names `caller`, its `pure` declaration and the `io` requirement
of `sample`. A declaration is a permission bound. Extra permissions are legal,
but callers must allow them too and they can prevent optimizations.
Unknown names, duplicate effects, an empty list and mixing `pure` with other
effects are errors. Transactions require `state`. Fiber bodies need frame
access through `read,write` and the dispatcher conservatively allows every
effect. Rejected swaps preserve the active program and rollback history.
Changing a contract is allowed if the whole replacement passes validation.

The self-hosted `ultrac check` also supports legacy state exploration for
models with unsupported external declarations, table syntax or the retired
nonblocking I/O intrinsic. Those results explicitly say
`model-only effects:unchecked`. They require valid declaration headers but
cannot certify executable bodies. Builds, `ultrac effects` and live updates
require a valid compilation. This branch keeps bootstrap compatibility with
a seed that treats header contracts as comments. Use the new compiler for
enforcement.

Only a written, checked `pure` permits scalar call reuse. It cannot establish
termination or safety of invalid raw pointers. Resource exhaustion and
invalid memory access fall outside `trap`. These declarations describe
conservative IR categories and give no ownership, aliasing or thread-safety
guarantee.

[Full compiler measurements](../../bench/effects/EXPLICIT.md) compare main,
the earlier inference experiment and the fully annotated compiler.
[Contract tests](../../tests/compiler/effect_contracts_test.ultra) exercise
recursive calls, imports, malformed and missing declarations, model checking,
live rejection and canonical form.

## Reference-level contract

[IR simplification](../../lib/compiler/ir.ultra) checks the preceding direct
call in the same basic block. The callee, argument versions and saved result
version must still match. It reads input versions before assigning the result
because a destination can alias an input. A qualifying second call becomes a
move, with its private argument instructions removed before compaction.

`__u_defined_scalar_inputs` checks one or two arguments, at most 62 local slots,
defined operands, an explicit list of scalar operations and a return.
Nested direct calls require the same proof. A depth guard limits recursive
inspection to eight levels. Unproven callees, cycles, control flow, memory,
state, probes, dynamic dispatch, division and remainder prevent reuse.
Uncertainty keeps the original call. New opcodes require explicit review.

The structural check cache lasts for one activation. Swapping source reruns
simplification using fresh facts. Rollback restores the previous optimized
program and its register layout while retaining live values by name.
[Compiler tests](../../tests/compiler/call_effects_test.ultra) exercise
changed inputs, overwritten results, joins, indirect effects through helpers,
probes and the counter swap followed by rollback.

## Historical measurements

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
