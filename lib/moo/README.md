# A world its inhabitants can build

`use moo` gives a host one shared, persistent actor world. The people in
it can make rooms, open exits, carry things, follow each other's models
and write Ultra parts. [Run the Observatory](../../examples/moo/) to try
it in a terminal or over MCP. [RFD0080](../../docs/rfds/RFD0080-worlds-made-of-actors.md)
explains the protocol and its limits.

**Use a private process with trusted members.** Parts are interpreted Ultra
with raw memory access. Loading a save runs the recorded programs again.
Keep the file private and load only trusted histories.

## Host interface

```ultra
use moo

fn visit () effects(io)
  w = moo_world 128 8
  if w == 0 || !(moo_join w 101 "Una") || !(moo_join w 202 "Scout"); return 1; end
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
| `moo_world capacity depth` | Create a world with 8 initial actors. Capacity is 8–65,536, including members. Depth is 1–4,096 and also bounds each avatar's notice history. |
| `moo_join w member name` | Enroll a unique positive host identity on the Deck. Return the object ID or 0. |
| `moo_attach w member` | Return a session or 0. A fresh controller retires its predecessor. The host authenticates members. |
| `moo_disconnect s` | Release that controller. The avatar stays in the world. |
| `moo_do s line` | Run one command and drain its mail. The reply has `ok`, `text` and `changed`. |
| `moo_request s number line` | Use 0 for an unnumbered command. Positive numbers start at 1 and advance on success. Repeating an accepted number and exact line returns its original text with `repeated` set and `changed` clear. |
| `moo_receipt s number` | Retrieve this member's earlier reply or 0. JSON-RPC IDs are separate. |
| `avatar_events s.seat after` | Read notices since a personal cursor, starting at 0. Keep `through` and check `missed`. |
| `moo_tick w instant` | Supply strictly increasing logical seconds. `moo_waiting w` reports pending reminders. |
| `moo_save w` and `moo_load bytes` | Capture a settled world or reconstruct it with no active controllers. Return 0 on failure. |
| `moo_store w path first` | Use 1 to create an absent file exclusively. Use 0 to replace the last verified revision at the same path. |

Use the MOO protocol exclusively on this actor system. Keep the host's
world allocator alive throughout. Calls return reply data in the caller's
allocator. Service loops may reuse that space between turns.

### Serving participants

`use moo/server` adds `moo_client session path`, `moo_endpoint client input
output protocol` and `moo_serve peers`. Give each participant a private pair
of blocking descriptors with a pollable input. Choose 1 for MCP or 0 for
terminal lines. All peers share the same world and path. Use a zero path
for in-memory service. Initialize a new file with `moo_store w path 1`
before serving. For an existing file, check `moo_load (file_read path)`
and stop if it fails.

A host with its own loop can call `moo_execute client request line` or
`moo_mcp_handle client frame` and drain `moo_mcp_poll client` for each
peer after every turn. Stop on `w.failed`. One writer owns the save file.
A failed update leaves the previous save authoritative. After an interrupted
write, check that no server is running before setting aside a leftover
`.new` file. The journal records the full history. There is no fsync or
automatic compaction.

## Writing parts

```text
write chime with sound:text=ting,times:number=2 as turn_show t (fmt "{turn_setting t "sound"} x {turn_setting t "times"}")
make bell
fit bell with chime
set times of bell to 4
chime bell
```

A part has one lowercase verb. Only the author can publish another edition.
Fitting or wearing installs the current edition. Refit to accept a rewrite.
A model's installations and settings reach its followers, subject to local
overrides. Each object has separate facts for each part. Replacing a part
keeps its facts and cancels its reminder. Stripping it removes both.

The optional `with` clause declares up to 16 comma-separated fields. A
field name belongs to one part across the world. The declaration stays fixed
across editions. `about` is reserved for a description. Text permits up to
512 bytes on one line, numbers are whole values from 0 to 999999999, and
colours accept `#rrggbb` or a name from [values.ultra](values.ultra).
`turn_setting` returns the text form. MCP returns numbers as JSON numbers.

Write the body of `fn act (t:Turn) effects(alloc)`. The 4,096-byte source
limit and 20,000-unit interpreter budget apply to every part, including
`glow`. The budget counts instructions, register slots and 16-byte units
of VM allocation. Unsupported operations can fail at invocation. Failed
drafts publish no facts or reminders.

| Inside the part | Meaning |
| --- | --- |
| `t.this`, `t.who`, `t.input` | Object name, caller name and words after `with`. A wakeup uses the object's name as caller. |
| `t.event` | Empty for direct calls, `say` for speech and `timer` for reminders. `t.timer` is true on a reminder. |
| `t.now` | Logical seconds, starting at zero. |
| `turn_setting t "key"` | Effective setting or empty text. |
| `turn_get t "key"`, `turn_set t "key" value` | Read or propose a fact. A subsequent read sees the draft. `t.facts` is the pre-call snapshot. The `about` fact appears on inspection. |
| `turn_show t words` | Reply and post a notice in the room. |
| `turn_refuse t reason` | Discard the draft and tell a direct caller why. |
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
cannot veto speech. Their notices never trigger another round of listeners.
`look` identifies listeners. The [ballot](../../examples/moo/ballot.txt)
shows a part with a separate fact for each voter.
