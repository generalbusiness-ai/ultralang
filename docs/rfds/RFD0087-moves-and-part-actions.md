# RFD0087 - Moves and part actions

- Date — 2026-12-27
- Extends [Worlds made of actors](RFD0080-worlds-made-of-actors.md)
- Try [the ferry](../../examples/moo/harbour.txt)

A lock fitted to an exit ought to stop a traveller. A ferry ought to take
its passengers across, and a cat ought to be able to walk away when it
wakes up. All three need the same rules for admission as a human player.

## Ask while everyone is still in place

After checking capacity, containment and occupancy, the destination starts
a sequence of checks. The exit, when present, goes first. The item, source
and destination each get their own mailbox turn. The last acceptance
allows the source to release the item. One external admission at a time
keeps the facts they checked valid until the release.

The author of a part opts in to these checks with `before move`, on an exit
as on any other object. Exits in worlds saved before this rule keep their
existing guards, such as a `lock` that just calls `turn_refuse`.
This keeps an ordinary lantern from trying to light itself whenever somebody
picks it up. A check gets a detached turn with the initiator, item, route,
two places and the initiator's direct possessions. A refusal or a failed
call blocks the move. Only that decision survives. Discarding all proposals
prevents an earlier check from collecting a fare for a rejected journey.
Explicitly invoking the same verb still uses an ordinary, writable turn.
The v1 importer uses the historical movement rule during import only.

## Acting as an object

A successful call can request commands with `turn_do`. Validate the whole
list before accepting any changes to facts or the calendar. Queue the
commands under the receiver's identity. Even a request made by a visitor
or a timer uses the receiver's own place, hands and settings. It has no
controller. A worn part can walk or speak as the wearer, so installing a
part or following a model is a decision to trust that behavior.

Each requested command uses the ordinary input and room mailboxes. Its
mail drains fully before the next command starts. This keeps at most one
publication in flight in a model tree. Speech may cause more requests,
so each external admission, including a clock turn, shares one FIFO and
one limit of 16 commands. The interpreter budget still applies separately
to each call. This bounds recursion and lets other participants get a turn.

The vocabulary is deliberately small. A part can speak, set or clear a
setting on itself and go through a local exit if its host can move. While
somebody carries its host, it can only set or clear a setting. Only
portable containers can take, give, put or drop goods. An occupied tent
can drive itself through an exit. Nobody can carry an occupied vehicle.
Commands to build, publish, retire, edit other objects or give away a
wearer's possessions are outside this vocabulary.

The world can refuse a valid request, for example when the ferry meets a
locked gate. That refusal is a local notice and is included in the outer
reply when there is a caller. Earlier actions stay committed. A numbered
retry returns the one outer receipt. There is no separate client receipt
for each step. The server saves only after the whole queue settles.

[Action tests](../../lib/moo/action_tests.ultra) use mailboxes of depth one
and include a lock, a machine handing out goods, passengers, a wandering
creature, cross-owner settings, a retry and a self-answering listener.
