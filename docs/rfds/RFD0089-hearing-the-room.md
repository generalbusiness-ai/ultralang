# RFD 0089 · Hearing the room

## Decision

A member should hear what happened in their room without repeatedly asking for a description. Serve the same personal history through MCP Events, a waiting tool and the terminal. Keep the raw history tool for inspection. One occurrence can reach several people, but each has an independent sequence and retention window.

Use [the Events extension](RFD0088-mcp-events.md) when the client supports it. A client with only ordinary tools can wait for the same observations. This follows the pattern used by Woo, where a call reports its effects and a wait reports other turns.

## Who hears what

The world already appends notices to the avatars present at the instant of delivery. A move can change that audience between the departure and the arrival. Subscribing to the avatar follows its location without giving a client access to a room it left. Old notices stay readable by their original recipients. The player in a tent hears the tent.

Record the actor that initiated the entire turn, including actions requested by parts. Use zero for an autonomous turn. A spoken line from Una can make Scout's parrot answer. Una sees both observations on her action reply. Scout gets both through the feed, even if the part is worn on Scout's own avatar. Both can hear a later alarm. A repeated request returns its old text and causes no second speech or notification.

A part's explicit `say` skips that automatic speaker when dispatching listeners. A player can still speak to a worn part. The shared limit of 16 requested actions bounds two parrots answering one another. A listener that fails cannot veto the original speech. Send a private notice to the owner of the receiver, including the reason only if the owner could hear the speech. The refusal itself may quote the input.

## One history and two ways to resume

`moo.observation` has one optional filter, `verb`. A client may use `say` for speech alone. The payload identifies sequence, room, player, target, verb and privacy and carries the avatar's rendering as text. Treat participant text as untrusted data. The client can resume with a cursor on either `events/stream` or `events/poll`. A cursor binds a log identity, member address, event type, filter and position. Changing any of these requires a fresh subscription.

The host supplies UTC occurrence time separately from the simulation's logical clock. The file host takes one UTC sample and uses elapsed monotonic time thereafter. A process without a usable sample offers the tools alone. Pure simulations can leave timestamps unset. Never make up a timestamp for older history. An unstamped record advances the lower bound of the Events window. The raw history stays available.

`moo_wait` uses the avatar's integer sequence. Its default starting position is the end at connection time. An explicit `after` permits reconnection or a reread. The reply gives `through`, `hasMore`, `gap` and `missed` alongside the observations. Missed positions can include the client's own actions. The reader stops before a matching item that will not fit. A client that falls behind can read the retained tail and refresh current state with `moo_look`.

The window is bounded. With 32 slots, a burst can displace observations even within a single turn. The action reply also reports gaps and paging. `moo_events` reads all retained notices, including the member's own actions. Neither the feed nor an action reply is a durable transcript of everything ever said.

## Serving peers

One waiting call per connection may be parked. Retain only its validated read-only request frame, typed ID, cursor and deadline. Recheck the current controller before completing the read. Cancellation and takeover release the wait. Streams, waits and tool-list subscriptions share one JSON-RPC ID namespace. A parked request holds no actor, transaction or frame allocator open.

The poll loop uses the earliest pending deadline or periodic clock tick. A heartbeat or timeout alone cannot advance a reminder or write the world. A failed or full output queue retires just its controller. A new controller can resume using the same avatar's history. The file host must complete a required save before sending new events to peers.

## Verification

[Observation tests](../../lib/moo/observation_tests.ultra) cover room changes, timers, cancellation, identity changes, unavailable UTC, cross-mode replay and retention. The [example](../../examples/moo/#hear-the-room) describes discovery, subscriptions and tool-only clients. The version 3 file changes are recorded in [RFD0090](RFD0090-growing-a-world.md).
