# RFD0075 — Who owns the interface?

Draft experiment, 26 December 2026. The [avatar library](../../lib/avatar/)
builds on [actors](RFD0006-stackless-fibers-and-actors.md) and
[typed actor protocols](RFD0007-typed-actor-protocols.md).

Ivo asks for feedback on the ink. Ada can read his brief and send him a
private note. She likes the arrangement. She copies it, writes a brief
about the title, and invites Ivo to comment. **Which part of the program
did Ada just change?**

Ivo sees two new actions on Ada. Pica, the proofreader standing beside
him, sees neither. Ivo's original notes stay with Ivo. When Ada walks
into the bindery, Ivo loses those actions, but Ada still has her brief.
If he follows her, he can ask again. Both participants have changed what
they can do together without editing the press, installing a new client,
or restarting the world.

This is the experiment in the [print workshop](../../examples/workshop/).
The interesting unit of customization is **what someone else can do with
me**. A personal menu alone would miss that.

## The player and the receiver

The [LambdaMOO programmer's manual](https://lambda.moo.mud.org/pub/MOO/1.8.0p6/ProgrammersManual.html)
separates the player issuing a command from the object whose verb runs.
It also describes finding verbs on the player, the room, and objects in
the command. [Cobot](https://www.cis.upenn.edu/~mkearns/papers/cobot.pdf)
is a precedent for a software participant in a human social space.

Two ideas from dap fit here. Its [scopes](https://github.com/generalbusiness-ai/dap/blob/66eba017a75388917d99760d5e93c914d634720f/docs/what-is-dap.md)
judge requests one at a time. Its [MCP catalogue](https://github.com/generalbusiness-ai/dap/blob/66eba017a75388917d99760d5e93c914d634720f/packages/mcp/src/catalogue.ts)
derives tools from the definitions available to the caller. Giving
participants programmable objects of their own is the proposal here.

In Ultra, each room, fixture, and avatar gets a mailbox. The authenticated
member controls an avatar. A human terminal, a program using MCP, and
a local agent can all play that role. A controller may leave while the
object stays. A subsequent attachment replaces the previous controller.

One object representation and one message protocol suffice here. A room
anchors its own location. A personal object has a member. A fixture has
a location and no member. The view derives those labels. A borrowed key
or a second job title would be application behavior. Neither requires
another kind of actor.

The workshop illustrates three distinct decisions.

| Question | Who decides? | Example |
| --- | --- | --- |
| Which actions can I see? | The world checks location, sharing, and the viewer. | Ivo sees Ada's `respond`. |
| What happens when I ask? | The receiving actor checks its current properties. | Ada can close her brief between discovery and delivery. |
| What do I do about it? | The controller chooses its next action. | Pica asks the press to approve a short line. |

The world names the sender, receiver, and place. A verb sees those values,
its declared arguments, and a draft of its own properties. It can reply,
tell its wearer, or announce to the room. The actor commits valid accepted
drafts. A refusal discards the draft. Notice attribution comes from the
delivery, even if a callback edits the copy of its sender.

## What people can change

A **part** is a set of verbs sharing properties on one object. Ivo's
`feedback` part owns a topic and the last response. Its public verbs
are `brief` and `respond`. The wearer alone gets `focus` and `latest`.
Copying just `respond` would leave Ada without a way to open her brief.

A host marks a whole definition portable. Learning it copies the behavior,
including the owner's verbs. The copy starts private, with empty properties.
Invitations, old messages, and the original controller never travel with it.
The new owner can offer it to one neighbor, to anyone in the same room, or
to nobody else. A guest can learn a portable part and share their own copy.
Withdrawing the invitation stops future access to the original. Existing
copies and delivered information survive.

For that reason, portability is a promise about the code. A portable
handler must derive authority from its new installation. A handler that
embeds a key or acts for a particular account cannot keep that promise.
The host supplies trusted Ultra functions. A guest cannot upload code or
supply a function address. This limits invention to recombining and
configuring available behaviors. It also leaves a useful path for a later
rule editor with explicit limits on effects.

The press belongs to the room. Moving a personal part leaves the press and
its approvals alone. Changing who may approve an edition would be a change
to the press's rule. Personal customization confers no such right.

## What travels with a part

A tutor can wear two [queues](../../examples/officehours/) at once. Each
part offers `ask`, owns a separate counter, and admits different visitors.
The verb name only needs to be unique inside a part. The terminal shows
`part.verb`, the tool description names the part, and notices identify
the part that emitted them. An ambiguous lookup by verb alone fails.
No application needs to invent new words for the second queue.

A name belongs to an installation. Ada can name two copies of Ivo's part
`ink` and `paper`, keep an independent brief in each, and invite different
readers. After Ivo leaves she can make another copy from her own. Copying
never creates a link back to the author. A change to someone else's
definition cannot silently add a verb or change how Ada reads her mail.

I would make following a model an explicit choice. First try a versioned
set of public defaults on a shared object. Keep local overrides separate
from the last defaults, so clearing one shows the current default. Keep
facts, invitations and the controller local. A change to code that acts
for a person needs that person's consent. That experiment can use its own
part and messages without adding a parent lookup to every verb.

[The keeper](../../examples/wolves/) tries this with two creatures.
[RFD0076](RFD0076-what-a-wolf-inherits.md) explains which changes can
reach the whole pack, what each wolf keeps, and when delivery order
changes the outcome. Avatar installations still require an explicit
choice by their owner.

Consider a lamp. A library of models could publish a default glow and
a tank capacity. The lamp records how much oil remains. Changing the
default glow affects lamps that accepted live updates. Changing the
capacity must leave the oil accounted for. If a change would violate
an invariant, the lamp needs a way to decline it. Even a live follower
should accept only newer revisions of the model it currently follows.
An installation that detached and followed again needs a fresh subscription
so late messages from the previous one have no effect.

A part can also change how the wearer reads a notice. The feedback part
renders a press event as a numbered line of type. When Ada copies the
part, she can reread an earlier edition that way. The original message
stays available to Pica and to Ada. Renderers run in wearing order on
detached copies. Removing one restores the previous reading. This gives
people a way to compose their own interface without letting a renderer
edit history or speak for them.

Discovery reads declarations. A verb runs only when its receiver gets a
request. This means a visible action can still be refused. A preview that
calls arbitrary handlers would require stronger isolation and a way to
supply missing arguments. Keeping this distinction lets a client refresh
the view without executing any of the actions on offer.

A client may want a picture and a text description of the same print.
I would give the notice one identity, a documented value format, and
a useful text reading. The picture can be an optional rendition. Formatting
a floor plan as a picture loses its doors. A tool that attaches an exit
needs the original door reference. It cannot recover it from the picture
or from a description that names a nearby door. Keep presentation,
input validation, and permission to act separate.

## What a tool name means

The terminal saves the actions behind the menu it displayed. MCP lists a
tool for each visible action. The same field declarations produce the
schema and validate the message at the receiver. Both interfaces refer
to the same observed action.

An action key includes a verb, a receiver, an installation revision, and
both parties' visits. It is public and predictable. The receiver checks
the current controller, location, audience, and key again when the message
leaves the queue. A trip out and back, a revoked and restored invitation,
or a forgotten and relearned part invalidates the old selection. A tool key
is meaningful only within its world. It is unsuitable as a durable receipt.

A behavior and **the data it acts on** have separate versions. Two writers
can both see `compose`. Each supplies the revision they read. The press
accepts the first matching revision and refuses the second. An approval
names the resulting edition. A new draft clears the approval. Only the
author can print, and only once. These are application decisions.

A client's list changes only when its visible actions change. A new
private note does not invalidate a tool list. Each recipient has a
separate bounded history with a local cursor and a count of lost notices.
Presence and actions are separate too. A neighbor with no visible verbs
can arrive without changing the list. `avatar_look` refreshes presence.

## Why one cooperative world

A single writer can check co-location and freeze recipients in the same
turn. The actor runtime gives each receiver FIFO delivery, bounded queues,
and a chance to run. A synchronous call can step another actor first.
The host can also post several messages and step them explicitly. Session
attachment and part changes are host operations between turns. They take
effect even if an old request is waiting.

Separate processes have separate worlds. Two people who start two stdio
servers cannot meet. The shared host accepts two independent channels and
binds each before reading a frame. It can pair a terminal with MCP, or
MCP with MCP. No tool selects a different player. A slow reader can block
the supplied stream loop. A production host can drive the frame API with
its own output queues.

The host also needs a turn between one request and the next. Ultra limits
indirect calls to `effects(alloc)`. A host that advances a timer or searches
a navigation grid needs `trap` too. The [stream iterator](../../lib/avatar/stream.ultra)
yields to ordinary host code after each reply and before catalogue notices.
This keeps the declarations of avatar verbs small. A verb can ask for a
change without gaining access to a world, a route planner or another
participant's session. The one-call stdio server uses the same loop.

For a transfer I would start with a single owner of the decision. A key
can remember its holder, a proposed successor, and a release number.
Only the successor can accept. Until acceptance, the original holder
keeps the key. A handoff and a release reach the same mailbox in order.
A general move between two independently limited containers requires
more coordination. It belongs in a separate experiment.

For physical possession in a room, try storing the immediate location
of each item once, at the room. An inventory then lists items that name
that avatar as their container. The item can propose a transfer and the
recipient can refuse. The room checks the current location and capacity,
changes the placement, and records the event in the same turn. This
avoids three independent answers to who holds the key. If another room
has to accept an arrival, keep the old place reserved until the receiving
room settles that particular offer. A timeout alone cannot settle it.

The library trusts the host and native callbacks. It has no account
service, persistent history, concurrent writers, or cross-room transaction.
A notice records what an avatar was told during this process. A timeout
does not tell a client whether a request took effect. A real printing
service would have to reconcile that uncertainty before sending another
job.

## Next experiments from dap

I would try **recovery after a lost reply** first. It tests the seam
between a live encounter and a recorded commitment. The remaining ideas
can be tried independently.

| Experiment | Smallest useful test |
| --- | --- |
| Receipts and retries | Drop the connection after `pull` commits. Attach from a second device. Resolve the original intent to its receipt before offering another print. |
| Personal perspectives | Give Ivo one view of requests across the press and a lending desk. Keep each source's audience and cursor. Revoke one invitation and check that the other source stays usable. |
| Explicit handoff | Let Ada lend Pica the right to collect one edition until a deadline. Show Pica as the actor and Ada as the principal. Try it twice, then after revocation. |
| Outgoing work | Give the press a recorded delivery to a bindery that is offline. Show the difference between accepted, delivered, and refused. Recover after a crash between those steps. |

The [dap record and delivery model](https://github.com/generalbusiness-ai/dap/blob/66eba017a75388917d99760d5e93c914d634720f/docs/what-is-dap.md)
motivates the first and last experiments. They need durable evidence.
The existing rule and search proposals can help judge a request or explore
possible outcomes. This library can stand alone while those proposals
evolve.
