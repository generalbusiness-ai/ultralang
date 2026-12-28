# RFD0078 - Inheritance for actor behavior

- Feature Name — `UltraEngine/runtime/prototype`
- Status — Draft, with a working library in
  [`pkg/UltraEngine/runtime/prototype`](../../pkg/UltraEngine/runtime/prototype/)
- Start Date — 2026-12-27
- Builds on — [RFD0056](RFD0056-performances.md) (shared behavior tables)
- Works beside — [RFD0083](RFD0083-avatars-as-the-interface.md) (avatars),
  [RFD0079](RFD0079-recorded-rules-for-avatar-actions.md) (recorded rules)

## Summary

UltraEngine controls a creature with a **behavior table**, a compact state machine that
thousands of creatures can share. A table is fixed once it is in use. There is no way to
say that one kind of creature behaves like another with a few differences, or to change
the behavior of creatures that are already alive.

This RFD describes a library that adds both. An author writes a **model**, which
consists of named settings and named rules. A model can have a parent, and then contains
only what is different. The library combines a model with its ancestors and compiles the
result into ordinary behavior tables. Sending an event through a creature with one part
takes about 10% longer than sending it straight to the same table. When the author
publishes a new version, each creature can move to it and keep
its current state, its timers and its own settings.

In short, creatures inherit *descriptions* of behavior, share the compiled *tables*, and
keep their own *history*.

## The problem

Suppose that a game has wolves. A wolf flees when its health falls below 20, and calms
down after eight ticks. Dire wolves are wolves that also guard their ground when a
stranger comes very close. Ash and Birch are both dire wolves, and Birch is unusually
brave: she flees only when her health falls below 5.

A behavior table has numbered states, and rules such as "in state 0, if the health is
between 0 and 19, go to state 1". This makes it fast, and it also makes four things
difficult:

- **Small differences need separate tables.** The number 19 is part of the rule, so
  Birch needs a table of her own although she differs from Ash in a single value.
- **Variations have to be written out in full.** The author of the dire wolf has to
  repeat every rule of the wolf. If the wolf is improved later, somebody has to make the
  same change in the copy.
- **Overlapping rules are rejected.** A wolf watches a stranger at up to twelve paces,
  and a dire wolf guards at up to two. The engine refuses two rules that both apply at
  two paces, because it can't know which one the author prefers.
- **A table can't be changed while it is in use.** If the author shortens the recovery
  time, the creatures that are already fleeing have to be created again, and forget what
  they were doing.

## The solution

The library introduces three kinds of value, each with a different lifetime:

| Value | What it contains | When it changes |
| --- | --- | --- |
| **Model** | What the author wrote: default settings such as `bravery`, named rules, and timers | Whenever the author edits it. Creatures don't see these edits yet. |
| **Edition** | A published version of a model, combined with its ancestors and compiled into tables | Never. Publishing again creates a new edition. |
| **Creature** | Its current state, the time that it has spent there, the payload of the last event that it accepted, and any settings of its own | When it receives an event, when time passes, when its own settings are changed, or when it moves to a newer edition |

Here is the example from above:

```ultra
use UltraEngine/runtime/prototype

const HEALTH = 1
const DISTANCE = 2

fn main () effects(io)
  wolf = Model.new 0
  wolf.set "bravery" 20
  fear = wolf.part "fear" "calm"
  fear.below "wound" "calm" HEALTH "bravery" "fleeing"
  fear.when "stranger" "calm" DISTANCE 0 12 "watching"
  fear.after "fleeing" 8 "calm"

  dire = Model.new wolf
  close = dire.extend "fear"
  close.when "cornered" "calm" DISTANCE 0 2 "guarding"

  edition = dire.publish (wolf.publish 0)
  ash = edition.spawn
  birch = edition.spawn
  birch.set "bravery" 5

  ash.send(HEALTH, 12)
  birch.send(HEALTH, 12)
  println "Ash is {ash.state "fear"} and Birch is {birch.state "fear"}."
  return 0
```

It prints `Ash is fleeing and Birch is calm.` Both creatures use the same table. The
rule `wound` compares the health with the setting `bravery` of the creature that
received the event.

A creature can have several **parts**, such as `fear` and `hunger`. Each one is a
separate state machine with its own clock, so Ash can be frightened and hungry at the
same time.

A model can also supply other numbers that the game looks up, such as the color of a
coat, which sound to play, the number of rations that a new wolf starts with, or which
way of finding a path to use. These are defaults for new creatures. The food that a wolf
has left belongs to that wolf, so a change to the starting number never refills a bag.

## How it works

### Rules are inherited by name

Every rule has a name. A child can do three things with the rules of its parent:

- **Keep them.** Rules that the child doesn't mention still apply.
- **Replace one.** If the child writes a rule with the same name, it takes the place of
  the parent's rule completely.
- **Add one.** If the child uses a new name, both rules exist. Where both match an
  event, the child's rule wins. Elsewhere the parent's rule still applies. A dire wolf
  therefore guards at two paces and watches at three.

A model can also start a part from nothing by using `part` instead of `extend`. Each
state has at most one timer, and the nearest model that sets it decides.

Within one model, two rules for the same state and the same kind of event may not
overlap, because their order would be unclear. A rule that compares with a setting can
match any value, so it takes up the whole range for that model.

### An edition also contains the rules that are hidden

It may seem sufficient to give a child only the rules that can still win. This example
with three generations shows why more is needed. All three rules concern the distance to
a deer:

| Model | Rule name | Distance | Result |
| --- | --- | --- | --- |
| Wolf | `deer` | 0 to 50 | stalk |
| Dire wolf | `charge` | 0 to 50 | charge |
| Cub, a child of the dire wolf | `charge` | 0 to 2 | hide |

In a dire wolf, `charge` covers the whole range, so `deer` never has any effect. The cub
then replaces `charge` with a rule that applies only up to two paces. At ten paces, the
cub should do what a wolf does, and stalk. If the edition of the dire wolf had left out
`deer`, that information would be lost. An edition therefore contains the complete list
of rules along with the compiled tables. One of the
[tests](../../pkg/UltraEngine/runtime/prototype/tests.ultra) covers this case.

### Compiling a part

When a model is published, the library lists its own rules first and then the inherited
rules that it hasn't replaced. It gives each state and each setting a number, and writes
the rules into a behavior table in that order. The engine tries them from the top and
uses the first one that matches.

The order has to be kept in the table because a comparison with a setting can't be
decided in advance. At a health of 12, the first rule matches for Ash, and for Birch the
search continues with the next rule.

Only parts that the model changes are compiled. All others are shared with the parent,
and a model that changes only settings shares all of its tables. The engine still
rejects overlapping rules that are written by hand. The ordered form is a separate call
that this library uses.

### Moving a creature to a new edition

A creature moves to a new edition when the game calls `adopt`, which it can do between
two events. Suppose that Ash has been fleeing for four ticks when the author shortens
the recovery from eight ticks to three. The library does the following for each part:

1. It finds the creature's current state in the new table by its name.
2. It keeps the payload of the last accepted event. The wound isn't applied a second time.
3. It applies the time that the creature has already spent in the state to the new
   timers. Four ticks are one more than the new recovery time, so Ash has now been calm
   for one tick.

Settings that belong to the creature are kept. If one is cleared later, the default of
the latest edition that it accepted applies.

If the current state no longer exists in the new edition, or a setting of the creature
is missing there, the change is refused as a whole and the creature continues with the
old edition. A part that is new starts in its initial state. A part that was removed
ends, together with its clock.

### The order of changes matters

A creature that skips an edition can end up in a different state from one that received
them all. Suppose that both wolves have been fleeing for four ticks. The author shortens
the recovery to three ticks, and then changes it back to eight. Ash receives both
editions, and Birch receives only the second:

| | Ash | Birch |
| --- | --- | --- |
| After the first change (three ticks) | Calm for one tick | Not told yet. Fleeing for four ticks |
| After the second change (eight ticks) | Calm for one tick | Fleeing for four ticks |

Both now have the same rules, and each is in the correct state for what it was told.
Every edition has a revision number, which prevents a creature from going back to an
older one. The number can't show what would have happened in between.

The game has to choose what it needs. For a coat color, the latest edition is enough. If
a change should affect all creatures in the same way, the game has to deliver every
edition in order, try again when a mailbox is full, and record the tick at which each
edition took effect. A creature that sleeps while nobody is near can have its clock
paused, and then receive the latest edition when it wakes.

### Who delivers the editions

The library doesn't send anything by itself. An edition is an ordinary value, and the
game passes it to the creatures or includes it in a message. This leaves two decisions
with the game: when a change takes effect, and whether the owner of a creature agrees to
it.

A model names its parent when it is created and keeps it from then on, so a circle of
parents can't arise.

### Two authors of one model

In the [rulebook](../../examples/rulebook/), Una adds a state called `playing`
and a way back to `calm` in the same edit. Rook can try the new rule on a fresh
wolf without changing Ash. If he then tries to edit the version he read before
Una's change, the owner asks him to read the new one first.

The rule in [RFD0079](RFD0079-recorded-rules-for-avatar-actions.md) records
each accepted edit. A host can read the intervening entries in order after
several edits arrive together. Each edition still belongs to the same model,
so Ash can adopt it and keep the time she has spent playing.

## Cost

The [benchmark](../../bench/engine/prototype/) compares the compiled tables with a
simple implementation that reads the models each time an event arrives. For one seed, it
runs 3.4 million events and replaces tables 81,920 times in living creatures, and both
give the same results throughout.

It also measures the time for 10,000 creatures with one part, whose model has three
generations. These are typical results from three runs on an Apple M5 Max:

| Operation | Time |
| --- | ---: |
| Send one event to each creature | 54 µs |
| Send directly to the same behavior actors | 49 µs |
| The same by reading the models each time | 548 µs |
| Advance all creatures by one step | 49 µs |
| Advance the same behavior actors directly | 33 µs |
| Publish one edition | 0.8 µs |
| Move all creatures to a new edition | 602 µs |

In this test, an edition takes 6.8 KB and a creature 160 bytes, or 304 bytes if it has a
setting of its own. Sending an event and advancing time allocate no memory.

## Limits

- **The engine reports a failed edit as 0.** The rulebook gives its authors reasons,
  including overlapping ranges, unreachable states and missing return paths.
- **The engine accepts misspelled states.** A state exists as soon as a rule mentions it. A
  rule that starts in `clam` instead of `calm` therefore creates a new state that no
  creature ever reaches. In the same way, a rule can lead to a state without a way out,
  and a creature that enters it stays there. The editor checks reachability in both
  directions. It can't detect a misspelling that still gives a connected graph.
- **Settings are integers,** and a rule can only test whether a value is below one.
- **Models exist within one process.** Saving them, sending them to another process and
  changing the parent of an existing model need further design.
- **Memory is managed by the author.** An edition shares data with its parent and with
  older editions. All of it has to stay allocated for as long as a creature or a waiting
  message refers to it.
- **Scene recordings don't support settings yet.** A recording from RFD0056 contains the
  inputs and the time. To replay a creature with a model, it would also need the
  editions, the creature's own settings and the tick of each change. The scene program
  rejects such tables for now.

## Alternatives

- **Look up the parent when an event arrives.** This is how LambdaMOO and Smalltalk
  work, and a change is visible immediately. It took ten times as long in the benchmark.
  If models are actors, each lookup would also have to wait for an answer from another
  actor.
- **Give a child only the rules that can win.** The tables would be the same for that
  child, but its own children would inherit too little, as the example with the cub
  shows.
- **Copy the parent when a child is created.** This is simpler, but later improvements
  to the parent wouldn't reach the child.
- **Compile one table for each creature.** The numbers could then be fixed in the rules.
  Creatures would no longer share tables, and every change of a setting would need a new
  one.
- **Build inheritance into avatars.** An avatar decides who may ask for something, and a
  creature decides how it reacts to an event. If both used the same mechanism, a change
  to a model could affect the invitations that a person has given. RFD0083 therefore
  lets avatars copy parts instead.

## Open questions

- **Should publishing check the states?** The library could report states that can't be
  reached and states without a way out. Some of these are intended, such as the death of
  a creature, so the author would need a way to say so.
- **What should happen when an author removes an occupied state?** A creature can
  keep its old edition. An author may also want to name a replacement state and say
  how much of the old timer to keep.
