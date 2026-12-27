# The Observatory

Start with Una, Scout and an empty Deck. Build the rest from inside the
world. The same commands work in a terminal and through an MCP connection.

Use a private directory and trusted participants. Any member can write
interpreted Ultra with raw memory access. A current snapshot opens without
running its parts. Importing old histories and firing reminders can run
participant code.

## Try it

From the repository root with a verified native `ultra` on your path, run

```sh
export ULTRA_LIB_PATH="$PWD/lib"
dir=$(mktemp -d)
ultra build examples/moo -o "$dir/moo"
"$dir/moo" --story
```

`--story` runs both sides and reopens a save in memory. For a real file
and a fresh process, feed the same scene to the transcript runner, then
come back as Scout.

```sh
"$dir/moo" --batch "$dir/sky" < examples/moo/observatory.txt
"$dir/moo" --play "$dir/sky" Scout
```

Type `inventory` and `glow green lantern`. Wait five seconds for the light
to fade. Type `events` to catch up, then send EOF. Reopen as Una and set
the oil again. Scout's own colour survives.

```sh
printf '%s\n' 'set oil of lantern to 17' 'Scout> inventory' | "$dir/moo" --batch "$dir/sky"
```

[The ballot](ballot.txt) makes a second world where the inhabitants write
and use a voting program. Run it with

```sh
"$dir/moo" --batch "$dir/votes" < examples/moo/ballot.txt
printf '%s\n' 'Scout> vote ballot with stars' | "$dir/moo" --batch "$dir/votes"
```

[Harbour](harbour.txt) builds a ticket kiosk, a ferry and a gate. Scout
asks the kiosk for a ticket and boards the ferry. The ferry carries its
own pass, checks the ticket and sails east. Scout then defines a postcard
type and makes a print. The following run leaves Una at the pier. Try
`go east` as Una to see the gate refuse a traveller without a pass.

```sh
"$dir/moo" --batch "$dir/pier" < examples/moo/harbour.txt
printf '%s\n' 'Scout> show print' | "$dir/moo" --batch "$dir/pier"
"$dir/moo" --play "$dir/pier" Una
```

## Keep a world

A new world uses `UltraMOO/2`. It saves actors, relationships, installed
editions, settings, facts, reminders and receipts. The short log at the
end is for inspection. The server reads the state directly even if help
text or old replies have changed.

To bring an existing world forward, stop its writer and choose a new path.
Use this on a trusted file. The v1 importer reissues historical actions
once and keeps the original numbered answers. Keep the original file and
its matching executable until you have checked the result.

```sh
"$dir/moo" --upgrade "$dir/old" "$dir/reopened"
printf '%s\n' 'look' 'Scout> inventory' | "$dir/moo" --batch "$dir/reopened"
```

The upgrade refuses to overwrite a file. Opening a v1 world directly
also imports it and replaces it on the next saved change. Some older
commands may depend on behavior that has since changed.

Keep one writer per file. If a write stops halfway, check the last world
and set aside any remaining `.new` file before restarting. Back up the
file independently. Each change writes a full snapshot. The writer
checks for damage and stale writers, with no power-loss guarantee.

If a broken reminder crashes the server each time it starts, stop it,
make a private copy and repair that copy with the clock stopped. As the
owner, reach the object and strip the offending part. For example, for
Una's locally fitted `fuse` on a nearby `bomb`, run

```sh
cp "$dir/sky" "$dir/repair"
printf '%s\n' 'strip bomb of fuse' 'look bomb' | "$dir/moo" --batch "$dir/repair"
```

For an inherited part, strip it from its model or detach the object first.

## Build it by hand

Use `--play FILE Una` on a fresh file. Each successful change is saved
before the server answers. Exits are one-way, so add `open down to Deck`
after entering the Observatory if you want to walk back.

```text
make Observatory like room
open up to Observatory
go up
make lantern like thing
fit lantern with glow
set light of lantern to amber
set oil of lantern to 5
```

Return with `--play FILE Scout` and type

```text
go up
make green lantern like lantern
set light of green lantern to green
look at green lantern
```

Switch back to Una and type `set oil of lantern to 9`. Scout's `inventory`
now shows `light=green oil=9`. Changing `oil` on the green lantern pins
a local value. `clear oil of green lantern` resumes following the original.
`detach green lantern` keeps the current choices and ends the link.

| Try | What happens |
| --- | --- |
| `look`, `inventory`, `look at lantern` | See local objects, your possessions, or a named object's model, settings and actions. |
| `make case like box`, `put lantern in case`, `take lantern from case` | Make a portable container and move an item in and out. |
| `give lantern to Scout`, `drop lantern`, `take lantern` | Transfer possession. The maker retains editing rights. |
| `make camp like tent`, `drop camp`, `enter camp`, `leave` | Use a portable shelter. Put it down to enter. Nobody can pick it up while occupied. A fitted part can drive it. |
| `limit case to 2` | Limit direct contents. In a room, exits count too. |
| `parts`, `read glow`, `wear glow` | Read the available programs and fit one to your avatar. |
| `describe Deck as A meeting place`, `close up` | Una stewards the Deck. She can close a way opened there by someone else. |
| `rename lantern to lamp`, `remove lamp` | The owner can rename or retire an object. Empty it and detach followers first. |
| `write lock as turn_refuse t "Locked."`, `fit up with lock` | An exit asks its parts before allowing travel. Other objects can opt in with `before move`. |
| `fit lamp with glow by Una`, `withdraw glow` | Choose a particular author's verb, or stop publishing your own version. Installed editions keep working. |
| `types`, `define picture with alt:text=sky,width:number=0` | List the data types and create a record type with default values. |
| `say hello`, `events`, `help` | Speak here, catch up on recent notices or read the command list. |

Names can have spaces. Lookups ignore ASCII case and prefer your hands,
then the room. A tie offers object numbers such as `#13`. Use the number
to disambiguate. Inspection and modelling can reach a known object elsewhere,
including a lantern in another person's hands. Physical actions require
local access. `room`, `thing`, `box` and `tent` always select the stock
models after `like`. Only the owner can edit an object or open ways from an
owned room. Everyone can add ways from the Deck. `close` retires an exit
and `remove` retires an unused object. Numbers stay retired. The example
host has space for 4,096 addresses, including the initial ten.

## Connect people and agents

One server owns a world file. The host assigns a separate connection to
each participant. Use one of these modes for simultaneous clients.

| Mode | Standard input and output | Input fd 3 and output fd 4 |
| --- | --- | --- |
| `--together FILE` | Scout over MCP | Una in a terminal |
| `--pair FILE` | Una over MCP | Scout over MCP |

For example, launch `"$dir/moo" --together "$dir/sky" 3</dev/tty 4>/dev/tty`
from a terminal with the MCP client connected to standard input and output.
For a single stdio connection use `--mcp FILE [Una|Scout]`. It defaults to
Scout. `--play FILE [Una|Scout]` defaults to Una. Both need pollable input.
Each connection has 128 KiB of pending output. A closed or overflowing
connection retires just that controller. Reconnect to read recent notices.
The server advances logical time once per second while reminders are pending.
Quiet seconds require no save. A restart resumes from the last saved change,
so quiet time after it and time offline do not count.

`--batch FILE` accepts ordinary commands, optionally prefixed by `Una> `
or `Scout> `. It runs with a stopped clock, saves after each success and
exits on the first refusal. Only the local transcript runner accepts
speaker prefixes. Use a new path for each fresh run of a complete script.

### MCP tools

- `moo_look` returns your location, possessions, typed settings, listeners,
  public notes, available actions and last accepted request number.
- `moo_do` accepts a `line`. Retry a numbered line with the same `request`,
  starting at 1 per member. `moo_receipt` takes the same number.
- `moo_events` takes an `after` cursor. Begin at 0 and keep `through`.
- `read_part` takes a `name`. `write_part` takes `name` and `source`, with
  optional `fields`, `listen`, `guard` and `request`. See [writing parts](../../lib/moo/#writing-parts).
- Exits and fitted verbs also appear as local tools. Use the current tool
  name from the catalogue. Moving or editing can retire that name. If an
  answer went missing, check `moo_receipt` before choosing a fresh offer.

The host API and save-file recovery notes are in [the library guide](../../lib/moo/).
The [process tests](tests/suite.ultra) run all three transcripts, exercise
migration and verify a restart with live inheritance.
