# RFD0083 - Avatars as the interface for people and agents

- Feature Name — `avatar`
- Status — Draft, with a working library in [`lib/avatar`](../../lib/avatar/)
- Start Date — 2026-12-26
- Builds on — [RFD0006](RFD0006-stackless-fibers-and-actors.md) (actors),
  [RFD0007](RFD0007-typed-actor-protocols.md) (typed actor protocols),
  [RFD0070](RFD0070-mcp-servers.md) (MCP servers)
- Continued in — [RFD0078](RFD0078-inheritance-for-actor-behavior.md) (inheritance),
  [RFD0079](RFD0079-recorded-rules-for-avatar-actions.md) (recorded rules)

## Summary

People and agents often work in the same application, but through separate interfaces.
People get pages, and agents get a list of tools. The developer decides in advance what
each of them contains, so a participant who wants to offer the others something new has
to wait for the next version of the program.

This RFD describes a library, `avatar`, in which the application is a small shared
world. Every participant controls one object in that world, called their **avatar**. The
actions that you can take at any moment are the ones that the objects and avatars around
you offer to you. While the program runs, you can copy behavior from another avatar,
adapt it, and choose who may use it. A person at a terminal, an agent that connects
through the Model Context Protocol (MCP) and a program in the same process all see the
same actions, and are refused for the same reasons.

The library is about 1,700 lines of Ultra. It adds no syntax and needs no change to the
compiler.

## The problem

Ada and Ivo share a print workshop. Ada composes a line of text, somebody else has to
approve it, and then Ada can print it. Today Ivo would like comments on the color of the
ink. He wants people to be able to read his question and send him a private answer.

A conventional application makes this difficult for three reasons:

- **The interface can't be changed by the people who use it.** Ivo can perhaps rearrange
  his own screen on a settings page. What he needs is a new way for *other people* to
  interact with him, and only the developer can add that.
- **People and agents have separate interfaces.** If Ada uses a web page and her
  colleague is an agent with a list of tools, each new feature has to be built twice. A
  permission check that is added in one place can be forgotten in the other.
- **The useful actions depend on the situation.** They change when somebody arrives,
  leaves, or shares something. A fixed list of tools offers an agent actions that will
  be refused, and leaves out the one that a colleague has just made available.

## The solution

We borrow an idea from
[LambdaMOO](https://lambda.moo.mud.org/pub/MOO/1.8.0p6/ProgrammersManual.html), a shared
world from 1990 in which each member acts through an object of their own, and commands
are found on the objects nearby. The library has a few concepts:

- A **world** contains **rooms**, and rooms contain **things** and **avatars**.
- An avatar belongs to one **member**. Whoever currently operates it is its
  **controller**, which may be a terminal, an MCP client or a program. When the
  controller disconnects, the avatar stays in the world and can still receive messages.
- A **part** is a piece of behavior that is installed on an object. It contains
  **verbs**, which are the actions it offers, and the properties that those verbs
  share. A part that only displays something needs no verbs.
- A **notice** is a message that an avatar has received.
- The **host** is the program that creates the world, authenticates members and defines
  the parts that are available.

In the [workshop example](../../examples/workshop/), Ivo wears a part called `feedback`.
The host defined it, and Ivo has filled in his question. This is what happens next:

1. Ada enters the room. Her list of actions now includes `brief`, which reads Ivo's
   question, and `respond`, which sends him a private note.
2. Ada likes the arrangement and copies the part. Her copy is private at first and has
   no question in it. She writes one about the title.
3. She shares her copy with Ivo, who now sees two new actions on Ada. Pica, a program
   that checks short lines, is in the same room and sees neither of them.
4. Ada walks to the bindery. Ivo loses the two actions, because they work only while
   both are in the same room. Ada still has her part and her question, and Ivo can
   follow her and answer.

Two participants have changed what they can do together. Nobody edited the program,
restarted it, or installed a new client.

### What it looks like in code

A host defines a part as a set of ordinary functions. This one is a doorbell, which lets
a visitor leave a message:

```ultra
use avatar

fn knock (t:AvatarTurn) -> AvatarDecision effects(alloc)
  return avatar_tell (fmt "Delivered.") (avatar_text t "message")

fn doorbell () -> AvatarPart effects(alloc)
  part = avatar_part (fmt "doorbell")
  part.portable = 1
  verb = avatar_verb part (fmt "knock") (fmt "Leave a private message.") AVATAR_SHARED (fn_ref knock)
  avatar_field verb (fmt "message") AVATAR_TEXT
  return part
```

`portable` allows other members to copy the part. The declared field is used twice: it
becomes the input schema of an MCP tool, and it is how the receiver validates the
message. A controller needs only three calls to take part in the world. `avatar_look`
lists who is here and what they offer, `avatar_call` performs one of those actions, and
`avatar_events` reads the notices that have arrived. The [library
reference](../../lib/avatar/README.md) describes these and the calls for hosts.

## How it works

### Every object is an actor

Each room, thing and avatar has its own mailbox in `lib/actor`, and all of them use the
same message protocol. They differ only in a few fields. A room is its own location, an
avatar has a member, and a thing has neither. The actor runtime delivers messages to
each receiver in order, limits the length of its queue and gives every receiver a turn.

An action always has two participants. The **player** is the avatar that asks, and the
**receiver** is the object whose verb runs. LambdaMOO makes the same distinction.
Between them, three separate decisions are made:

| Question | Who decides | Example |
| --- | --- | --- |
| Which actions can I see? | The world, from the location of both objects and from what has been shared | Ivo sees Ada's `respond`. |
| What happens when I use one? | The receiver, from its properties at the time when the message arrives | Ada closes her question after Ivo has looked and before his answer arrives, so the answer is refused. |
| What do I do next? | The controller | Pica reads a notice from the press and decides to approve the line. |

### A verb works on a draft

A verb receives a value that contains the player, the receiver, the room, the arguments,
and a copy of the properties of its part. It changes that copy and returns a decision.
If the verb accepts, the library saves the copy. If it refuses, the copy is discarded
and the player receives the reason. An accepted verb can also send a private notice to
the avatar that wears the part, or announce something to the whole room.

The verb has no reference to the world, to a session or to any other object, so it can
affect only its own part. The library fills in the sender of a notice from the message
that was delivered, which means that a verb can't make a notice appear to come from
somebody else.

### Listing the actions doesn't run them

`avatar_look` reads the declarations of the parts nearby and leaves the verbs alone.
Refreshing a menu therefore has no side effects. The consequence is that a visible
action can still be refused when it is used, because the verb may check something that
the list doesn't show.

The alternative is to run each verb on a copy and list only those that would succeed.
That gives a more precise list, but every refresh would then run every verb nearby. The
library would also have to guess values for the arguments.

### Copying and sharing a part

A copy contains the whole part, including the verbs that only its wearer may use. If Ada
could copy just `respond`, she would have no way to write a question. The copy starts
with empty properties and is visible only to its new owner. Ivo's question, his notes
and his invitations stay with Ivo.

An owner can share a part with one avatar, with everybody in the room, or with nobody.
Withdrawing an invitation stops any further use of the original. Copies that were
already made continue to work, and notices that were already delivered remain readable.

The same part can be installed several times under different names. In [office
hours](../../examples/officehours/), a tutor can wear two queues, each with its own
counter and its own visitors. Both offer `ask`, and the interface shows the name of the
part in front of the verb.

A copy has no connection to the original. If Ivo's part gained a new verb, Ada's avatar
would otherwise start offering something that she had never seen. RFD0078 describes how
creatures can follow the changes to a model, and why an avatar should do so only if its
owner agrees.

Sharing also has limits that protect the other objects in the room. The press belongs to
the room, so nothing that Ada wears can change who may approve a line.

### Choosing how to read a notice

A part can also contain a function that changes how its wearer reads notices. The press
announces a new line as structured data, and the feedback part shows it as "Edition 2 —
A Blue Hour". If several parts do this, they run in the order in which they are worn.

These functions work on a copy. The original notice stays available, and programs such
as Pica use that one. If the part is removed, earlier notices are shown in their
original form again.

### Making sure that a click means what was shown

A client shows a list of actions, and the person or agent chooses one some time later.
By then, Ada may have replaced her part with another that has the same name. Each action
therefore has a key that identifies the verb, the receiver, the particular installation
of the part, and the current visit of both avatars to the room.

The receiver compares the complete key when the message leaves the queue. A key stops
working if somebody has left and come back, if an invitation was withdrawn and given
again, or if the part was removed and copied again. A verb can also retire its offers
by setting `renew` on an accepted decision. When Ivo changes his question, an answer
that Ada wrote to the old one can no longer land on the new one.

A key says which *action* was meant. The *data* needs its own check. If Ada and Ivo both
compose a new line for the press, each supplies the number of the edition that they
started from. The press accepts the first and refuses the second, because the edition
has changed. An approval also names an edition, and a new edition clears it.

### Two ways to show an agent the same actions

The library uses [`pkg/mcp`](../../pkg/mcp/) to serve one avatar per connection.
By default each action key names a tool. A client can subscribe to changes to its
own list. If Ivo shares a part with Ada, another person in the room hears nothing.
The server marks discovery and lists private, with a cache lifetime of zero.

With forty objects offering four actions each, a client sees 165 tools even before
any of the actions have receipts. An agent can instead use a fixed set of seven.
It calls `avatar_look`, optionally naming one object, then passes the chosen key and
arguments to `avatar_call`. In the [test](../../lib/avatar/mcp_tests.ultra) the
fixed list stays under 4 KB as all 160 actions appear. Both ways use the same
mailbox, permission checks and argument limits.

### One world in one process

All of the objects in a world are handled by one thread, which lets it check that two
avatars are in the same room and deliver a notice to everybody there in a single step.
Several controllers can connect to the same process, for example one terminal and one
MCP client. Each connection is bound to a member before the first message is read, so a
client can't claim to be somebody else.

A verb is limited to `effects(alloc)`. The host can also read a clock or find a
route across a map. It gets a turn after each message and can ask for regular
turns while the room is quiet.

```ultra
server = avatar_mcp_server session
if server == 0; return -1; end
defer server.close
server.tick = 1000
for peer in server
  // A zero peer means a second has passed. Otherwise peer.session sent a line.
end
```

In the [wolves example](../../examples/wolves/), the keeper, Ash and Birch each
have a mailbox. Scout can ask the keeper to change the model, offer Birch a ration
and follow Ash. Only Scout receives Ash's reports. In `--live` mode both wolves'
clocks advance even if Scout says nothing.

## Limits

- **The host supplies rooms, objects and code.** Members can copy, configure and share
  parts. In the [rulebook](../../examples/rulebook/) they can also write named rules
  for a creature. They can't create a room or install code over MCP.
- **A fixed list still needs a fresh view.** Moving or changing an invitation can
  invalidate an action key. A client using `avatar_call` has to look again.
- **The world exists only in memory.** Its state is lost when the process ends. Each
  avatar keeps a limited number of notices and reports how many were dropped.
- **Only recorded commands have receipts.** RFD0079 describes how a sender can check
  whether such a command took effect, even after losing the invitation.
- **A client that stops reading is disconnected.** The supplied loop keeps up to 128 KiB
  of unsent output for each client, so a slow one doesn't delay the others. RFD0084
  describes this.
- **The host and its functions are trusted.** A portable part must also be safe in the
  hands of a new owner, so its functions can't contain a secret or act for a particular
  account.

Looking and calling go through all of the objects in the world. On an Apple M5 Max, a
world with 1,000 rooms and 10,000 things needs 20 µs to list the actions in one room and
2 µs to perform one. An index of the objects in each room would remove this cost if
worlds become much larger. A world can contain up to 1,000,000 objects. In this test, each
one took about 6 KB.

## Alternatives

- **Define a tool in advance for each possible verb.** This works for a small,
  predictable vocabulary. It would make a new part depend on a change to the server.
- **Let verbs be inherited from a parent object, as in LambdaMOO.** A change by the
  owner of the parent would then take effect immediately on the avatars of other people,
  including code that acts in their name. Copying keeps that decision with the wearer.
- **Give every client its own process.** This is how a stdio server usually works, but
  the participants would then be in separate worlds and couldn't meet.
- **Run host code in a callback instead of a loop.** Ultra limits functions that are
  called through a reference to `effects(alloc)`, so a callback couldn't advance a timer
  or search a path. The library offers a callback as well, for hosts that don't need
  this.

## Open questions

- **Who decides about moving an object?** We suggest that a room stores the location of
  each item in it, so that there is a single answer to who holds a key. The receiver of
  a key can refuse it, and the room then makes the change in one step. A move between
  two rooms needs an offer that the second room accepts or declines, and the first room
  has to keep the place until it knows the answer.
- **How should a notice carry a picture?** A client may want an image and a description
  of the same event. The original data has to stay available alongside both. A floor
  plan that has been turned into a picture no longer says which exits it contains, and a
  tool that adds a door needs to know.
- **How can one member act for another?** Ada might allow Pica to collect one edition
  until a certain time. The press should then record that Pica acted, and that it was
  for Ada.
- **How should a member combine requests from several places?** Ivo might want a single
  view of what the press and a lending desk are asking of him. Each source would keep
  its own audience, and revoking one should leave the other usable.

## Prior work

The [LambdaMOO programmer's
manual](https://lambda.moo.mud.org/pub/MOO/1.8.0p6/ProgrammersManual.html) describes how
a command is matched to a verb on the player, the room or an object, and separates the
player from the object whose verb runs.
[Cobot](https://www.cis.upenn.edu/~mkearns/papers/cobot.pdf) was a software participant
in LambdaMOO that people talked to like any other member.

[dap](https://github.com/generalbusiness-ai/dap/blob/66eba017a75388917d99760d5e93c914d634720f/docs/what-is-dap.md)
judges each request against the current scope of the caller, and its [MCP
catalogue](https://github.com/generalbusiness-ai/dap/blob/66eba017a75388917d99760d5e93c914d634720f/packages/mcp/src/catalogue.ts)
is derived from the definitions that the caller can use. This library applies both ideas
to objects that participants can change.
