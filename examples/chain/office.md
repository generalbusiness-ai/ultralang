# Box office: add a seat after the show has sold out

A small theatre has two seats, and both have been sold. The manager agrees to add a
third, and a customer buys it. Later, the box office restarts and has to rebuild its
records by replaying what happened.

If it replays the sales using the original rule, which allows two seats, the third sale
is refused. If it uses the new rule, which allows three, the third sale is accepted, but
it would also have been accepted before the manager agreed to it. To get the right
answer, the box office needs to know when the rule changed as well as what was sold. This
example records the change in the same chain as the sales:

| Entry | Request | Decided by | Tickets sold | Reply |
| --- | --- | --- | --- | --- |
| 1 | Booth 1 sells a ticket | The two-seat rule | 1 | 1 |
| 2 | Booth 2 sells a ticket | The two-seat rule | 2 | 2 |
| 3 | The venue proposes a new rule | The two-seat rule | 2 | 0 |
| 4 | The manager approves the new rule | The two-seat rule | 2 | 0 |
| 5 | Booth 1 sells a ticket | The three-seat rule | 3 | 3 |

If you replay the chain as far as entry 3 and then ask for another ticket, the request is
refused. If you replay it as far as entry 4 and make the same request, it is accepted.

The venue can write the new rule after the first two tickets have been sold. In entry 3
it proposes one particular compiled program, which it identifies by its digest. The old
rule saves that digest as part of the box office's state. When the manager replies in
entry 4, the old rule confirms that the request came from the manager and that it refers
to the program that was proposed. The reply to entry 4 is zero because the transaction
has nothing to report. It still succeeded, and the chain keeps the outcome separate from
the reply.

Each rule in this example is a `state` block that `ultra check` can explore. Before the
box office adopts the new one, it explores everything that could happen, starting from the
two seats that have already been sold. It carries the registers over by name, so the count
of tickets is kept even though the new program lists its registers in a different order.
[Use a `tx` as a rule](../../lib/chain/CHECKED.md) explains how this works.

## Admit each ticket once

Each sale also sends a message to the theatre's door, which keeps its own chain. The box
office saves the sale and the message together, in one entry. If the host isn't sure
whether a message was delivered, it can send it again.

In [the program](main.ultra), `third.entry` is the sale at entry 5. This code delivers its
message twice:

```ultra
door = show_open s.show DOOR
ticket = chain_message third.entry 0 door.tip.actor
admission = submit s door ticket
retry = submit s door ticket
```

The first delivery adds an entry to the door's chain, and `admission.code` is `CHAIN_OK`.
The door recognizes the second one as a repeat. `retry.code` is `CHAIN_REPEAT`, and
`retry.entry` is the same entry as before. [The door's rule](models/door.ultra) runs only
the first time, so the ticket admits one person.

## Run it from the command line

Set `ULTRA` and `ULTRA_LIB_PATH` as described in [the examples guide](README.md).

```sh
"$ULTRA" run examples/chain
"$ULTRA" test lib/chain tests/compiler/observed_tx_test.ultra examples/chain/tests/suite.ultra
"$ULTRA" check examples/chain/models/two.ultra --summary
"$ULTRA" check examples/chain/models/three.ultra --summary
"$ULTRA" check examples/chain/models/door.ultra --summary
```

[The program that runs the rules](session.ultra) is written in Ultra and uses its built-in
evaluator. It also demonstrates a restart of the door. It saves the door's entries and
state in `storage/kv`, reads them back from the write-ahead log, which is held in memory,
and compares the result with a receipt that was kept separately.

## Build the web page

You need Node to build and test the page. The finished page works without a server or a
network connection.

```sh
S3="$PROOF/bootstrap/stages/S3"
OUT=$(mktemp -d)/chain
sh examples/chain/web/check.sh "$S3" "$OUT"
echo "$OUT/Third-seat.html"
```

Open the file that the last command prints. You can step through the five entries, from
**First sale** to **Third sale**, and see which rule decided each one.

Below that are some experiments, each of which runs on a copy of the box office. **Swap
program** substitutes a different program for the one that the manager approved. **Broken
guard** checks a rule that would sell a fourth ticket, and shows how the mistake is found.
**Missing rules** tries to replay the chain without one of the programs that it needs.

You can also deliver tickets to the door in any order, restart it, and send a ticket a
second time. The door recognizes the repeat without contacting the box office.

[The tests for the page](web/test.mjs) change the rule four times in a row. They also
install [a rule](receipts/main.ultra) that uses a different format for requests and sends
a second message to an accounting system.

## What to keep if you want to check the records later

[`archive`](web/host.mjs) saves the entries, the programs that they refer to and,
optionally, copies of the state, all in one file. Store the position and digest of the
latest entry somewhere else, so that you can tell if the file has been altered or cut
short. If you trust the file, you can load it with `unpack` and check it with `replay`,
and you don't need a compiler. An archive that has been opened in this way can't accept new
requests.

If you want to confirm that the programs in the archive were built from the source you
have, build the compiler and the application yourself, and pass them to `auditBuilds`
before you replay the chain.

The programs and the host communicate through an interface that has a version number,
currently 4. A program that was built for an earlier version is reported as `UNSUPPORTED`,
although the digests in its entries are still valid.

The command-line program identifies each rule by a digest of its source code, and the web
page uses a digest of the compiled WebAssembly. The two versions of the example therefore
have different digests for the same rule. The format of the entries is the same in both.

The box office saves the address of the door's chain with each sale, and the door saves the
address of the box office that it accepts tickets from. These addresses are kept outside
the registers that `ultra check` explores. The page keeps everything in memory, so
reloading it starts the example again.
