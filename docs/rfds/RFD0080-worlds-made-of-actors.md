# RFD0080 - Worlds made of actors

- Feature — [`moo`](../../lib/moo/) and [the Observatory](../../examples/moo/)
- Status — Implemented experiment for a small world shared by trusted members
- Start date — 2026-12-27
- Builds on — [avatars](RFD0083-avatars-as-the-interface.md), [inheritance](RFD0078-inheritance-for-actor-behavior.md) and [recorded actions](RFD0079-recorded-rules-for-avatar-actions.md)

## What an inhabitant can do

Una and Scout are on the Deck. Una makes an Observatory, opens a way up and
goes through it. She makes a lantern, fits `glow` and chooses amber light
and 5 units of oil. Scout goes up and makes a green lantern like Una's. Una
now sets the oil to 9. After the server restarts Scout still has a green
lantern with 9 units of oil, and the next change reaches it too.

[Their transcript](../../examples/moo/observatory.txt) is executable input.
The host enrolls the people. Everything else in the scene is an ordinary
action. The [ballot](../../examples/moo/ballot.txt) goes one step further.
The people also supply the Ultra code that remembers their votes.

This takes the opening scene and movement trials from the earlier *Worlds
made of actors* draft (`objects`, `149c47e0`) and the live parts of the Commons
(`avatar`, `a88bbc61`). Both experiments can stay in their original histories.
The implementation uses the published avatar runtime and compiler.

## One admission, many mailboxes

Every object has one `ActorSystem` address, including each exit, model,
container and the clock. The address is stable for the life of the world.
`AvatarObject` supplies the identity, location, controller and personal
notice ring. `MooObject` adds the contents, model link, installations and
facts at that address. The host runs one protocol on these mailboxes.

A complete terminal line and an MCP action both send `Input` to the attached
avatar. It sends `Command` to its current container. The container resolves
names once. Objects receive edits, invocations, offers and model updates by
mail. The clock accepts absolute logical time from the host. The scheduler
parks each actor on an empty mailbox. When a mailbox is full, an ordered
queue for that recipient supplies its next letter as soon as a slot opens.

One process admits one external action at a time and drains all the resulting
mail before another command, clock turn or save. This limits concurrency across
unrelated rooms. It also lets a container check capacity once, and lets a
model check its proposed ancestry before it changes a link. Running several
actions at once would require reservations and another way to prevent
concurrent model cycles. The seeded tests vary the order of ready actors
*within* an admission.

### Moving

A room anchors itself. Each other placed object belongs to one parent's
contents. An exit holds a room ID. A move asks the destination for a place
while the source still holds the item. A refusal ends the turn there. On
acceptance the source releases the item, the destination admits it and the
item receives its numbered position. It ignores stale positions. A broken
delivery stops the world and disables saving.

Hands, rooms, boxes and tents count direct occupants. Ownership controls
editing. Possession controls carrying and giving. A person can enter a
standing tent, and must leave before anyone can move it. The checks cover
nested tents and the possibility of putting a container inside itself.

### Following

A model receives a subscription and sends an image of its effective
settings and parts. A follower remembers the model ID and the last revision
it has seen. It overlays its own choices and sends the result to its own
followers. Reads use the local image. Clearing an override shows the
inherited value again. Detaching copies the effective choices and ends the
subscription. Facts, possessions, capacity, ownership and timers belong to
the receiver throughout.

With one parent and one edit in flight, each actor publishes at most once
in a turn. It keeps the newly published image and the preceding image in
two reusable arenas. The older arena can be reused after all mail from the
previous turn has drained. The setting values and source editions referred
to by the images live in world storage. A change to the admission rule also
requires revisiting those lifetimes.

## Writing a part

A part has a verb, optional typed fields and a body of Ultra. Publishing
an edition makes it available to fit. An installation keeps its edition
until the owner fits it again. That choice propagates to followers. The
owner of a follower therefore trusts the model's owner. A local installation
pins a choice, including on an avatar. A replacement keeps facts and cancels
the old reminder. Removal discards the part's memory.

The interpreter receives copies of the settings, facts and input. It
proposes fact changes, a message and a reminder. The receiver validates the
whole proposal before committing it. A refusal, failed call or exhausted
budget discards the draft. Listeners can respond to speech in their own
container. Their responses are notices, which cannot trigger further speech.
One clock entry per receiver and verb bounds the outstanding timers. The
clock dequeues due entries before sending wakeups, so a part may reschedule.

`ultra_try_call` shares a budget across nested interpreted calls, register
slots and VM allocations. A successful zero result is distinct from an
interpreter error. The budget is cooperative. Compilation and time inside an
individual builtin have separate costs. Ultra permits raw memory access.
**Only trusted participants and trusted save files belong in this process.**
The effect checks and budget help with mistakes. They provide no isolation
against hostile programs.

## Restart and retry

The world keeps a versioned, checksummed journal of enrollments, accepted
changes, successful numbered reads and clock advances. Each row contains
the input and the actual answer. Loading runs the same operations in order
in a new world and requires an exact match for every regenerated row.
Allocating IDs in that order restores links. Replaying the original source
editions reconstructs local facts, notices, subscriptions and reminders.
Controllers are detached before the new host accepts clients.

A positive request number belongs to a member. Retrying the same input
returns its receipt before looking up a name that may since have moved.
Refusals leave the number available. A file-backed host verifies the
replacement before acknowledging a change. It stops on a failed save.
The expected prior digest and exclusive staging file catch stale writers
using the same path. Operate one writer per world.

This choice favors a small, inspectable implementation. History, including
speech and old program text, grows with use. Saves rewrite the file and
restart re-executes the history. A checksum detects damage. Authenticity,
power-loss durability and migration across incompatible interpreters remain
open. A long-running deployment would need checkpoints and reclamation.

## Scope and evidence

The first world has fixed kinds of container and three field types. The
[tests](../../lib/moo/tests.ultra) cover the two builders, independent
ownership, deep following and refusals. The [scheduler trials](../../lib/moo/protocol_tests.ultra)
check reciprocal membership, capacity, acyclic ancestry, drained mailboxes
and agreement with an independent model walk. These are bounded tests.
The [application tests](../../examples/moo/tests/suite.ultra) start fresh
native processes and also exercise damaged saves and competing writers.

User-defined rich types, pictures, a web client, sleeping objects, concurrent
room transactions and a larger initial house remain separate work.
