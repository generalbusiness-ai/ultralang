# Follow a meter

Build with `ultra build examples/mcp_events -o /tmp/meter`. Start `/tmp/meter` and send each line on standard input. The first request subscribes. The second records a reading above the threshold.

```jsonl
{"jsonrpc":"2.0","id":"meter","method":"events/stream","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"reading","arguments":{"minimum":10}}}
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}},"name":"record","arguments":{"ms":1700000000001,"value":12}}}
```

The server sends an active notification, the tool reply and an event with `data.value` equal to 12. Copy the cursor from the active notification into an `events/poll` request with the same name and arguments to read that event again. The event ID will match. Send the following line to stop the stream.

```json
{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"meter"}}
```

The meter retains sixteen samples in memory for the lifetime of one process. The device supplies measurement times. The meter has no wall clock for age-limited replay. See [the package guide](../../pkg/mcp/README.md#deliver-events) for the source contract and the [design](../../docs/rfds/RFD0088-mcp-events.md) for recovery rules.
