# Write a film in Ultra

[Program a camera and its subjects](cinema/) together at any time. [UltraUmbra](../../../examples/ultraumbra/) shows how to drive picture and sound from the same event.

[UltraRelay](../../../examples/ultrarelay/) records live input into an editable scene with `film_take`. [Compose sequences](compose/) with `film_sequence` to reuse the shot, sound and overlay timing inside another edit.

Start with [Iris](../../../examples/ultrafilm/main.ultra) for a moving 3D sculpture or [the six-shot reel](../../../bench/showcases/native/reel.ultra) for an edit of recorded gameplay. This example needs no source media.

```ultra
use UltraStudio/director

fn main () effects(io,state,trap)
  s = film_script "Contact"
  d = director s
  length = director_int d "length" 90 60 210
  film_clip s "#orbit" 0 length
  film_fade s 8 12
  film_title s "CONTACT" 0 length 0 460 100 FILM_PARTICLES 0xffffff
  film_clip s "#black" 0 (film_seconds 2)
  film_title s "getultra.dev" length 60 0 500 48 FILM_TERMINAL 0xffbd75
  return director_run d
```

## Try the 3D example

On an Apple silicon Mac, use the [verified native toolchain](../../../tools/ultraboot/ci/README.md) from the repository root. Set `ULTRAC` to the compiler launcher, `RUN_NATIVE` to the native execution launcher and `TMPDIR` to their writable scratch directory. Build once, then change the sculpture from the command line.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
out=$(mktemp -d "$TMPDIR/iris.XXXXXX")
"$ULTRAC" build --native --deny-legacy-ptrs --strip --lib-dir lib \
  examples/ultrafilm/main.ultra -o "$out/iris"
"$RUN_NATIVE" "$out/iris" "$out/Iris.ufilm" --set bands 7 --set twist 2450 \
  --check --draft --frame 51 --png "$out/Sketch.png"
"$RUN_NATIVE" "$out/iris" "$out/Iris.ufilm" --check --save --4k \
  --frame 51 --png "$out/Still.png" --movie "$out/Iris.mov"
```

The first argument gives the project location and anchors relative media paths. Put `--set NAME VALUE` pairs immediately after it. Inspect [typed parameters](../../UltraStudio/director/) with `--params`. Omitted values use the defaults in source. Unknown names, duplicates and out-of-range values fail. Use fresh output paths in existing folders.

- `--check` samples the first and last frame of every clip, measures text against the design frame and checks the sound mix for clipping. It can miss errors inside a clip.
- `--preview` starts playback directly from the script. Scrub the ruler or press Space to pause. Press Esc to close. The preview window is read-only.
- `--save` writes the ordinary editable `.ufilm`, each embedded `.uestudio` scene and each staged `.pcm` source. Referenced external clips stay in place. Each file is written atomically. Keep new takes in separate folders.
- `--frame N --png FILE` samples one frame. `--movie FILE` always renders the whole edit. The default is 1080p. Use `--4k` for 3840 × 2160. Add `--draft` for faster 3D scene sampling. `--clean` hides captions.
- [`--fps 30` or `--fps 60`](../../UltraStudio/director/#export-at-30-or-60-fps) sets the output rate. At 60 fps authored scenes get a second sample between edit frames. The cut length and 48 kHz audio stay unchanged.
- Open the saved film in [UltraStudio](../../UltraStudio/README.md) to scrub, adjust cues and export. Open the scene separately to move parts or edit keys. Reopen the film to reload a changed scene. Changes made in the editor stay in the project files. Rebuilding from source starts a new take.

## Compose a timeline

Import `UltraEngine/film` alone to build, test or serialize on the CPU. `UltraStudio/director` brings in the same constructors and the native host. While editing, use `film_snapshot s` to get a `Result<Film, str>`. The snapshot checks the cut against the same file format Studio reads. A caption can run past the current picture while you are still adding shots. A failed snapshot leaves the script open for the next clip.

```ultra
s = film_script "Rough cut"
film_clip s "#black" 0 30
film_caption s "Across a cut" 25 6
film_clip s "#grid" 0 15
match film_snapshot s
  Ok(cut) => println "{cut.frames} frames"
  Err(reason) => println reason
end
```

For a final cut, `film_resolve s` returns the detached `Film` or zero and records the first failure in `s.error`. The director does this automatically. Both functions report any earlier authoring error. Later edits leave a successful snapshot unchanged.

| Call | Result |
| --- | --- |
| `film_script name` | Start at frame zero. Read `s.cursor` to mark the next cut. |
| `film_clip s path trim frames` | Append a movie, a previously defined scene, or a built-in background. Advance by the clip length. |
| `film_scene s path doc trim frames` | Snapshot a keyed scene under a new relative `.uestudio` path and append it. |
| `film_title s text at frames x y size style rgb` | Draw on a 1920 × 1080 design frame. Use x = 0 to center. |
| `film_caption s text at frames` | Add a centered, removable subtitle. |
| `film_sound s path at trim frames gain` | Mix a 48 kHz signed 16-bit little-endian stereo PCM file. Unity gain is 1000. |
| `film_pcm s path data at trim frames gain` | Snapshot headerless PCM bytes in the same format under a unique relative `.pcm` path. Mix the selected frames immediately from memory. |
| `film_fade s attack release` | Fade the most recently added cue. Both durations must fit. |
| `film_seconds n` and `film_beat bpm index` | Convert whole seconds or an absolute beat position to an edit frame. Out-of-range results return −1. |

Picture advances time. Sound and lettering can overlap and cross cuts. Frame zero is the start and the end is exclusive. The clock is 30 fps, including trims of 60 fps footage. An edit holds at most 5,400 frames and 256 cues. A scene holds 32 objects and 240 keyed frames. [Camera keys](../runtime/editor/shot/) on the scene control the orbit, height, distance, focus, aperture and cuts. Scenes without keys follow Studio’s dolly preset.

Built-in pictures are `#black`, `#field`, `#orbit` and `#grid`. Text styles are `FILM_REGULAR`, `FILM_BOLD`, `FILM_MONO`, `FILM_TERMINAL`, `FILM_PARTICLES` and `FILM_LABEL`. Particle and terminal titles accept printable ASCII. For a custom 3D source, use [the document primitives](../runtime/editor/document/) and key the poses before inserting the scene.

## Stage sound from memory

One film frame holds 1,600 stereo sample pairs or 6,400 bytes. Supply the entire source to `film_pcm` once. Reuse it at other positions with `film_sound` and the exact same path. For example, a three-frame source named `clicks` can supply two cues.

```ultra
film_pcm s "Clicks.pcm" clicks 0 0 2 1000
film_sound s "Clicks.pcm" 8 2 1 750
```

Neither cue moves the picture playhead. A sequence keeps one copy across repeats. A different source under the same name, an external file with the same name or a spelling that differs only in ASCII case conflicts with the stage. Studio accepts up to 64 MiB per PCM source and 128 MiB of distinct PCM sources per edit.
