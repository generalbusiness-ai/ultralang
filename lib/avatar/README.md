# In-world avatars

`use avatar` supplies a cooperative world of rooms, fixtures, and personal
actors. `use avatar/mcp` adds a Model Context Protocol server for one attached
avatar. Both use the same observations and actor mailboxes.

- [Office hours](../../examples/officehours/) is a small stdio server.
- [The print workshop](../../examples/workshop/) pairs a terminal with MCP or two MCP clients with each other.
- [The lookout](../../examples/wolves/) runs a keeper between frames to update two live creatures.
- [RFD0077](../../docs/rfds/RFD0077-avatars-as-the-interface.md) explains the ownership model and trade-offs.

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
| `avatar_mcp_handle server frame` | Handles one UTF-8 JSON-RPC message without its newline. Returns response or acknowledgment bytes, or 0 for silence. |
| `avatar_mcp_poll server` | Returns one pending catalogue change, or 0. A host drains this for each peer after a world change. |
| `avatar_mcp_stream session input output` | Binds an MCP endpoint to an input and output descriptor. |
| `avatar_stream session input output handler context` | Binds a different line interface. `handler(context, frame)` and optional `stream.poll(context)` return a fresh response or 0. |
| `avatar_serve peers after context` | Runs a vector of streams. The optional `after(context)` function runs between frames, before polling all peers. Zero disables it. |

Each stream has its own controller and descriptors. Multiple inputs must
support `kqueue` or `epoll`. Output descriptors must accept blocking writes.
EOF discards an incomplete line and detaches that player. The host owns
the descriptors. An I/O error ends the loop. The host handles cleanup.
The frame API leaves transport, polling, and detachment to the caller.

### Let the world act between frames

Use a server as an iterator when the host needs to call ordinary Ultra
functions, including functions with `effects(trap)`. The loop runs once
per complete input line, after answering it and before sending any changes
to the other clients. Several lines in one read still take separate turns.

```ultra
use avatar/mcp

fn host (s:AvatarSession) effects(io)
  server = avatar_mcp_server s
  if server == 0; return -1; end
  defer server.close
  for peer in server
    // Run other actors here. The sender is peer.session.
    if (avatar_player peer.session) == 0; return -1; end
  end
  return server.status
```

The loop body borrows the frame allocator. Copy anything that must outlive
the turn into longer-lived storage. `server.close` releases the poll set and
restores the previous allocator on early return. It leaves descriptors and
active controllers with the host. Normal EOF detaches its controller.
The loop ends with `server.status` equal to 0 on EOF or −1 on I/O failure.

## World and identity

| API | Result |
| --- | --- |
| `avatar_world capacity depth` | Creates an `AvatarWorld` with up to `capacity` objects, each with a mailbox of `depth` messages. Each avatar retains the latest `depth` notices. Limits are 65,536 objects and 4,096 entries per queue. |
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
`avatar_field` accepts `AVATAR_TEXT`, `AVATAR_INTEGER`, or `AVATAR_BOOLEAN`.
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

The handler sees `t.player`, `t.target`, `t.room`, `t.part`, `t.verb`, and `t.args`.
Its `t.numbers` and `t.strings` maps are private drafts for integer and byte
string properties. A callback keeps handles out of those maps.
`avatar_accept reply` commits both drafts. `avatar_refuse reason` discards
them. `avatar_tell reply message` also sends a private notice to the
receiving avatar. `avatar_announce reply message` sends to the room and
requires a shared verb with a room-wide audience. Replies stay with the
caller. Notices are data from participants.

`avatar_events session after` returns `items`, `through`, and `missed`.
Zero starts at the oldest retained notice. The next cursor is `through`.
`missed` counts notices lost since the supplied cursor. An out-of-range
cursor or retired session returns 0. Events carry the sender, receiver,
room, part, verb, original message, and the recipient's display text.

## MCP tools and limits

| Tool | Arguments | Result |
| --- | --- | --- |
| `avatar_look` | None | Local objects, presence, visible actions and their input schemas |
| `avatar_events` | `after` | Personal notices and cursor |
| `avatar_learn` | `action` and optional `name` | A fresh private copy of a portable part |
| `avatar_share` | `action`, `audience` | New audience for the wearer's part |
| `avatar_forget` | `action`, `confirm` set to `true` | Removal of a learned part |
| Current action key | Fields from its `inputSchema` | The receiver's reply |

The server supports the [2025-11-25 handshake](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
and [2026-07-28 discovery](https://modelcontextprotocol.io/specification/2026-07-28/server/discover).
The latter uses per-request metadata and tagged [list change subscriptions](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/subscriptions).
There are at most eight active listens per connection. The catalogue
fits one page by design for small worlds. Modern lists have private cache
scope and zero TTL. Look and events return structured content and JSON
text. An unknown tool returns JSON-RPC error -32602. Argument and handler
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
