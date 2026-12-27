# Try a policy change on a live edition

From the checkout root, run the press with the native CLI.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ultra run examples/press
```

Read the four-step example. Ivo approves *red*. Ada replaces it with
*blue*. A proposed policy lets Ada print *blue* without another approval.

Now read the two steps from an existing approval. The search leaves the
real edition alone. Ada can still print *red*. A retry returns receipt 3.

The editor then tries two versions of a 24-character limit. The press
refuses the version that would block an approved line. It accepts the
version that limits only new submissions.

## Use the recorded press in the workshop

Run `ultra run examples/press -- --mcp` or give an MCP client the built
executable and `--mcp`. In `--pair` mode Ada uses standard input and
output and Ivo uses descriptors 3 and 4 in the same process.

Call `avatar_look` and use the action keys it gives you. As Ada, call
`compose` with `{"request":1,"base":0,"line":"red"}`. Pica approves the
short line. Check `status`, then call `pull` with
`{"request":2,"revision":1}`. Repeat that request. You get the same
receipt and the room sees only one print. Ada, Ivo and Pica each have
their own request numbers.

The [installed part](room.ultra) uses the same typed decision as the
search. The ordinary workshop remains useful for comparison.

Run the comparisons with the [workshop](../workshop/).

```sh
ultra test examples/press/tests/suite.ultra
```

[The typed rule](lib.ultra) calls the workshop's existing handlers.
[The observer](search.ultra) checks approvals independently.
[The design note](../../docs/rfds/RFD0079-recorded-rules-for-avatar-actions.md)
explains the search limits and the change of policy.
