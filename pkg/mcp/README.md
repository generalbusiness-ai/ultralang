# mcp

Build a server for the [Model Context Protocol](https://modelcontextprotocol.io). Your program offers tools, prompts and resources, and the model in any MCP client can use them.

```ultra
use mcp

fn main () effects(io)
  s = Mcp.new "weather" "1.0.0"
  t = s.tool "forecast" "The weather of the next days in a city"
  t.arg "city" "string" "Name of the city"
  t.arg "days" "integer 1..14 = 3" "How many days"
  for c in s.stdio
    city = c.arg "city"
    match c.name
      "forecast" => c.say (fmt "{city}: sun")
      _ => 0
    end
  end
end
```

Build it with `ultra build weather.ultra` and give your client the path of the program. The client starts it and talks to it over standard input and output, so print your own messages with `io_write 2`.

The library answers everything that doesn't need your program: which revision to speak, the lists of what there is, wrong arguments, `ping`, unknown names. Your loop gets the calls that are left, one after the other. When it comes back for the next call, the answer goes out.

## Arguments

`t.arg name type about` works for tools and prompts. The library writes the JSON Schema for the client and checks every call against it. The model reads what was wrong and tries again.

| Type | Values |
| --- | --- |
| `string` `integer` `number` `boolean` `object` `any` | one value |
| `string[]` | a list, of any of the other types |
| `integer 1..14` `number 0..` | a range, open at one end if you like |
| `red\|green\|blue` | one of these texts |
| `integer?` | can be left out |
| `integer = 3` | can be left out, and is 3 then |
| `{"type": "string", "format": "date"}` | any JSON Schema |

`c.arg "days"` is a `Json` value: `"{city}"` prints it, and `.int 3`, `.num`, `.bool`, `.text`, `for x in …` read it.

## Answers

| Write | To |
| --- | --- |
| `c.say v` | add text; `v` is anything that `"{v}"` can print |
| `c.file "plot.png" data` | add a picture, a sound or any other file |
| `c.link uri name` | point to a resource |
| `c.put json` | give a value; with `t.output = schema` it is checked |
| `c.fail "no such city"` | tell the model that it didn't work, and why |
| `c.error code message` | answer with an error of the protocol |

## Prompts and resources

```ultra
p = s.prompt "review" "Asks for a review of some code"
p.arg "code" "string" "What to look at"
r = s.resource "note://index" "index" "All notes"
r = s.resource "note://{name}" "note" "One note"
```

In a prompt every `c.say` is a message, and `c.role = "assistant"` changes who speaks. For a resource `c.name` is the address, `c.arg "name"` is what `{name}` stands for in it, and a call that says nothing means that there is no such resource. An address that climbs up with `..` never reaches your program.

## Ask the user

```ultra
sure = c.ask "sure" "boolean" "Delete 3 files?"
if !sure.ok; continue; end
```

With the newest revision of the protocol the client calls again and brings the answer. So a missing answer means: leave the call. Do nothing before the last question that must not happen twice. When you can go on without the value, leave only while `c.waiting`.

`c.ask_all` shows a form, `c.visit` opens a web page, `c.generate` lets the client's model write something, `c.roots` lists its directories. A client that can't do this gets an error that says what is missing.

## While a call runs

`c.progress 2 10 "reading"` and `c.log "info" "…"` tell the client how it goes. `c.cancelled` is 1 when the client doesn't want the answer any more, and `c.wait 100` waits 100 ms and tells the same. [`ultra mcp`](../../examples/ultra/server.ultra) uses it to stop a program that a client gives up on.

With `s.tick = 1000` the loop also gets a call of the kind `McpKind.Tick` every second. Look for changes there and report them: `s.changed "note://index"` for a resource, `s.changed "tools"` for a list.

## When clients see different tools

By default a client may share cached discovery and list results with
other users. If each user sees different tools, set `s.scope = "private"`.
Set `s.fresh = 0` as well if the client should ask again each time.

These settings apply to `server/discover` and the lists of tools, prompts,
resources and resource templates in the 2026-07-28 revision. A resource
read stays private and has its own lifetime. Older revisions receive
neither cache field.

## Test a server

A connection works without a client:

```ultra
conn = McpConn.new s
conn.feed "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n"
for c in conn.calls; answer c; end
println conn.out
```

## One clock for several connections

If you poll several `McpConn` connections in one loop, create one
`clock = McpClock.new 1000` before the loop. Pass `clock.timeout` to
the poller in milliseconds. After handling ready clients, check
`clock.take` even if no input arrived. It returns 1 once when the
second is up and starts the next interval. Missed ticks coalesce.

`McpClock.new 0` disables ticks. Its timeout is -1 for an unlimited wait.
`s.stdio` uses the same clock.

## What there is of the protocol

One program speaks every revision: 2024-11-05, 2025-03-26, 2025-06-18, 2025-11-25 and 2026-07-28. Each client gets what its revision knows. [RFD 0070](../../docs/rfds/RFD0070-mcp-servers.md) has the design and what comes next: HTTP, authorization and the extensions.

A call costs about 5 µs and 10 KB of memory, which the program gives back when it ends.
