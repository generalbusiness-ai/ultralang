# A world its inhabitants can build

`use moo` gives a host one shared, persistent actor world. The people in
it can make rooms, open exits, carry things, follow each other's models
and write Ultra parts. [Run the Observatory](../../examples/moo/) to try
it in a terminal or over MCP. [RFD0080](../../docs/rfds/RFD0080-worlds-made-of-actors.md)
explains the protocol and its limits.

**Use a private process with trusted members.** Parts are interpreted Ultra
with raw memory access. A current snapshot opens without calling a part.
Importing a v1 file runs historical commands, and timers can run code as
soon as service resumes. Keep files private and load only trusted worlds.

## Host interface

```ultra
use moo

fn visit () effects(io)
  w = moo_world 128 8
  if w == 0 || !(moo_join w 101 "Una") || !(moo_join w 202 "Scout"); return 1; end
  if !(moo_steward w 101); return 1; end
  a = moo_attach w 101
  b = moo_attach w 202
  if !(moo_do a "make bell").ok; return 1; end
  if !(moo_request a 1 "give bell to Scout").ok; return 1; end
  println (moo_do b "inventory").text
  reopened = moo_load (moo_save w)
  if reopened == 0; return 1; end
  again = moo_attach reopened 101
  return !(moo_request again 1 "give bell to Scout").repeated
```

| Operation | Contract |
| --- | --- |
| `moo_world capacity depth` | Create a world with 8 initial actors. Capacity is 8–1,000,000, including members. Depth is 1–4,096 and also bounds each avatar's notice history. |
| `moo_join w member name` | Enroll a unique positive host identity on the Deck. Return the object ID or 0. |
| `moo_steward w member` | Choose an enrolled member to own the Deck. Everyone can open ways from it. The steward can describe it, set its capacity and close ways there. |
| `moo_attach w member` | Return a session or 0. A fresh controller retires its predecessor. The host authenticates members. |
| `moo_disconnect s` | Release that controller. The avatar stays in the world, asleep. Others there can take what it carries, except its own things. |
| `moo_do s line` | Run one command and drain its mail. The reply has `ok`, `text` and `changed`. |
| `moo_request s number line` | Use 0 for an unnumbered command. Positive numbers start at 1 and advance on success. Repeating one of the last 256 accepted numbers with the same line returns its original text with `repeated` set and `changed` clear. |
| `moo_receipt s number` | Retrieve this member's earlier reply or 0. JSON-RPC IDs are separate. |
| `avatar_events s.seat after` | Read notices since a personal cursor, starting at 0. Keep `through` and check `missed`. |
| `moo_tick w instant` | Supply increasing logical seconds. `w.next_due` is the next deadline or zero. `moo_waiting w` reports pending reminders. |
| `moo_save w` and `moo_load bytes` | Capture a settled world or restore its state with no active controllers. Return 0 on failure. A v1 import sets `w.legacy` until stored. |
| `moo_load_capacity bytes reserve` | Load into a larger address space. Pass 0 to keep the recorded capacity. A smaller positive limit fails. |
| `moo_store w path first` | Use 1 to create an absent file exclusively. Use 0 to replace the last verified revision at the same path. |

Use the MOO protocol exclusively on this actor system. Keep the host's
world allocator alive throughout. Calls return reply data in the caller's
allocator. Service loops may reuse that space between turns. Each `remove`
or `close` retires an address permanently. Size capacity for the total
number issued, including types, exits and retired objects. To grow a file,
stop the writer, pass its bytes and the new limit to `moo_load_capacity`
and store the result at a fresh path. The ready queue reserves space for
all addresses. Mailboxes are allocated as actors are made.

`home` gets any member back to the starting room even if a part refuses
all movement. A Deck limit reserves an arrival place for every member.
Owners can repair or remove their objects by number from anywhere. For
example, `strip #13 of lock` works from outside the locked room. Physical
actions still require a local object.

### Serving participants

`use moo/server` adds `moo_client session path`, `moo_endpoint client input
output protocol` and `moo_serve peers`. Give each participant a private pair
of pollable descriptors or one duplex socket. The host retains ownership.
Provide exclusive access during writes. The server drains up to 128 KiB
of pending output per peer. It retires a failed or overflowing controller,
leaving the avatar, notices and receipts in place. Choose 1 for MCP or 0 for
terminal lines. All peers share the same world and path. Use a zero path
for in-memory service. Initialize a new file with `moo_store w path 1`
before serving. For an existing file, check `moo_load (file_read path)`
and stop if it fails.

A host with its own loop can call `moo_execute client request line` or
`moo_mcp_handle client frame` and drain `moo_mcp_poll client` for each
peer after every turn until it returns 0. Wake again by the earliest
nonzero `client.deadline` in monotonic nanoseconds. Keep the reminder clock
separate. Call `moo_live_time w` before a live timer turn so its notices can
carry UTC timestamps too. Stop on `w.failed`. One writer owns the save file.
A failed update leaves the previous save authoritative. After an interrupted
write, check that no server is running before setting aside a leftover
`.new` file. See [the recovery procedure](../../examples/moo/#keep-a-world).

### Personal observations

The [example client guide](../../examples/moo/#hear-the-room) describes
`moo.observation` over MCP Events and the `moo_wait` tool. All readers
use the same per-avatar history. The room determines who hears a notice
at delivery. A listener failure is private to the object's owner.
`avatar_event s.seat sequence` returns one detached rendering or 0 for a
retired seat or an unavailable position.

Action replies carry `observations` in `structuredContent`. The stream and
wait omit that turn for its initiator, including parts acting in response.
Another player's turn can trigger your own part and you will still hear it.
Clock turns have no initiating member. `moo_events` includes all three.
A served world samples UTC with `/bin/date` once and advances the sample
with monotonic time. If the sample fails, only the tools are available.
Pure simulations need no host clock. See [RFD0089](../../docs/rfds/RFD0089-hearing-the-room.md).

### Saving and time

`UltraMOO/3` saves state at a quiet boundary. Each store rewrites the whole
file, verifies the staged bytes and checks the previous file's digest.
It makes no fsync or power-loss guarantee. The file can include speech,
programs, private facts and numbered replies. Keep backups.

The diagnostic log keeps the latest 16 checkpoints. Each carries a digest
of the resulting state and up to 16 recent inputs from the batch. The
loader never reissues them. Versions 2 and 3 load directly. The version 1
importer replays a trusted historical log once.

Each member keeps their last 256 numbered replies and the highest accepted
number. An expired retry fails even if its command would now succeed. The
largest supported request number is 9,007,199,254,740,991. Read the
[storage design](../../docs/rfds/RFD0086-keeping-a-world.md) and
[its revision](../../docs/rfds/RFD0090-growing-a-world.md) for details.

A quiet tick changes only the running time. The next recorded change
includes elapsed time, and firing a reminder records the turn. A restart
resumes the last recorded logical second. The stopped interval and any
quiet seconds since the last saved change do not count towards a delay.

## Writing parts

```text
write chime with sound:text=ting,times:number=2 as turn_show t (fmt "{turn_setting t "sound"} x {turn_setting t "times"}")
make bell
fit bell with chime
set times of bell to 4
chime bell
```

A part belongs to its author and has one lowercase verb. Two people can
publish `chime`. A bare name chooses your own or, failing that, the unique
published one. Use `read chime by Una` and `fit bell with chime by Una`
when there is a choice. `withdraw chime` stops new fits of your edition.

Fit or wear to install the current edition. Refit to accept a rewrite.
A model's installations and settings reach its followers, subject to local
overrides. Facts are private to each receiver and author/verb pair.
Replacing an edition cancels its reminder. Changing authors or stripping
the part also removes its facts.

The optional `with` clause declares up to 16 comma-separated fields with
defaults. A new edition can omit the clause to keep them or repeat the
existing fields and add more. Keys belong to a part. The same word is
available on other objects. Direct fits must leave each field name unique
on the object. If a model later introduces a collision, use `chime.sound`
to choose. A part sees its own fields under their short names.

`about` is reserved for a description. Text permits up to 512 bytes on one
line, numbers are whole values from 0 to 999999999, and colours accept
`#rrggbb` or a name from [values.ultra](values.ultra). An `object` setting
holds an issued address such as `#9`. See [record types](#record-types)
for custom data. `turn_setting` returns the text form. MCP returns numbers
and records as JSON numbers and objects.

Write the body of `fn act (t:Turn) effects(alloc)`. The 4,096-byte source
limit and 20,000-unit interpreter budget apply to every part, including
`glow`. The budget counts instructions, register slots and 16-byte units
of VM allocation. Unsupported operations can fail at invocation. Failed
drafts publish no facts or reminders.

| Inside the part | Meaning |
| --- | --- |
| `t.this`, `t.who`, `t.input` | Object name, caller name and words after `with`. A wakeup uses the object's name as caller. |
| `t.id`, `t.actor`, `t.room` | Receiver, initiator and receiver's enclosing scene, as actor numbers. On a timer the receiver acts for itself. |
| `t.event` | Empty for direct calls, `say` for speech, `timer` for reminders and `move` for checks. `t.timer` is true on a reminder. |
| `t.now` | Logical seconds, starting at zero. |
| `turn_setting t "key"` | Effective setting or empty text. |
| `turn_get t "key"`, `turn_set t "key" value` | Read or propose a fact. A subsequent read sees the draft. `t.facts` is the pre-call snapshot. The `about` fact appears on inspection. |
| `turn_show t words` | Reply and post a notice in the room. |
| `turn_refuse t reason` | Discard the draft and tell a direct caller why. |
| `turn_do t line` | Request a command as this object, after acceptance. |
| `t.item`, `t.origin`, `t.destination`, `t.via` | Numbers for the moving object, source, destination and optional exit in a move check. |
| `turn_holds t "ticket"` | During a check, test the initiator's direct possessions by exact name or `#ID`. Use an ID to require a particular key. |
| `turn_after t seconds` | Replace a reminder with a delay from 1 to 86,400 seconds. Zero cancels it. Omit the call to leave a pending reminder alone. |

Each part can keep 128 facts per receiver. Keys are 1–128 bytes. Values
and messages are single lines of up to 1,024 bytes.

### A notebook that listens

```text
write recall on say as if t.event == "say"; turn_set t "about" (fmt "{t.who} said {t.input}"); return 1; end; return turn_show t (turn_get t "about")
make notebook
fit notebook with recall
drop notebook
say Look up
recall notebook
```

`on say` delivers speech to the room and its direct contents, including
offline avatars. A notebook in a box or a hand hears nothing. Listeners
cannot veto speech. `turn_show` emits a notice. Only explicit `say` actions
invoke listeners. A part's requested speech skips its own object. A
player's original speech still reaches their worn parts. A failed listener
sends the owner a private notice. The reason is included only when the
owner is in the same room, since it could quote the speech.
`look` identifies listeners. The [ballot](../../examples/moo/ballot.txt)
shows a part with a separate fact for each voter.

### Locks and requested commands

```text
make Loft like room
open up to Loft
write lock before move as if !(turn_holds t "key"); return turn_refuse t "Locked."; end; return 1
fit up with lock
make key
go up
```

Use `before move` wherever a part should check movement, including on
exits. A decorative lamp can sit on a door without blocking it. User-written
parts already fitted to exits in older files keep their former guard role
until stripped or replaced. Combine hooks as `on say before move`.
The exit, item, origin and destination check in that order before anything
moves. `t.input` describes the proposed action. `turn_refuse` or a failed
call stops it. Checks retain no fact, notice, timer or command, even if
the move succeeds. A member's `home` command bypasses the checks.

```text
write wander as if t.timer; return turn_do t "go out"; end; return turn_after t 3
make garden like room
open out to garden
make cat
fit cat with wander
drop cat
wander cat
```

A part can request `say`, `set FIELD of me to VALUE` and `clear FIELD of me`.
Movable actors can `go`. Boxes and tents can also `take`, `drop`, `put` and
`give`. Put them down before asking them to speak, travel or transfer goods.
A worn part can speak or walk as the wearer. An occupied tent can drive
itself. [Harbour](../../examples/moo/harbour.txt) shows how.

A command or clock turn has one shared allowance of 16 requested commands,
including requests from listeners. An invalid list discards that call's
draft. Valid requests run in order under ordinary world rules after the
part commits. A locked door can still refuse one. That refusal appears
in the room and in the caller's reply. Earlier actions stand. A numbered
retry never performs the requests again.

## Record types

```text
define picture with alt:text=untitled,width:number=0
define postcard like picture with tint:colour=green
write show with image:picture={} as turn_show t (turn_setting t "image")
make print
fit print with show
set image of print to {"alt":"Orion","width":640}
show print
extend picture with credit:text=unknown
types
```

A record holds up to 16 scalar fields. Values have an actor number and an
edition, shown as `#ID.EDITION`. A declaration resolves a type name once.
Extensions create new editions. Existing values keep their definitions,
even across a rename. To supply a compatible derived type, use its number
from `types`, for example `set image of print to #12.1 {"alt":"Sky"}`.
JSON must have unique, declared keys of the right type. Defaults fill
omissions. MCP includes the actual type in the object's `types` map.
Use `object` for a reference in a setting or a record. MCP represents
references as strings. For example, with Una at address 9 and Scout at 10,

```text
define portrait with maker:object=#9,subject:object=#10
write exhibit with image:portrait={} as turn_show t (turn_setting t "image")
make sketch
fit sketch with exhibit
set image of sketch to {"maker":"#10","subject":"#9"}
exhibit sketch
```

Use a canonical decimal address with no leading zeros. Future addresses,
stock prototypes and the clock cannot be named. Retiring an object leaves
its number reserved and the reference intact. A reference grants no extra
rights. If a pre-existing record type is called `object`, refer to its
edition by `#ID.EDITION` or rename it. This version has no media upload or
renderer.
