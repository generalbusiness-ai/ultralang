# Serve one avatar over MCP

A visitor can ask for a place in a tutor's queue while the tutor is
offline. Retrying returns the same number. The tutor gets one private
notice.

## Start the server

From the repository root, build the example with the
[verified native CLI](../../.agents/AGENTS.md).

```sh
export ULTRA_LIB_PATH="$PWD/lib"
work=$(mktemp -d)
ultra build examples/officehours -o "$work/officehours"
printf '%s\n' "$work/officehours"
```

Use the printed path as your MCP client's stdio command with no arguments.
Call `avatar_look`. Find the action whose verb is `ask`. Use its `action`
value as the tool name with `{"topic":"Actor scheduling"}`.

The reply is `You have place 1.` Repeat the call in the same process.
The reply is `Already in place 1.` Starting another process opens a
fresh office.

## Give one tutor two queues

Install the [same queue](desk.ultra) a second time before detaching the
tutor. Both installations offer `ask`. Each keeps its own count and
invitation.

```ultra
avatar_wear tutor (avatar_named (office_queue) (fmt "seminar"))
avatar_share tutor (fmt "seminar") visitor
```

A client can choose `part` and `verb` in `avatar_look`. Each pair has its
own action key. [The test](tests/suite.ultra) shows a visitor holding
place 1 in both queues and losing access to just one of them.

## Use your own world

[desk.ultra](desk.ultra) creates a room and two members. It installs
the queue on the tutor, invites the visitor, and detaches the tutor.
[main.ultra](main.ultra) serves the visitor with `avatar_mcp_stdio visitor`.

For an application, authenticate the visitor before calling `avatar_attach`.
Keep the member number in the host. Pass only the attached session to
`avatar_mcp_stdio`. To host several people in the same process, use
[the workshop](../workshop/) and [the stream API](../../lib/avatar/).
