# RFD0076 — What does a dire wolf inherit?

**Status** Implemented as [UltraEngine/runtime/prototype](../../pkg/UltraEngine/runtime/prototype/).
The design builds on [shared behavior tables](RFD0056-performances.md)
and the *Worlds made of actors* proposal in the separate avatar checkout.

A wolf flees when its health drops below 20. Ash and Birch are dire
wolves. Both use the wolf's rule, but Birch will stand her ground down
to 5. At 12 health, Ash runs for the den. Birch keeps looking for food.

The two wolves can share the same instructions. The comparison needs to
read a different number for each wolf. Each also needs its own clock,
last accepted event and supply of food.

## The decision

**Inherit the declarations. Compile one table for each changed part.
Keep the facts on the creature.**

| Who holds it | Example | When it changes |
| --- | --- | --- |
| Model writer | The wolf's `bravery` default, the rule named `wound` and the recovery timer | Its author edits a draft. |
| Published edition | Resolved defaults, named rules, state names and sealed tables | The writer successfully publishes a complete edition. |
| Creature | Birch's local 5, current fear and hunger states, elapsed ticks and payloads | Its owner sets a value, delivers an input, advances time or accepts an edition. |
| World | Food actually left, identity, position, invitations, available code and assets | A world action changes them. |

A model can supply a coat or sound key, starting contents, and a choice
of route planner. The world looks up keys in its own catalogue. It creates
fresh contents on birth. An edit to the starting ration count must never
refill a bag. A planner chooses the path using today's map. Representing
every position or route as a state would make the table do the planner's job.

## Why a table loses information

Consider three rules on the same sight event in the same state.

| Writer | Rule | Distance | Response |
| --- | --- | --- | --- |
| Wolf | `deer` | 0–50 | Stalk |
| Dire wolf | `charge` | 0–50 | Charge |
| Cub | `charge` | 0–2 | Hide |

At distance 10 the cub stalks. Its `charge` replaces the entire dire wolf
rule of that name. The wolf's `deer` is still there, even though the dire
wolf never needs it. A compiler that passed on only the winning responses
of the dire wolf would lose this rule. The [three-generation test](../../pkg/UltraEngine/runtime/prototype/tests.ultra)
keeps this distinction visible.

Use `part` to start over with a whole part, as in the proposed world.
Use `extend` to edit inherited rules inside a part. A rule name identifies
one declaration. A new name can win over just part of an old range.
At one writer, ranges on the same state and channel must be disjoint.
A threshold occupies that whole channel because its value can change.
Each state has a single timer, which the nearest writer can replace.

A child edition lists its local alternatives first, then the inherited
ones whose names it did not replace. It passes those declarations on to
its own children. The compiler resolves state names and setting names to
numbers once. At event time the engine scans only the current state's
rows, stopping at the first match. A failed threshold test can fall through
to an inherited range. Sorting or splitting constant intervals alone
cannot decide that outcome for both Ash and Birch.

Ordinary `behavior_when` and `behavior_on` still reject overlaps. The
generator uses explicit ordered alternatives. The table holds no model
links, versions, object identities or callbacks. Two independent parts
let Ash be hungry and frightened at the same time.

## How edits travel

A writer chooses an existing parent at creation. This gives an acyclic
chain without a registry or a query to another actor. Publications carry
an identity and revision. An edition exposes no reference to its writer's
mutable draft. A world can deliver an edition in a message, forward the
result of a child publication, and call `adopt` between turns. The world
owns delivery, retries and consent. The library starts no workers and sends
no implicit broadcasts.

Changing a creature's bravery touches only its settings. Clearing it
reveals the most recent accepted default. A model that only supplies
settings shares its parent's tables. Each publication compiles the parts
declared locally. Many creatures may accept that result at different times.

Suppose Ash has fled for four ticks. The keeper shortens recovery from
eight to three. Match her part and state by name, preserve the payload,
and apply her four ticks from the start of that state under the new timers.
She has been calm for one tick. Never replay the wound. A shorter deadline
can cross several timers. The engine can skip whole cycles because timers
have no outside effects.

### The latest edition cannot recover the history

Now restore the old eight-tick timer before Birch hears about the shorter
one. Suppose both wolves were fleeing at age four. Ash, who received both
edits, is calm at age one. Birch, who received only the final edition, is
still fleeing at age four. They share the same table again. Every fact is
correct for the inputs each received.

A sleeping follower can take the newest defaults on waking if the world
wants that behavior. When an edit must take effect on every active creature,
preserve the delivery order, retry a full inbox and record the effective tick.
A revision number prevents rollback. It cannot recover a missed transition.

An unknown active state in a surviving part or a missing locally set key
refuses the whole update. The old edition stays usable. New parts start
at their initial state. Removing a whole part retires its clock. This
requires an owner's decision just like any other edition change.

## Boundaries

- A creature is a set of state machines. An actor can own one or many.
  The actor supplies the mailbox, authority and safe moment to adopt.
  The owner of a personal avatar still decides what it wears.
  Receiving a model grants no right to speak for someone.
- Identities are process-local. Reparenting, transfer across processes,
  persistence and an editor for untrusted code need separate protocols.
  A publisher must keep all referenced declarations and editions alive
  until their last reader, including any queued message, has let go.
- A version 1 scene take records inputs and time. It cannot reconstruct
  changing settings or live revisions. Scene programs reject tables that
  need settings. A deterministic replay would also need the original
  editions, overrides and the exact turn of every accepted change.

The [comparison](../../bench/engine/prototype/) checks compiled execution
against a separate walk through editable models, including live edits.
Its seeded trials exercise a bounded set of histories. The benchmark
reports compilation, delivery and per-event costs separately.
