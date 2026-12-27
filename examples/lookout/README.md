# Retry a request to the keeper

From the checkout root, run the lookout with the native CLI.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
ultra run examples/lookout
```

Scout waits four ticks. Find Ash's first report. Ash is still fleeing
when Scout retries. The keeper shortens recovery. Ash has now been
calm for one tick. A fresh request to wait four ticks advances time to eight.

Run the comparisons with the [live keeper](../wolves/).

```sh
ultra test examples/lookout/tests/suite.ultra
```

The tests compare reports for every edit tick and observation tick
from 0 through 12 with the edit first. They also revoke the invitation
and try the old offer after the keeper grants access again.

[The rule](lib.ultra) accepts waits and one repeatable model edit.
[The design note](../../docs/rfds/RFD0077-recorded-rules-for-avatar-actions.md)
explains why those two commands need only two saved numbers.
