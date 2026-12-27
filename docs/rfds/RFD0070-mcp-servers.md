# RFD 0070 · MCP servers

## Decision

`pkg/mcp` builds servers for the Model Context Protocol. It is a library: the language and the compiler know nothing about it. `ultra mcp` will be one server built with it.

A server is a value with tools, prompts and resources in it, and a loop over the calls:

```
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

## A loop, not callbacks

`s.stdio` is a fiber that yields one call after the other. The program keeps its state in ordinary variables, and `match c.name` shows every tool in one place. Code of the library runs before the loop body, where it refuses what is wrong, and after it, where it sends the answer.

One call runs at a time. While it runs, the library still answers `ping`, notes cancellations and takes in new requests each time the program reports progress, logs, asks or looks at `c.cancelled`.

## Types of arguments in one word

`"integer 1..14 = 3"` is shorter than the JSON Schema it stands for, and all of the schema that most tools need. A JSON Schema in braces goes in the same place for the rest. The library checks arguments with the schema that it shows to the client, so the two can't differ. Wrong arguments are a result with `isError`, because a model reads results, while clients may keep errors to themselves.

## Every revision at once

Up to 2025-11-25 a client opens a session with `initialize`. Since 2026-07-28 there is no session: every request names its revision and what the client can do. A connection handles both, also mixed on the same pipe. The revision is a field of the call, and the library leaves out what the client's revision doesn't have:

| Since | New |
| --- | --- |
| 2025-03-26 | annotations, sounds, completion, texts for progress |
| 2025-06-18 | titles, output schemas, structured results, links to resources, forms |
| 2025-11-25 | icons, a description of the server, web pages in place of forms |
| 2026-07-28 | `server/discover`, `subscriptions/listen`, how long a result keeps, questions in rounds, structured results that are no objects |

## Questions in rounds

A server of 2026-07-28 can't send a question and wait. It answers with the question, and the client calls again and brings the answer. The server remembers nothing in between.

So `c.ask` gives a missing value the first time, and the program leaves the call. The next time it finds the answer. Several questions one after the other work too: the answers so far travel in `requestState`, which the library signs together with the name of the tool and its arguments. A changed state, one from another call, or one older than an hour is refused.

The same program works for the older revisions, where `c.ask` waits for the answer.

## Checked against the standard

A test client goes through a whole session in each revision and checks every message against the published JSON Schema of that revision, with [`std/json/schema`](../../lib/std/json/schema.ultra). All 259 messages fit.

## `ultra mcp`

The first server built with the package gives a model what it needs to write Ultra: `spec`, `doc`, `check`, `run` and `test`. `check` and `run` take a whole program as text, so a model can try something out without leaving files behind.

Every tool runs the same `ultra` again with the subcommand of its name. An endless loop is stopped after a time that the model chooses, or when the client cancels the call. The program runs in a process group of its own, so what it has started ends with it. Output over 24 KB loses its middle, and a test run lists only the tests that fail.

The server keeps the last build of each program. macOS checks a new executable before its first start, which takes about 280 ms, and 4 ms are enough after that. So running the same program again with other arguments is quick.

## Next

* HTTP with streams, and the older HTTP with events.
* The official conformance tests, which need HTTP.
* Authorization for servers on the web.
* The extensions: tasks, apps, skills and events. Then server cards and the other open proposals.
* Memory: a call leaves about 10 KB behind until the program ends. That is fine for a server that a client starts, and too much for one that runs for weeks.
