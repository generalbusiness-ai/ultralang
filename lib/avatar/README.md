# In-world avatars

`use avatar` supplies a cooperative world of rooms, fixtures, and personal
actors. `use avatar/mcp` adds a Model Context Protocol server for one attached
avatar. Both use the same observations and actor mailboxes.

- [Office hours](../../examples/officehours/) is a small stdio server.
- [The print workshop](../../examples/workshop/) pairs a terminal with MCP or two MCP clients with each other.
- In [the wolves example](../../examples/wolves/), Scout talks to Ash, Birch and the keeper as time passes between requests.
- In [the Observatory](../../examples/moo/), inhabitants build rooms and objects through [moo](../moo/). The MOO uses the same actors, sessions and transport with its own message protocol.
- [The press](../../examples/press/), [the recorded keeper](../../examples/lookout/) and [the rulebook](../../examples/rulebook/) give senders receipts.
- [RFD0083](../../docs/rfds/RFD0083-avatars-as-the-interface.md) explains the ownership model and trade-offs.

A person or program controls an object in a room. That object is their
avatar. It wears parts. A part can offer actions, give notices a personal
reading, or do both. Install the same part under two names to get two
independent sets of properties and invitations.

1. Look with `avatar_look session`.
2. Choose an action from that view. Pass its key and arguments to `avatar_call`.
3. Read notices with `avatar_events session after`. Save `through` as your next cursor.

That is the entire interaction loop. The host supplies rooms, identities
and part definitions. People decide what to wear, copy and share.

## Server entry points

After authenticating the member and calling `avatar_attach`, serve the
attached avatar on standard input and output.

```ultra
use avatar/mcp

fn serve_member (session:AvatarSession) -> i64 effects(read,write,alloc,io,trap)
	return avatar_mcp_stdio session
```

| API | Contract |
| --- | --- |
| `avatar_mcp_stdio session` | Runs a blocking stdio server until EOF. Returns 0 on success or -1 on failure. |
| `avatar_mcp_server session` | Opens an iterable stdio server for a host that acts between frames. |
| `avatar_server peers` | Opens the same loop over several streams. Returns 0 for a retired or repeated controller, conflicting descriptors, or a failed poll setup. |
| `avatar_mcp session` | Returns an `AvatarMcp` for the current controller. A retired session returns 0. |
| `avatar_compact_mcp session` | Returns a peer with seven fixed tools. Use `peer.stdio`, `peer.server` or `peer.stream input output` with either kind of peer. |
| `avatar_mcp_handle server frame` | Handles one UTF-8 JSON-RPC message without its newline. Returns response or acknowledgment bytes, or 0 for silence. |
| `avatar_mcp_poll server` | Returns one pending catalogue change, or 0. A host drains this for each peer after a world change. |
| `avatar_mcp_exchange peer frame projection` and `avatar_mcp_changes peer projection` | Reuse the authenticated transport for a host with its own `tools`, `invoke(call)` and `offer_keys` methods. The keys describe visible actions for change notifications. |
| `avatar_mcp_stream session input output` | Binds an MCP endpoint to an input and output descriptor. |
| `avatar_stream session input output handler context` | Binds a different line interface. `handler(context, frame)` and optional `stream.poll(context)` return a fresh response or 0. |
| `avatar_channel session input output` | Read `stream.frame` inside the server iterator and answer with `stream.send line`. The frame expires at the next turn. An oversized frame yields a zero value. |
| `avatar_serve peers after context` | Runs a vector of streams. The optional `after(context)` function runs between frames, before polling all peers. Zero disables it. |

Each stream has its own controller and descriptors. Multiple or timed inputs must
support `kqueue` or `epoll`. Give each client an independent pipe, terminal
or socket. The server needs exclusive use of the output during a write.
`io_try_write fd bytes` temporarily selects nonblocking mode, returning the
byte count, −2 for a full pipe and −1 on failure. The server retains the
unwritten suffix and polls for space. A closed output or more than 128 KiB
of pending output detaches only that controller. Read `avatar_events` on
reconnect to catch up. A poll set failure still stops the server.

Input EOF discards an incomplete line, drains queued replies and detaches
the controller. The host retains ownership of the descriptors and closes
them. The streaming server targets the native macOS and Linux proof hosts.
The frame API leaves transport, polling, and detachment to the caller.

### Let the world act between frames

Use a server as an iterator when the host needs to call ordinary Ultra
functions, including functions with `effects(trap)`. The loop runs once
per complete input line, after answering it and before sending any changes
to the other clients. Several lines in one read still take separate turns.
Set `server.tick` in milliseconds before entering the loop to get timer
turns even on a silent or partially written input. Zero disables the timer.
The [MCP clock](../../pkg/mcp/stdio.ultra) coalesces missed turns.

```ultra
use avatar/mcp

fn host (s:AvatarSession) effects(io)
  server = avatar_mcp_server s
  if server == 0; return -1; end
  defer server.close
  server.tick = 1000
  for peer in server
    if peer == 0
      // A timer turn. Advance other actors here.
      continue
    end
    if (avatar_player peer.session) == 0; return -1; end
  end
  return server.status
```

The loop body borrows the frame allocator. Copy anything that must outlive
the turn into longer-lived storage. `server.close` releases the poll set and
restores the previous allocator on early return. It leaves descriptors and
active controllers with the host. Normal EOF detaches its controller.
The loop ends with `server.status` equal to 0 on EOF or −1 on I/O failure.

A host that multiplexes MCP Events or delayed reads can set
`server.deadline` to the next monotonic nanosecond deadline. A yield of
zero can then mean a required poll. Test `server.ticked` before advancing
a simulation clock. The [MOO server](../moo/server.ultra) uses both.

## World and identity

| API | Result |
| --- | --- |
| `avatar_world capacity depth` | Creates an `AvatarWorld` with up to `capacity` objects, each with a mailbox of `depth` messages. Each avatar retains the latest `depth` notices. Limits are 1,000,000 objects and 4,096 entries per queue. The ready queue reserves space for the address range. Each new actor gets its own mailbox when spawned. |
| `avatar_room world name` | Creates a room and returns its positive ID. |
| `avatar_thing world name room` | Creates a fixed object in the room. |
| `avatar_exit world from to name` | Adds a named one-way movement verb to the source room. |
| `avatar_join world member name room` | Creates a personal actor. The host supplies a unique positive member number. The result is a public object ID. |
| `avatar_attach world member` | Returns a new `AvatarSession`. Its `me` field holds the public object ID. The previous session immediately loses control. |
| `avatar_detach session` | Retires the current controller. Its avatar, parts, and notices stay in the world. |

Creation and attachment return 0 on failure. Mutations return 1 on success
and 0 on refusal. Object names are 1–128 UTF-8 bytes. The host owns all
Ultra handles, functions, and member numbers. It authenticates before
attachment. Neither the MCP client name nor a tool argument identifies
the player.

## Behavior and sharing

`avatar_part name` creates an empty definition. A part holds verbs that share
one set of properties on a receiver. Each installation snapshots the
definition. Part, verb, and field names match `[a-z][a-z0-9_]{0,31}`.
Part names are unique on an object. Verb names are unique within a part.
Two parts can both offer `ask`. See the [two-queue test](../../examples/officehours/tests/suite.ultra).

```ultra
fn knock (t:AvatarTurn) -> AvatarDecision effects(read,write,alloc)
	return avatar_tell (fmt "Delivered.") (avatar_text t "message")

fn doorbell () -> AvatarPart effects(read,write,alloc)
	part = avatar_part (fmt "doorbell")
	part.portable = 1
	verb = avatar_verb part (fmt "knock") (fmt "Leave a private message.") AVATAR_SHARED (fn_ref knock)
	avatar_field verb (fmt "message") AVATAR_TEXT
	return part
```

`avatar_verb` takes a trusted `fn_ref` with the signature above and 1–512
bytes of UTF-8 help. `AVATAR_PRIVATE` restricts a verb to its wearer.
`AVATAR_SHARED` makes it available to the part's audience.
`avatar_field` accepts `AVATAR_TEXT`, `AVATAR_INTEGER`, `AVATAR_BOOLEAN` or
`AVATAR_OBJECT`. The last checks the outer object. Its receiver checks the contents.
Fields added this way are required. Arguments are one UTF-8 JSON object
of at most 8,192 bytes. Duplicate names and additional fields fail.
Integers are decimal signed 64-bit literals without fractions or exponents. `avatar_number`
also reads booleans as 0 or 1.

| Operation | Scope |
| --- | --- |
| `avatar_install world id part` | Adds a part of shared verbs to a room or fixture. |
| `avatar_wear session part` | Adds a private installation to the current avatar. |
| `avatar_named part name` | Makes an independent definition. Add verbs to it or install it as is on any object. |
| `avatar_share session part_name audience` | Changes the audience of all shared verbs in the part. Owner-only verbs stay private. |
| `avatar_share_action session key audience` | Requires a current shareable action on this avatar. Suitable for a saved menu. |
| `avatar_learn session key` | Copies a visible portable part. The copy starts private, with empty properties. |
| `avatar_learn_as session key name` | Uses a fresh local name. The source can be a portable part you already wear. |
| `avatar_forget session key` | Deletes one learned part with its properties. Already delivered notices remain. |
| `avatar_remove session part_name` | Host API to remove a personal installation by name, including a host-supplied one. |

`AVATAR_SELF` is -1. `AVATAR_HERE` is 0 and includes anyone in the wearer's
current room. A positive audience is one other avatar in the room. A grant
travels with the wearer, but only works while the parties are together.
Changing the audience invalidates old keys. A portable part can be copied
again by any viewer of a shared verb. Portable callbacks must be safe to
give to another owner. A name is local to the wearer. Each copy uses the
new name in `t.part` and in its notices. A duplicate name fails without
changing the existing installation.

## Personal readings

`avatar_event session sequence` reads one retained notice as a detached,
rendered copy. It returns 0 outside that member's retained window. A host
can supply `initiated` (the actor responsible for the turn) and `utc_ms`
(the occurrence time in Unix milliseconds) when delivering an event.
Both fields default to zero. The host decides which fields to expose.

A part can supply an optional `render` function. It receives a detached
notice and returns display text or zero to leave the text alone. Parts
run in wearing order whenever the avatar reads its notices. Each sees
the original `e.message` and the previous part's `e.text`. Invalid UTF-8
also leaves the text alone. The host can install a part with just a renderer
on an avatar with `avatar_wear`. Copying and sharing require a verb.

```ultra
fn echo (e:AvatarEvent) -> bytes effects(read,write,alloc)
	if e.broadcast == 0; return 0; end
	line = e.text
	return fmt "From the room — {line}"

fn captions () -> AvatarPart effects(read,write,alloc)
	part = avatar_part (fmt "captions")
	part.render = fn_ref echo
	return part
```

Removing a part also removes its effect on earlier messages the next
time you read them. Keep authorization and automation tied to the original
fields. A renderer supplies no evidence that a particular event happened.

## Calls and notices

`avatar_look session` returns an `AvatarView` with `me`, `here`, `faces`,
and `actions`. Each action includes the target ID and label, part, verb name,
help, fields, and current key. `avatar_find view target name` returns a
unique visible match or 0. `avatar_find_in view target part name` chooses
one part explicitly. Views are detached snapshots. Keep the key behind
a menu item until the user clicks it. If it expires, ask them to choose again.

`avatar_call session action.key arguments` returns an `AvatarTicket` with
`status` and `reply`. The asynchronous form, `avatar_send`, can return
`AVATAR_PENDING`. Each `avatar_step world` processes one message and returns
1, or returns 0 if idle. Both paths check current visibility at admission
and delivery. A synchronous call can process earlier messages.

| Status | Meaning |
| --- | --- |
| `AVATAR_OK` | The receiver accepted the draft. |
| `AVATAR_REFUSED` | The verb refused the request. |
| `AVATAR_UNAVAILABLE` | The session or action is stale, missing, or inaccessible. |
| `AVATAR_INVALID` | The arguments failed validation. |
| `AVATAR_BUSY` | The receiver's mailbox is full. |
| `AVATAR_BROKEN` | The handler returned an invalid decision or delivery failed internally. |

The handler sees `t.player`, `t.target`, `t.room`, `t.part`, `t.verb`, the
offered key `t.action` and `t.args`.
Its `t.numbers` and `t.strings` maps are private drafts for integer and byte
string properties. A callback keeps handles out of those maps.
`avatar_accept reply` commits both drafts. `avatar_refuse reason` discards
them. `avatar_tell reply message` also sends a private notice to the
receiving avatar. `avatar_announce reply message` sends to the room and
requires a shared verb with a room-wide audience. Replies stay with the
caller. Notices are data from participants. Set `decision.renew = 1` to
retire the installation's action keys on acceptance, as the workshop does
when the question changes.

`avatar_events session after` returns `items`, `through`, and `missed`.
Zero starts at the oldest retained notice. The next cursor is `through`.
`missed` counts notices lost since the supplied cursor. An out-of-range
cursor or retired session returns 0. Events carry the sender, receiver,
room, part, verb, original message, and the recipient's display text.

## When a reply matters later

For a decision such as printing an approved edition, attach a
[typed rule](../chain/) to a part. See the complete
[press](../../examples/press/room.ultra) and
[two-person editor](../../examples/rulebook/room.ultra).

1. Call `r = avatar_record part root (fn_ref trial)` with a genesis entry.
   The function `trial(id, state, request, facts)` calls
   `(chain_versions<S>).trial id state request facts`. Each installation
   receives a fresh history. Copies start at the same initial state.
2. Declare `avatar_command part name help access (fn_ref encode)`. Its
   encoder takes an `AvatarTurn` and returns the command bytes used by
   the rule. Validation happens first. The library adds a required
   integer `request`. To require the version the author saw, also declare
   the integer `basis`. The owner resolves it to the corresponding entry.
3. The owner binds the authenticated member with `avatar_identity` and
   records the verb name as the observation. It accepts at most one
   room notice. Set `r.room` to its expected destination digest and use
   a shared verb with a room-wide audience. Set `r.explain` to a function
   reference that translates a refusal code to text if needed.

Ordinary verbs on that part receive copies in `t.rule` and `t.state`
and the current `t.version`. They can present a status without recording
a command. The host can inspect the latest committed snapshot with
`avatar_entry world target part` and catch up in order with
`avatar_entry_at world target part version`, starting at version zero.

In `avatar_look`, a command has `record`, `version` and `lastRequest`
(`action.last` in Ultra). Start each member at request 1 for each record.
Only acceptance spends the number. Repeat the same command, including
its original basis, to get the same receipt without resending a notice.
To recover a reply after losing an invitation, use
`avatar_receipt session record request`. Only the sender can read it.
A new controller for that member can still read it after removal of the
part. The world retains these receipts in memory for its lifetime.

## MCP tools and limits

| Tool | Arguments | Result |
| --- | --- | --- |
| `avatar_look` | Optional `object` ID | Local objects, presence, visible actions and their input schemas |
| `avatar_events` | `after` | Personal notices and cursor |
| `avatar_learn` | `action` and optional `name` | A fresh private copy of a portable part |
| `avatar_share` | `action`, `audience` | New audience for the wearer's part |
| `avatar_forget` | `action`, `confirm` set to `true` | Removal of a learned part |
| `avatar_receipt` | `record` and `request` | Your original receipt |
| `avatar_call` in compact mode | `action` and `arguments` | The receiver's reply |
| Current action key in the default mode | Fields from its `inputSchema` | The receiver's reply |

The default catalogue adds `avatar_receipt` when the member sees a
recorded command or has a receipt. The compact catalogue always includes
it. In compact mode use `avatar_look` to refresh the available actions.
The seven tool names stay fixed across moves and invitation changes.

The server uses [`pkg/mcp`](../../pkg/mcp/) for its four session revisions
through the [2025-11-25 handshake](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
and [2026-07-28 discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover).
The latter uses per-request metadata and tagged [list change subscriptions](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/subscriptions).
There are at most eight active listens per connection. The catalogue
fits one page by design for small worlds. Modern lists have private cache
scope and zero TTL. Look and events return JSON text, plus structured
content from 2025-06-18 onward. An unknown tool returns JSON-RPC error -32602. Argument and handler
refusals return `isError`. Frames above 16,384 bytes fail. Standard output
contains only newline-delimited JSON-RPC.

The world is single-writer and lives for the process. The stream loop
reuses temporary storage after each frame. Host callbacks retain data
only in their own longer-lived allocator. World state, learned definitions,
posted messages, and notices have separate storage. Standalone calls
allocate results in the caller's allocator. Asynchronous tickets and
their arguments live in world storage. Long-running hosts should bound
those lifetimes or use synchronous calls with reusable request storage.
Each new name can add a live installation. Hosts decide how many copies
to allow. Large frames and catalogues can increase the high-water mark.
There is no general collector, durable storage, callback sandbox, HTTP
listener, or account service.
