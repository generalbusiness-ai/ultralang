# Print with another participant

In this workshop, Ada writes a line, another reader approves it, and
Ada prints it. Pica, a program with its own avatar, can approve a line
of up to 24 Unicode scalars. A longer line needs another reader.

## Run the story

From the repository root, use the [verified native CLI](../../.agents/AGENTS.md).
Build the workshop in a fresh directory.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
work=$(mktemp -d)
ultra build examples/workshop -o "$work/workshop"
"$work/workshop"
```

The story ends in the bindery. Ivo's old invitation fails there.
Ada still has her brief.

## Try Ada's terminal

Start a new workshop.

```sh
"$work/workshop" --play
```

Each heading names an object. The numbered lines are the actions Ada
can take on that object. Enter these commands one at a time.

```text
6
7 {"note":"Try a deeper blue."}
learn 6
look
```

Ivo is offline. His avatar can still take a note. Ada now has a copy of
his feedback part. Her copy has its own numbers in the new menu.
Each menu entry shows `part.verb`. Its number refers to just that
action from this menu.

```text
9
8 {"topic":"Is the title legible?"}
look
share 6 5
look
```

The first command reports `No feedback yet.` Setting the topic replaces the
actions of that part, so `look` refreshes the menu before Ada shares it.
The last menu shows that only Ivo, avatar 5, has guest access to Ada's
part. Ada keeps the private `focus` and `latest` actions.

Set the type and try a print.

```text
3 {"base":0,"line":"A Blue Hour"}
2
5 {"revision":1}
5 {"revision":1}
```

The feedback part also gives Ada the same way of reading a draft as Ivo.
Both see an edition number and a line of type. Pica reads the original
structured notice and approves the line as avatar 6. The first print
succeeds. The press refuses the second one. Now move and refresh the menu.

```text
1
look
```

The press is gone. Ada's part travels with her. `share N me` withdraws
the invitation. `forget N` deletes the copied part and its properties.
Use a current number from Ada's part for `N`. Send EOF to leave.

To try two briefs side by side, start a fresh `--play` session. Type
`learn 6 ink`, `learn 6 paper`, then `look`. Both commands refer to Ivo's
brief in the original menu. The new menu lists `ink.focus` and
`paper.focus`. Set different topics, then share just one with Ivo.
For each part use the number next to its `brief` action to share it.

## Connect an MCP client

Use a stdio server entry with the absolute path printed by
`printf '%s\n' "$work/workshop"`. Replace the example path in this
configuration.

```json
{
  "mcpServers": {
    "workshop": {
      "command": "/absolute/path/to/workshop",
      "args": ["--mcp"]
    }
  }
}
```

Ask the client to call `avatar_look`, find Ivo's `brief`, and read it.
The response is `How does the blue ink read?` Ask it to use
`avatar_learn` on that action. The next `tools/list` includes Ada's
new private actions. Use `avatar_events` with `{"after":0}` to see
the notices delivered to Ada. To copy the same behavior again, supply
`name` with `action` in `avatar_learn`. For example, use `"paper"` for a
second brief. A new copy starts with no topic, responses or invitations.

Changing a question with `focus` retires the old action keys. If Ivo
changes his question while Ada is writing, her old `respond` fails. She
can read the new brief before deciding whether her reply still fits.

## Give a person and an MCP client the same press

Starting two processes makes two separate worlds. Use `--together`
to put both controllers in one process. Ada speaks MCP over standard
input and output. Ivo uses a terminal on descriptors 3 and 4.

On macOS or Linux, open a terminal for Ivo. In the shell where you
built the example, create a private pair of pipes.

```sh
pair=$(mktemp -d)
mkfifo "$pair/in" "$pair/out"
printf 'Binary  %s\nPipes   %s\n' "$work/workshop" "$pair"
cat 0<>"$pair/out" &
reader=$!
cat > "$pair/in"
kill "$reader"
```

Leave this terminal open. In the MCP client, replace the workshop entry
with the following command and arguments. Substitute both printed paths.
The shell opens the two pipes before the server starts.

```json
{
  "mcpServers": {
    "workshop": {
      "command": "/bin/sh",
      "args": [
        "-c",
        "exec \"$1\" --together 3<\"$2/in\" 4>\"$2/out\"",
        "workshop",
        "/absolute/path/to/workshop",
        "/absolute/path/to/pipes"
      ]
    }
  }
}
```

The background reader holds the output pipe open for writing as well
as reading. Some clients start a temporary server to discover the
protocol version. This keeps the terminal open while that server exits.
The menu can appear twice. Wait until the client connects before typing.

Try the approval by hand.

1. Ask Ada's client to call `compose` on the letterpress with `{"base":0,"line":"A long line that needs another reader"}`. The terminal shows a notice from Ada.
2. Ask the client to call `pull` for revision 1. The press reports that it needs another reader.
3. In Ivo's terminal, enter `4 {"revision":1}`. Both avatars receive Ivo's approval.
4. Ask Ada's client to print again. Both participants see the new print.

Send EOF in the terminal and disconnect the MCP client. Each controller
can leave independently. The process exits when both inputs close. On macOS
the server isn't told when a named pipe closes, so stop it yourself.
The named pipes belong to this session. A new run starts a new world.

To connect two MCP clients instead, a supervisor can start `--pair`
with two independent pairs of blocking pipes. Use 0 and 1 for Ada,
and 3 and 4 for Ivo. The supervisor must keep both output pipes drained.

[The library reference](../../lib/avatar/) describes the frame API for
other hosts. [RFD0083](../../docs/rfds/RFD0083-avatars-as-the-interface.md)
explains why every player sees a different menu.
