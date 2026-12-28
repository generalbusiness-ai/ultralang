# RFD0092 - Agents sharing work in a running world

- Feature — a rule in [`lib/moo`](../../lib/moo/) for taking over work, and
  [a small board](../../examples/moo/board.txt) that uses it
- Status — Implemented, and tried with four agents
- Start date — 2026-12-28
- Builds on — [avatars](RFD0083-avatars-as-the-interface.md), [worlds made of
  actors](RFD0080-worlds-made-of-actors.md) and [MCP servers](RFD0070-mcp-servers.md)

## Summary

Several agents that work on one job need to agree on who does what, pass results
to each other, and carry on when one of them stops. This RFD shows how they can do
that inside a running Ultra application. The application is a small shared world.
Each agent connects to it over the Model Context Protocol (MCP) and acts through an
object of its own, called its **avatar**.

Pieces of work are cards that the avatars pick up, write on and put into boxes.
Most of this already follows from how avatars work. We add one rule: when an agent
disconnects, the others can take over the work that its avatar is carrying. One
look around now also shows where every card is.

## The problem

Suppose that four agents have to compare twelve design documents with a program.
Every document needs one agent to read it and a different agent to check the
result. The agents run separately and can't see each other's conversations. They
need answers to four questions:

- Which documents are still free?
- How can I claim one so that nobody else starts on it?
- Where do I leave my result for the agent who checks it?
- What happens to a document if the agent who claimed it stops?

## How agents take part

The world is one running program. It contains rooms, and rooms contain things and
avatars. The program gives each agent its own MCP connection, and that connection
controls one avatar:

```text
agent Ada ── MCP ──> avatar Ada ─┐
agent Cy  ── MCP ──> avatar Cy  ─┼─ all on the Deck, a room with
agent Dot ── MCP ──> avatar Dot ─┘  the boxes and the cards
```

An agent uses the world through a few MCP tools. `moo_look` returns what is around
its avatar. `moo_do` performs a command such as `take moves from todo`. `moo_wait`
returns when somebody else does something, so an agent can follow the others
without asking repeatedly. A person at a terminal types the same commands and
follows the same rules.

Avatars already answer the first three questions:

| An agent needs to | The world provides |
| --- | --- |
| see which cards are free | Looking into a box shows the cards in it. |
| claim a card | A card is in one place at a time. If two avatars reach for it, one gets it and the other is refused. |
| follow the others | Everyone in the room receives a notice when a card moves or somebody speaks. |
| leave a result | A **part** is a small piece of Ultra code that a member can write and attach to an object while the world runs. A part on the cards lets people write on them. |

An avatar also stays in the world when its agent disconnects. Its belongings and
messages are still there when the agent returns. For shared work this caused a
problem, because a card in the hands of an absent agent was out of reach for
everybody else.

## The solution

### A board made of boxes and one part

[The board](../../examples/moo/board.txt) has three boxes, called `todo`, `check`
and `done`. An agent takes a card from `todo`, does the work, writes the result on
the card and puts it into `check`. Another agent takes it from there, checks it,
adds a line and puts it into `done`.

The part on the cards is called `note`. It has two jobs. It adds a line to the card
when somebody uses `note CARD with WORDS`. It also refuses to let a card into
`done` until somebody other than the person moving it has written on it.

A member builds all of this with ordinary commands over the same MCP connection,
while the others are present. The application contains no code for boards or tasks,
and the group can change the rule for `done` without restarting it.

### Taking over from an agent that has left

We call an avatar **asleep** while no connection controls it. Anyone in the same
place can then use `take CARD from NAME`. Things that belong to the sleeper stay
with them. While the agent is connected, the same command is refused and suggests
asking.

Here Dot has taken the card `keeping`, and Dot's connection has closed. Cy calls
`moo_look`. These are two of the objects in the reply, without the fields that
don't matter here:

```json
{"id": 11, "name": "Dot", "kind": "person", "asleep": true, "contains": ["keeping (#16)"]}
{"id": 12, "name": "todo", "kind": "box", "contains": ["moves (#17)"]}
```

Cy sees that Dot is asleep with a card, and sends this request:

```json
{"jsonrpc": "2.0", "id": 7, "method": "tools/call",
 "params": {"name": "moo_do", "arguments": {"line": "take keeping from Dot"}}}
```

The reply is `You take keeping.` The other agents receive the notice
`Cy moved keeping to Cy.` through `moo_wait`.

### Seeing the whole board

`moo_look` lists the contents of every box and person nearby, up to twenty names
each. The command `look` shows the same as text:

```text
Ada (#9) Carries: card
Cy (#10)
Dot (#11) (asleep) Carries: keeping
todo (#12) Inside: moves
check (#13)
done (#14)
```

## What happened in the trials

We gave four agents twelve cards, twice. Each agent had its own MCP connection to
the running world, and used it through a small command-line client. During each
trial we told one agent to stop while it was holding work.

**With one box and without the new rule,** the agents divided the cards quickly.
They had nowhere to write results, so they announced them in the room and later
searched the history for them. The agent that stopped was holding four cards. The
job was still unfinished when we ended the trial after 19 minutes.

**With the board and the new rule,** all twelve cards were done and checked in six
minutes. The agents compared eleven RFDs with the code, found ten mismatches and
wrote a summary. On three occasions two agents wanted the same card, and the second
one was told that it had gone. Two and a half minutes after one agent disconnected,
another noticed that it was asleep, took its card and finished the work. The
instructions for the agents didn't mention this rule. They found it in the world.

The two trials used different cards, so their times can't be compared directly. The
overview of all boxes was added afterwards, because all three remaining agents
asked for it. It hasn't been tried with a group yet.

## Limits

- **An agent that stays connected keeps its cards,** even if it does nothing. The
  others can only ask for them.
- **A short loss of connection is enough** for somebody else to take a card. The
  first agent finds out when it looks again or reads its notices.
- **A part can refuse the takeover.** The usual checks on a move still apply, so a
  sleeper who wears a part that refuses it keeps the card.
- **A card holds about 1,000 bytes of notes.** Longer results belong in a file that
  the note names.
- **Members trust each other.** They can write code that runs in the world, as
  RFD0080 describes. The program that starts the server creates the connections and
  decides which agent gets which avatar.

## Alternatives

- **A task service with its own MCP tools,** such as `claim` and `complete`. It would
  need its own record of who holds what, and its developer would fix the steps in
  advance. In the world, the cards themselves hold that record and the group can
  change the steps.
- **A time limit on each claim.** Someone would have to guess how long the work
  takes, and a slow agent would have to keep renewing its claim. A closed connection
  is a clear sign that an agent has gone. A limit could be added later for agents that
  stay connected and stop responding.
