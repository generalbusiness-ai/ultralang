# Native games and six-shot reel

On an Apple silicon Mac with Metal, play two short encounters or render their scripted inputs. Both use a fixed 60 Hz Ultra simulation. Ultra constructs the Metal shader source and the Mac GPU draws each frame. The default game window targets a **3840 × 2160 Metal drawable at 60 Hz**. The window can be resized independently. The compositor fits the picture to the available display. Both apps now shade **3840 × 2160** by default. Use `--scaled --play` to reduce GPU work. The host display determines the final physical size and refresh rate.

| Encounter | Goal and scope | Controls |
| --- | --- | --- |
| [UltraVesper](fps/lib.ultra) · [shader](fps/metal.ultra) | Take down four walkers with 24 rounds in 15 seconds. This first-person encounter limits movement and aim to the foundry corridor. | WASD moves. Aim with the mouse and click or hold to fire. |
| [UltraAshfall](rpg/lib.ultra) · [shaders](rpg/encounter.ultra) | Clear the first chapel of the [Ashfall simulation](../../../examples/ashfall/main.ultra) in an isometric 3D view. The encounter ends on victory or death. | Click or use WASD to move. Melee is automatic. Space casts nova and H drinks a flask. |

Native play opens with a six-second shot sequence. In Vesper, follow the walkers to the gate and line up your aim as the rifle comes up. In Ashfall, the camera pulls back from the sword to the playable chapel. The game clock starts when control passes to you. **Return** skips the opening. **R** goes straight to a fresh encounter. **Escape** quits.

Run with `--no-intro --play` to start immediately. The openings use the game renderer, simulation state and stereo effects. Both games work without audio output.

Ashfall shows 18 tiles across in play. The last shot settles on the same lens and position the player takes over. [Camera parameters](rpg/camera.ultra) drive both renderers and [click targeting](rpg/play.ultra).

## Bundle the assets

The two Mac games can start from one archive each. A game’s `--cook` command puts the complete Metal scene and every stereo sound cue into a deterministic [UPAK v1 archive](../../../docs/rfds/RFD0065-asset-archives.md). The simulation stays in the executable. The browser loads the generated WebGPU shader and Wasm separately.

With the native binaries available, choose new output paths and run these commands from the repository root.

```sh
"$ULTRAC" build --native --strip --deny-legacy-ptrs --lib-dir lib pkg/UltraStudio/pak/main.ultra -o "$bin/UltraPak"
"$RUN_NATIVE" "$bin/dungeon" --cook "$project/UltraAshfall.pak"
"$RUN_NATIVE" "$bin/shooter" --cook "$project/UltraVesper.pak"
"$RUN_NATIVE" "$bin/UltraPak" verify "$project/UltraAshfall.pak"
"$RUN_NATIVE" "$bin/UltraPak" list "$project/UltraAshfall.pak"
"$RUN_NATIVE" "$bin/dungeon" --pak "$project/UltraAshfall.pak" --play
```

To package your own models, textures, recordings and other files, run `UltraPak pack DIRECTORY NEW.pak`. Relative paths become lookup keys. Use `UltraPak extract FILE.pak KEY NEWFILE` to copy out one entry.

For a Mac app put the matching archive in `Contents/Resources/UltraAshfall.pak` or `Contents/Resources/UltraVesper.pak` before signing. Use `--pak FILE` first to select a specific archive for any play, capture or profiling command. A standalone executable without that flag generates its own assets. Missing or invalid selected archives stop startup. The games accept trusted shaders only. Rebuild their packs when changing the scene or sound code.

## Play in a browser

[UltraVesper](https://ultra.leostera.dev/examples/ultravesper/) and [UltraAshfall](https://ultra.leostera.dev/examples/ashfall/) run the same encounters at 3840 × 2160 on WebGPU. Select Play to take over from the replay. P pauses and F toggles fullscreen. A device without the necessary GPU support gets a labeled recording. The original [Ashfall Classic](https://ultra.leostera.dev/examples/ashfall-classic/) remains available separately.

The site build compiles the two `web.ultra` entry points to Wasm. After changing a shader, set `ULTRAC`, `RUN_NATIVE` and `SLANGC` (Slang 2026.24.2), then run `bash bench/showcases/native/build-web.sh` from the repository root. Use a temporary directory writable by the native launcher. Pass `--check` to verify all three generated assets without modifying them. See [RFD 0053](../../../docs/rfds/RFD0053-browser-games.md).

With the site served locally and a WebGPU-capable Chrome plus Playwright installed, run the following from the repository root. Omit `ARENA_STILLS` to skip PNG capture. Compare these with `--4k --frame` at ticks 118 and 242 for Vesper and 91 and 157 for Ashfall.

```sh
ORIGIN=http://127.0.0.1:8000 ARENA_STILLS="$project/browser" node bench/showcases/arena.mjs
```

## Measure GPU time and compare images

The [timing harness](../arena-timing.mjs) uses hardware WebGPU timestamps and real game assets. The [image comparison](../arena-compare.mjs) reads both 4K canvases after the display pass. Install Playwright and Chrome. Set `CHROME` to the executable and `PLAYWRIGHT_MODULE` to the Playwright package path if they are outside the default installation. Neither tool needs a running server. Use `ORIGIN` to fetch candidate assets from a deployment.

```sh
ref=$(mktemp -d)
revision=b7487b7014d28ab47a44a2464f612788aaa05b2f
base=sites/ultra.leostera.dev
mkdir "$ref/arena"
for asset in assets/arena-gpu.js assets/arena/{ultravesper,ashfall,display}.wgsl wasm/examples/{ultravesper,ashfall-3d}.wasm; do
  dest=${asset#assets/}
  git show "$revision:$base/$asset" > "$ref/${dest#wasm/examples/}"
done

BASELINE_DIR="$ref" REPEATS=2 node bench/showcases/arena-timing.mjs > before.json
REPEATS=2 node bench/showcases/arena-timing.mjs > after.json
SPLIT=1 node bench/showcases/arena-timing.mjs ultravesper > passes.json
BASELINE_DIR="$ref" node bench/showcases/arena-compare.mjs > images.json
```

Run benchmarks sequentially on an idle GPU. Timing excludes 30 warm-up frames per game, then records 300 frames per repeat. Read `statsNs.total` for compute start through display pass end, excluding presentation. Splitting dispatches changes scheduling. Use that mode only to locate expensive passes.

The image check defaults to exact equality and keeps its JSON on failure. It compares both the replay and an input sequence. Inspect differing frames before setting per-frame limits with `MAX_PIXELS` and `MAX_DELTA` (largest 8-bit channel difference). Use `FRAMES` to sample fewer frames and a game slug to select one encounter. See [RFD 0055](../../../docs/rfds/RFD0055-gpu-work.md).

## Build

Run from the repository root. Set `ULTRAC` and `RUN_NATIVE` to the absolute paths of the [verified compiler and execution launchers](../../../tools/ultraboot/ci/README.md). Set `TMPDIR` to their writable scratch directory. Use fresh output paths.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
project=$(mktemp -d "$TMPDIR/Native-Games.XXXXXX")
bin="$project/bin"
masters="$project/Masters"
mkdir "$bin" "$masters"

for name in shooter dungeon rift afterlight reel
do
  "$ULTRAC" build --native --deny-legacy-ptrs --strip --lib-dir lib \
    "bench/showcases/native/$name.ultra" -o "$bin/$name"
done
"$ULTRAC" build --native --deny-legacy-ptrs --strip --lib-dir lib \
  pkg/UltraStudio/main.ultra -o "$bin/studio"
```

## Play or check a frame

Each game replays five seconds of predetermined inputs for capture. `--frame` advances the simulation from the start through tick 0–299. Put `--4k` before `--frame` or `--movie` for 3840 × 2160.

For finer edges, add `--samples N` before the output option. Choose 1, 4, 8 or 16. The default and live play use one sample per pixel. Start with four for a movie or 16 for a still. Extra samples shade the same instant in the simulation, so the cost increases without changing the action or the duration.

```sh
"$RUN_NATIVE" "$bin/shooter" --play
"$RUN_NATIVE" "$bin/dungeon" --play
"$RUN_NATIVE" "$bin/shooter" --frame 45 "$project/Foundry.png"
"$RUN_NATIVE" "$bin/dungeon" --4k --samples 16 --frame 157 "$project/Nova.png"
```

## Direct, play back and record an opening

Prefix a capture with `--opening` to see the six-second opening plus five seconds of combat with scripted player inputs. Both parts run in the same scene. Frames 359 and 360 straddle the handoff. Frame numbers are zero-based. The original five-second replays stay available without the prefix.

```sh
"$RUN_NATIVE" "$bin/shooter" --opening --trace-ms 11000
"$RUN_NATIVE" "$bin/dungeon" --opening --profile 3840
"$RUN_NATIVE" "$bin/shooter" --opening --4k --frame 359 "$project/Aim.png"
"$RUN_NATIVE" "$bin/dungeon" --opening --4k --movie "$project/Rise.mov"
```

The movie includes the stereo mix at 48 kHz. The live trace reports first control, adjacent camera history, GPU timings and observed presentation. The profile includes simulation and mixing followed by a synchronous draw. See [RFD 0063](../../../docs/rfds/RFD0063-in-game-cinematics.md) for the timing contract.

## Measure live 4K and record the same path

The [native scene backend](../../../pkg/UltraEngine/render/metal/native.ultra) schedules cached geometry, surface and lighting passes, then presents the native frame directly to Metal. [RFD 0051](../../../docs/rfds/RFD0051-native-game-rendering.md) describes the passes and their resource lifetimes. Motion blur, procedural particles and output grain remain active. `--realtime` captures with the default native settings. Use `--4k --samples 4` for an offline four-sample master.

The optional `--scaled` mode uses 1664 × 936 for Vesper and 1536 × 864 for Ashfall and reconstructs a 4K picture. Scaled capture needs all preceding frames to build history. Neither route uses generated intermediate frames.

```sh
"$RUN_NATIVE" "$bin/shooter" --play-ms 5000
"$RUN_NATIVE" "$bin/dungeon" --replay-ms 10000
"$RUN_NATIVE" "$bin/shooter" --trace-ms 10000 > "$project/shooter-window.txt"
"$RUN_NATIVE" "$bin/dungeon" --trace-ms 10000 > "$project/dungeon-window.txt"
"$RUN_NATIVE" "$bin/shooter" --profile 3840 > "$project/shooter.csv"
"$RUN_NATIVE" "$bin/dungeon" --profile 3840 > "$project/dungeon.csv"
"$RUN_NATIVE" "$bin/shooter" --realtime --movie "$project/Foundry.mov"
"$RUN_NATIVE" "$bin/dungeon" --realtime --movie "$project/Chapel.mov"
```

Use `--play-ms` with live input or `--replay-ms` for a paced, looping encounter. The timed runs include window presentation. `--trace-ms` runs the same replay with a CSV after the summary. Each row contains the submission index and GPU start, GPU end and presented times in microseconds from the start of the game clock. Zero denotes a missing timestamp. Compare simulation ticks, submitted frames, completed commands and confirmed presentations. Setup and final drain are reported separately. The render-only `--profile WIDTH` takes a 16:9 shading width from 640 to 3840 in steps of 16, with a fixed 4K output. It runs 24 warm-up frames, restarts and records 300 ticks with CPU time, synchronous GPU dispatch time and a pixel sum. Profile at 3840 to measure full shading. A file with 60 frames per second only describes the playback clock.

## Render the six masters and assemble the reel

[UltraStudio](../../../pkg/UltraStudio/README.md) renders Meridian and Atlas. [Rift](rift.ultra) and [Afterlight](afterlight.ultra) link the existing flight examples directly and render on the CPU. All six masters use 60 fps. Keep `Masters/` beside the saved project so its relative paths resolve.

```sh
"$RUN_NATIVE" "$bin/studio" --meridian --dolly --4k --fps 60 --final \
  --movie "$masters/Meridian-Final.mov"
"$RUN_NATIVE" "$bin/rift" "$masters/UltraRift.mov"
"$RUN_NATIVE" "$bin/shooter" --4k --samples 4 --movie "$masters/UltraVesper.mov"
"$RUN_NATIVE" "$bin/dungeon" --4k --samples 4 --movie "$masters/UltraAshfall.mov"
"$RUN_NATIVE" "$bin/afterlight" "$masters/UltraAfterlight.mov"
"$RUN_NATIVE" "$bin/studio" --atlas --macro --4k --fps 60 --final \
  --movie "$masters/Atlas-Final.mov"

"$RUN_NATIVE" "$bin/reel" "$project/Native-Games.ufilm" \
  --check --save --4k --movie "$project/Native-Games.mov"
```

[The edit](reel.ultra) runs for 20 seconds at 30 fps. It keeps both encounters in full and takes 75 timeline frames from each surrounding shot. To vary those four durations, insert `--set handle N` before `--check`, with `N` from 30 to 150.

## Keep the opening and closing scenes editable

To adjust the lighting or camera in Studio, build just the four game movies above and use `--set scenes 1`. The reel program saves `Meridian.uestudio` and `Atlas.uestudio` alongside the timeline. Both use the inline scene camera, so Atlas will have a different move from the separate macro master. Use a fresh project directory to avoid collisions. Reopen the saved timeline to render your edits.

```sh
"$RUN_NATIVE" "$bin/reel" "$project/Live.ufilm" --set scenes 1 \
  --check --save --4k --movie "$project/Live.mov"
"$RUN_NATIVE" "$bin/studio" --film "$project/Live.ufilm" \
  --4k --frame 35 --png "$project/Opening.png"
```
