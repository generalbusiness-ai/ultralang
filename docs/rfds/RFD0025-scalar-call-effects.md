# RFD0025 - Scalar call effects

- Feature Name: `scalar-call-effects`
- Status: Accepted (first-class `effects(...)` clauses & open `effect <name>` declarations)
- Start Date: `2026-12-23`
- Extends: `RFD0004`

## Summary

Every callable declaration in UltraLang (`fn`, `tx`, `fiber`) carries a
first-class trailing `effects(...)` clause, and programs can introduce new nominal domain effects at
top level with `effect <name>`. The compiler checks every operation and direct
call against declared effects before optimization or live activation. When a
direct scalar callee is declared `effects(pure)`, the simplifier can reuse
repeated scalar calls without a runtime result cache or calling convention
change.

## Motivation and guide-level model

Suppose an agent generates two calls to a helper larger than the inlining limit.

```ultra
fn pair (x, y) effects(pure)
  a = weight x y
  b = weight x y
  return a + b
end
```

If `weight` computes a quantity entirely from its arguments, the second
call can read the first result. If a live edit makes `weight` increment a
counter, the compiler rejects the edit until both contracts permit the write.
With those declarations, both calls must run.

## First-class syntax and required contracts

Every `fn`, `tx`, and `fiber` in the merged source must declare its effects via
a trailing contextual `effects(...)` clause after the parameter list (and
optional `-> ReturnType`). This includes imported helpers, unused functions and generated code. A
`test` block has no callable source signature; the compiler still checks every
function it calls. Local variables need no effect syntax and the compiler never
fills in a missing declaration.

```ebnf
EffectDecl   := "effect" Ident
DeclHeader   := ( "fn" | "tx" | "fiber" ) Ident "(" ParamList? ")"
                ( "->" ReturnType )?
                EffectClause
                Comment?
EffectClause := "effects" "(" EffectSpec ")"
EffectSpec   := "pure"
              | EffectRef ( "," EffectRef )*     (* distinct names *)
EffectRef    := Ident | Ident "." Ident          (* built-in, local, or alias.effect *)
```

```ultra
fn midpoint (a, b) effects(pure)
  return (a + b) >> 1

fn is_ws (c: i64) -> bool effects(pure)
  return c == 32

fn first_byte (p: ptr u8) effects(read)
  return p[0]
```

Semantic rules derived directly from the `effects(...)` mask (replacing the old `fn` and `io` keyword split):

- `effects(pure)`: pure-call and `comptime const`-eligible; cannot call non-pure targets.
- `effects(pure)` and `effects(trap)`: eligible for COI model checking. *(The interval check for divisors and shifts was removed by [RFD 0064](RFD0064-ranges-belong-to-the-model.md).)*
- `effects(..., state, ...)`: enables reads and writes of the module's registers. In a function without `state`, using a register's name is an error that says so, and a type starts a local variable with that name (`total:i64 = 0`). Before, `total = 0` silently made a local variable there and left the register alone.
- `effects(..., io, ...)`: gates `native_image_target` (opcode `61`).
- `comptime const` runs a function inside the compiler, so everything the function reaches must already be compiled and be pure. That is checked before it runs.
- `fiber` remains its own top-level keyword because it lowers to a stackless coroutine frame ABI (`__finit_`/`__fstep_`/`__fiber_dispatch`) with `yield*` / `fiber_new` / `fiber_step` rather than a direct call.

Use `ultrac effects examples/ultrac --lib-dir lib` to print the declared bound
of each resolved function. Canonical output normalizes effect order and emits
`effect <name>` declarations followed by `fn` headers and first-class
`effects(...)` clauses. Trailing `// ...` comments are ordinary comments.

**Removed spellings:** `io` (for `fn`), `io_call` (for `call`), and
`# @effects(...)` (for `effects(...)`) are compile errors that name the
replacement.

### The effects have an order

`read` < `write` < `alloc` < `io`: each of these includes the ones before it, and
`io` includes `trap` too.

| Clause | Allows |
| --- | --- |
| `effects(write)` | read, write |
| `effects(alloc)` | read, write, alloc |
| `effects(io)` | read, write, alloc, io, trap |
| `effects(alloc,trap)` | read, write, alloc, trap |

`state` and the effects a program declares are never included, because they say
something the others do not. The order is a rule about what a clause means. It
infers nothing: every function still writes its clause, and callers are checked
against it. Clauses that also name an included effect stay valid, and the
canonical form (`ultrac effects`, `ultrac format`, diagnostics) is the shortest
clause with the same meaning.

The order follows what programs wrote. In 279 program files with 3,352 clauses,
952 of the 985 functions with `io` also listed `read`, `write`, `alloc` and
`trap`, and all but 3 of the functions with `alloc` also listed `write`. Those
words took 1% of all program tokens and told the reader nothing. The price is
that an `io` function can no longer promise in its header that it neither
allocates nor traps. Nothing in the compiler used that promise: optimizations
only ask for `pure`, GPU code asks for less than `alloc`, and `fn_ref` for at
most `alloc`.

### One error names every clause to fix

When a clause is missing or too small, the compiler has already compiled every
body, so the error lists the clause to write and those of every other function
that needs one as a result:

```text
effect contract violated in log: declared effects(read), operation requires effects(io) (use effects(io); also step effects(io), run effects(io))
effect contract violated in run: missing effects(...) declaration (use effects(io))
```

This is advice in an error, not inference: the program does not compile until its
clauses say it.

### Built-in and user-declared (open) effects

UltraLang's effect set is **open**: six built-in primitive effects (plus
`pure`) track compiler-visible IR operations, and top-level `effect <name>`
declarations introduce new nominal domain effects (up to 55 per program).

| Effect | What the checker counts |
| --- | --- |
| `pure` | No tracked effects. Must stand alone; empty `effects()` is rejected. |
| `read` | Reading storage or obtaining a pointer into existing storage |
| `write` | Changing existing storage, including mutating collection operations. Includes `read` |
| `alloc` | Acquiring new storage or growing a collection. Includes `write` |
| `io` | External effects including I/O, time, probes and synchronization. Includes `alloc` and `trap` |
| `state` | Access to live registers (mandatory on every `tx`) |
| `trap` | Explicit checks, exit, integer division and remainder |
| `effect <name>` | User-declared nominal effect checked transitively across direct calls and fibers |

User-declared effects obey the same module visibility rules as structs and
protocols (`export`, `_private`, and `alias.eff` qualification via
`use ... as alias`). Built-in names (`pure`, `read`, `write`, `alloc`, `io`,
`state`, `trap`) cannot be redeclared, and duplicate `effect <name>` items in
the same module are errors. Because a user-declared effect is non-pure, it
disables scalar call reuse even when the function performs no primitive IR
effects.

```ultra
effect net
effect audit

fn http_get (fd: i64, buf: bytes) -> i64 effects(io, net)
  return io_read fd buf.ptr buf.len

fn record_audit (event_id: i64) -> i64 effects(audit)
  return event_id

fn fetch_and_audit (fd: i64, buf: bytes) -> i64 effects(io, net, audit)
  n = http_get fd buf
  return record_audit n
```

The checker walks lowered instructions once before inlining. For a direct
call it compares the callee's written effects with the caller's written
effects. Each caller must allow every declared effect (both built-in and
user-declared) of every callee, even inside recursive groups. The check also
covers direct operations in dead branches. Unknown operations and worker
launches require all six built-in effects. No pass infers contracts from bodies
or propagates effects around a call graph.

For example, this program fails even though the body of `sample` returns a constant.

```ultra
fn sample () effects(io)
  return 7

fn caller () effects(pure)
  return sample
```

The diagnostic names `caller`, its `effects(pure)` declaration and the
`effects(io)` requirement of `sample`. A declaration is a permission bound.
Extra permissions are legal, but callers must allow them too and they can
prevent optimizations. Unknown names, duplicate effects, an empty list
`effects()`, and mixing `pure` with other effects are errors. Transactions
require `state`. Fiber bodies need frame access through `write` and the
fiber dispatcher allows the union of all six built-ins plus any custom effects
declared by lowered fibers (propagating custom fiber effects to callers of
`fiber_step`). Rejected swaps preserve the active program and rollback history.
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
proposing further optimizations, measure call frequency and time saved in that
workload, check tail latency on more hosts and define how tracing should
represent eliminated calls. Rules for changing public effect bounds across
program versions and removing the deprecated `# @effects(...)` comment fallback
in the next release remain open.
