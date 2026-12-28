# RFD0080 - Worlds made of actors

- Feature — [`moo`](../../lib/moo/) and [the Observatory](../../examples/moo/)
- Status — Implemented experiment for a small world shared by trusted members
- Start date — 2026-12-27
- Builds on — [avatars](RFD0083-avatars-as-the-interface.md), [inheritance](RFD0078-inheritance-for-actor-behavior.md) and [recorded actions](RFD0079-recorded-rules-for-avatar-actions.md)

## Purpose

A person, an agent and a running service should be able to meet, build and
use their work in the same place. LambdaMOO showed the value of letting a
room's occupants add a new room, a tool or a rule while everyone else was
still there. Here the participants may have different interfaces. Each
one should be able to discover the same local actions and take part in the
same conversation. A newcomer should be able to improve an object and let
other people decide which changes to follow.

One world is a process and its files. We start with a terminal and MCP.
The design leaves room for a browser or another participant that can show
a picture where the terminal can only show its description. The host
chooses the members and a steward for the arrival room. Inhabitants make
the places, objects, type descriptions and behavior.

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

## What the earlier trials taught us

These are the results reported in the `objects` draft. Its trials used
fixed rules and stand-ins for media. They motivated decisions here. The
current code has its own [tests](../../lib/moo/protocol_tests.ultra).

| Earlier trial | Runs in the draft | Decision |
| --- | ---: | --- |
| Six participants moving, talking, exchanging objects and checking a key | 5,000 | Keep one location and check access while the source still holds the object. |
| Eight people competing for space in four rooms | 2,000 at each of four mailbox depths | Retain unsent mail. Keep the departing occupant's place until acceptance. |
| Entering and carrying tents, moving coins and swapping | 20,000 at each of three depths | Number position updates and check nested containment. |
| Twelve objects changing settings and models | 5,000 | Compare local images with a walk up the models. Reject cycles, which occurred 7,455 times in the trial. |
| Twelve changing types and clients with different display abilities | 5,000 | Keep old type definitions. The trial converted 1,063,128 values in at most nine steps each. Client conversion remains future work. |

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

Hands, rooms, boxes and tents count direct occupants. A limit on the Deck
also reserves a place for each member who is elsewhere. Ownership controls
editing. Possession controls carrying and giving. A person can enter a
standing tent. Nobody can pick it up with someone inside. A tent can
drive itself through an exit and keep its passengers. The exit, moving
object, source and destination can veto a move through a part before
release. [The ferry](../../examples/moo/harbour.txt) demonstrates a ticket
check and a gate. [RFD0087](RFD0087-moves-and-part-actions.md) describes the
ordering and the authority of requested commands.

### Following

A model receives a subscription and sends an image of its effective
settings and parts. A follower remembers the model ID and the last revision
it has seen. It overlays its own choices and sends the result to its own
followers. Reads use the local image. Clearing an override shows the
inherited value again. Detaching copies the effective choices and ends the
subscription. Facts, possessions, capacity, ownership and timers belong to
the receiver throughout.

With one parent and one edit in flight, each actor publishes at most once
per command. A follower with no local choices shares its model's immutable
image. An actor overlaying its own choices alternates between two arenas.
An arena becomes reusable when all mail from the previous command has drained. The setting values and source editions referred
to by the images live in world storage. A change to the admission rule also
requires revisiting those lifetimes.

## Writing a part

A part has a verb, optional typed fields and a body of Ultra. Publishing
an edition makes it available to fit. An installation keeps its edition
until the owner fits it again. That choice propagates to followers. The
owner of a follower therefore trusts the model's owner. A local installation
pins a choice, including on an avatar. Authors can use the same verb. A
refit keeps facts within an author's verb and cancels the old reminder.
Switching authors or losing a part discards its memory. Typed fields
belong to a part. [RFD0085](RFD0085-values-and-editions.md) explains how
values refer to a type actor and one of its immutable editions.

The interpreter receives copies of the settings, facts and input. It
proposes fact changes, a message, a reminder and commands for its host. The receiver validates the
whole proposal before committing it. A refusal, failed call or exhausted
budget discards the draft. Listeners can respond to speech in their own
container. Notices do not trigger speech. A listener that explicitly asks
to speak again shares the original turn's 16-command allowance.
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

The [state snapshot](RFD0086-keeping-a-world.md) preserves numbered actors,
relationships, typed settings, installed code, facts, notices, reminders
and receipts. We originally required an exact transcript on restart.
Changing the wording of a single reply broke a saved Observatory. Loading
a current snapshot now reconstructs the two graphs and mailboxes directly.
A short log records recent inputs and the digest of each resulting state.
Only the old command-only format needs a one-time import.

A positive request number belongs to a member. Retrying the same input
returns its receipt before looking up a name that may since have moved.
Refusals leave the number available. A file-backed host verifies the
replacement before acknowledging a change. It stops on a failed save.
The expected prior digest and exclusive staging file catch stale writers
using the same path. Operate one writer per world. A slow reader has
[a bounded queue of its own](RFD0084-serving-slow-readers.md). A failed
connection leaves the avatar and its receipt index available on return.

## Scope and evidence

The [library tests](../../lib/moo/tests.ultra) cover the two builders,
independent ownership, deep following and refusals. The seeded trials
exercise 32 movement schedules of 192 steps and 24 inheritance schedules
of 128 steps. They check reciprocal membership, capacity, acyclic ancestry,
drained mailboxes and agreement with an independent model walk. These are
bounded tests. The [application tests](../../examples/moo/tests/suite.ultra)
start fresh native processes and exercise migration, damaged saves and
competing writers.

The first record types can describe a picture. Media storage and rendering,
a browser, sleeping actors, concurrent room transactions and a larger
initial house remain separate work. Treat programs, historical inputs and
snapshots as private data from trusted members.
