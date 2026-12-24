# Use a `tx` as a rule, and check it when it changes

A [rule](../../docs/rfds/RFD0037-one-rule.md) is usually an ordinary function, which
you can test and search but which `ultra check` can't examine. A `state` block with
`tx` declarations is more restricted, and `ultra check` can explore everything that it
is able to do. The `chain/compile` module lets you use a `state` block of this kind as
the rule for a chain. You can then check each new version of it completely, starting
from the state that the program is actually in, before you adopt it.

This page explains why that check is needed, what it guarantees and how the module
works. [The box office](../../examples/chain/office.md) is an example that uses it.

## Why a change needs its own check

`Pool`, from the main [README](../../README.md), gives out up to four leases. It counts
the leases that are active. Suppose that you write a new version that also counts the
slots that are free:

```ultra
state Pool
reg active 0..4 0
reg closed 0..1 0
reg free 0..4 4        // new

inv active_bounded reg_bound active <= 4

tx ACQUIRE () effects(state)
  guard closed == 0 && free > 0
  free = free - 1
  active = active + 1

tx RELEASE () effects(state)
  guard active > 0
  active = active - 1
  free = free + 1
```

(`CLOSE` and its invariant are the same as before, so they aren't shown.)

This version is correct if it starts from its defaults. It begins with no active leases
and four free slots, and every transaction keeps the total at four.

The problem appears if you swap it into a pool that already has three active leases.
`std/live` finds the existing value of `active` by name and keeps it. `free` is a new
register, so it gets its default value, which is four. The pool now has three active
leases and four free slots, although it should have only one free slot. One more
`RELEASE` would raise `free` to five, and two more `ACQUIRE` calls would raise `active`
to five. Both are outside the range that was declared.

`ultra live swap` accepts this change. It explores the new version from its defaults,
where it finds nothing wrong, and it confirms that the invariant is true for the values
that were carried over, which it is, because three is less than four. Neither of these
looks at what could happen next from the carried-over values.

`chain_check` does look at that. It explores the new version starting from the state
that it would take over, and [a test](compile_test.ultra) confirms that it finds the
problem with `RELEASE`. Another test confirms that it finds the problem in the
[five-tick lease](../../docs/rfds/RFD0037-one-rule.md#example-shortening-a-lease-that-someone-holds)
described in RFD0037, starting from the lease that client A holds.

## What the check guarantees

If you check every version in this way, the state recorded in every entry satisfies the
invariants of the rule that the entry names. This holds even for a version that was
written long after the program was started. The reasoning has three steps:

1. The first version is explored completely, starting from the first state.
2. Each request that is accepted is one of the transitions that were explored, so the
   resulting state satisfies the invariants.
3. When the rule changes, the values of the registers are carried over by name, and the
   new version is explored completely from the result. If this finds a problem, or can't
   be completed, the change is refused and the old version stays in force.

The guarantee depends on some assumptions:

- `ultra check` and the compiled code have to agree about what each `tx` does.
- The host has to run the check. The library provides `chain_preserve`, which carries
  the registers over, and `chain_check`, which explores the new version. The host must
  call both before it accepts a change.
- The `state` block has to be small enough to explore completely.

The check also covers only the `state` block. It doesn't cover the ordinary code around
it, which reads requests and decides which messages to send. And it can't tell whether
the new version has sensible invariants. A person still has to confirm that they are at
least as strict as the old ones, and that each register means the same thing as before.

## How registers are carried over

`chain_preserve` follows the same rules as [`std/live`](../std/live.ultra). It keeps the
value of every existing register, provided that the value fits within the new range, and
it gives each new register its default. It refuses a change that removes or renames a
register.

Because it only copies values, it can't calculate the right starting value for a new
register. If you need that, make the change in stages. For `Pool`, you would first adopt
a version that has the `free` register and a transaction that sets it to `4 - active`.
After running that transaction, you would adopt the version that uses `free` to decide
whether to give out a lease.

## How the module works

`chain_compile source` reads the source of a `state` block and prepares it for use as a
rule. The block has to be self-contained, with at least one invariant. It can't contain
function calls, loops or tables, a `tx` can have at most 16 arguments, and names can't
include `turn__`, which the module uses for its own functions.

`chain_run model state tag args` then runs one transaction. It loads the registers from
the state that you supply, runs the `tx`, and returns the new state only if the `tx`
succeeded. A few details are worth knowing:

- **A reply of zero doesn't mean that the request was refused.** In Ultra, a `tx`
  returns zero if one of its guards fails, but it can also return zero when it succeeds.
  The module uses `ultra_compile_observed`, which records whether the `tx` took effect,
  so that it can tell these apart.
- **Arguments are checked first.** If an argument is outside its declared range, the
  request is refused before the `tx` runs.
- **Every register is checked.** To save time, `ultra check` usually ignores registers
  that no invariant mentions, which means that it can miss one that goes outside its
  range. `chain_check` uses `checker_run_full` from [the checker](../std/checker.ultra),
  which includes them all.
- **A mistake in the host is reported separately.** If a guard fails, the request is
  refused. If the host asks for a transaction that doesn't exist, the result is
  `CHAIN_INVALID`.
- **A model can't be shared between threads.** `chain_run` stores the registers inside
  the `ChainModel` while it is working, so each thread needs its own.

## How Ultra could make this simpler

`fn_ref` can't refer to a `tx`, because calling a `tx` changes the program's live
registers. This module works around that by adding generated functions to the source, so
that a caller can load the registers and read them back.

If Ultra could run a `tx` on registers supplied by the caller, and return either a
refusal or the new registers and the reply, you could use a `tx` as a rule directly. Most
of this module would then be unnecessary.
