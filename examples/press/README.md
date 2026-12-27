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

Run the comparisons with the [workshop](../workshop/).

```sh
ultra test examples/press/tests/suite.ultra
```

[The typed rule](lib.ultra) calls the workshop's existing handlers.
[The observer](search.ultra) checks approvals independently.
[The design note](../../docs/rfds/RFD0078-recorded-rules-for-avatar-actions.md)
explains the search limits and the change of policy.
