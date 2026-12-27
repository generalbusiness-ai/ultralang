# RFD 0088 · Resumable events for MCP servers

## Decision

Implement the poll and push modes of the [Events beta](https://github.com/modelcontextprotocol/ext-events/blob/537c03d0815f422ce2b347651185164d53abbd32/specification/beta/events/events.mdx) on the existing stdio and embedded connections. Keep a single definition and reader for each event type. A server that registers no types has the same discovery surface as before. Only requests carrying the per-request protocol revision can use Events.

A tool changes application state. A subscription follows what changed, including while a client was away. The application already knows the order, visibility and retention of its records. Copying them into a separate queue for each subscriber would add another retention policy and another checkpoint to recover.

## Reading a source

The program exposes a bounded, ordered window for one principal. A position identifies a record for the life of that log. The reader can discard positions that do not match its validated arguments. The payload must be an object matching the published schema. The time comes from the source, in UTC. Elapsed time for heartbeats comes from the monotonic clock. The program may provide a permission check, consulted on subscription, each poll and each delivery attempt.

The server binds a cursor to the source scope, event type, ordered filter JSON and last examined position. The scope must change on log replacement or a change of principal. Cursors identify positions. They grant no authority. A scope can be public. In particular an application must authorize access to its entire exposed window even if a caller chooses a cursor. The source can supply its own stable occurrence ID. The generated ID deliberately excludes the filter, so the same record on two matching subscriptions has the same ID.

A new cursor starts at the end. Resuming an expired one reports a gap before delivering the retained suffix. Unrecognized cursors reset to the end with a gap. For age limits the reader searches the bounded window from newest to oldest, advancing past the last expired match. A source without current UTC time resets an age-limited replay to the end with a gap. Missed records can require re-reading current state with tools.

A record that the reader or the payload schema refuses is reported as a gap as well. The subscriber learns that it missed something and still receives the records on either side. Ending the subscription would hold up every later record until someone repaired the program or the bad record expired.

## On the wire

1. A client checks `capabilities.extensions["io.modelcontextprotocol/events"]` in `server/discover` and calls `events/list`. The catalogue is static and supports the server's normal page size.
2. A poll returns one page with a cursor. The reader advances over filtered rows and stops before the first match that does not fit. A gap returns an empty page and a fresh cursor.
3. A stream first sends `notifications/events/active`. The client routes subsequent `event`, `heartbeat`, `active` and `terminated` notifications by the typed request ID in metadata. Each event carries a cursor. Heartbeats carry progress through filtered records. A second active notification signals lost history. Revocation or removal terminates that stream. Cancellation releases its slot silently.
4. A reconnect may switch modes with the same cursor. A client that repeats an earlier read can deduplicate by event ID within that subscription.

There are eight reusable stream slots per connection, independent of ordinary requests. Each owns copies of the ID, name, filter and source binding. It holds no references into the request arena. Work on a reply or notice uses a 2 MiB area that the connection creates on its first event request and then uses again, so a long-lived stdio server keeps its size while heartbeats and records pass through. A larger record falls back to ordinary memory. A notice stays valid until the next call to `streams.next`. The default heartbeat is 30 seconds, clamped to 100–60000 ms on request. A poll returns at most 128 events with a 112 KiB batching budget. Keep individual payloads under 112 KiB, IDs under 1 KiB and filters under 16 KiB. A single slow stdio writer can block its own server process. Embedded multiplexers should bound each connection's output and detach slow readers.

The first implementation has a fixed catalogue, stdio push and stateless polling. It does not advertise webhook delivery or changes to the event list. A webhook service would also need authenticated principals, verified endpoints and durable delivery policies. Revisit the wire format when the [reference schema](https://github.com/modelcontextprotocol/ext-events/blob/537c03d0815f422ce2b347651185164d53abbd32/schema/beta/schema.json) changes.

A single event request on an idle stdio connection can be parsed, answered and released together. Use the same work area for its JSON envelope. Copy the answer to a connection-owned output buffer before releasing the parse. Batches, tool calls and input behind a queued request keep the usual ordering and storage. In particular, a poll behind a tool must see that tool's effects. Embedded hosts retain ownership of their frame storage.

Read pending input between streamed records so cancellation can stop a long replay. The same read can queue a tool call or reach EOF. Return to the main loop in either case before sleeping for another heartbeat. On Linux, epoll declines regular files. A server with a timer must read redirected input directly when the poll set rejects it.

## Verification

Run `ultra test pkg/mcp/tests examples/mcp_events/tests/suite.ultra`. The suite covers cross-mode resume, gaps, filtering, access changes, expired request storage, ID reuse, cancellation and a native process reading a redirected file to EOF. [The meter example](../../examples/mcp_events/) is a small server to try with a client.
