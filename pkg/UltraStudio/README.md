# UltraStudio

[Play a cinematic scene on Metal](realtime/) with `--realtime --4k` or measure completed frames with `--realtime --4k --bench-frames 300`.

[Direct a scene in Ultra](../UltraEngine/film/cinema/) or try [UltraUmbra](../../examples/ultraumbra/). Use the [director commands](director/) to inspect a time, check framing, preview the live scene, render at 30 or 60 fps or save an editable project.

[Perform an interactive shot](../../examples/ultrarelay/) with `director_play take channel limit_ms`. A click or Space sends payload 1 to the chosen channel, R restarts and Esc cancels. Pass 0 for the full duration. The [recording](../UltraEngine/runtime/program/) can be resampled, baked or cut into a film.

[Write a movie in Ultra](../UltraEngine/film/) and open its generated timeline and scenes here. Use `--film PROJECT.ufilm --check` to check the cut, then `--draft` or `--final` to select the sampling quality for embedded 3D scenes.

UltraStudio is a native Apple silicon app for editing films, animating 3D shots and testing small games. Start in **Projects**. Open or create a film (`.ufilm`) or a scene (`.uestudio`). Meridian and Circuit are sample scenes. [UltraEngine](../UltraEngine/) supplies the project types and runtime.

## Cut a film

1. Choose **New film**, save it to a writable folder and use **⌘I** to append a local MOV, MP4 or M4V. Studio copies the picture source into your project. To use a scene, render its movie first.
2. Scrub the ruler or press Space. Select a cue to change timing, source trim, level or fades in the inspector. Hold Shift for larger steps. Pictures cannot overlap.
3. Press **⌘T** for a title or **⇧⌘T** for a caption. Edit the selected text or create a cue at the playhead. Return commits and Escape cancels. **C** switches captions on or off, including for export.
4. Save with **⌘S**. Click **Output** above the Program monitor to switch between 1080p and 4K. Use **⌘E** to render a 30 fps QuickTime movie. Keep the project file and its media together.

| Film keys | Action |
| --- | --- |
| Space, ← / →, Shift + arrow | Play or pause, step one frame, step ten frames |
| Option + ← / →, Home / End | Move between picture edits, seek to either end |
| ↑ / ↓, ⌘Z | Select a cue, undo the last edit |
| ⌘O, ⌘W, ⌘Q | Open another film, return to Projects, quit |

Movie import reads picture only. To add sound, place raw signed 16-bit little-endian stereo PCM at 48 kHz in the film folder and add a sound cue to the text project while closed. The inspector can adjust it after reopening. Playback may skip pictures on slow decodes. Export samples every frame and includes the stereo mix.

### Film file

The header is three lines with the format, duration in frames and name. This example plays one second of black with a centered title.

```text
UltraFilm 1
30
Opening
1 0 30 0 0 0 1000 #black
2 0 30 5 5 0 480 62 1 16777215 Opening
```

Each cue starts with `kind start duration fadeIn fadeOut` in zero-based frame time. Use space-separated integers followed by a path or text to the end of the line.

- Picture (1) and sound (3) end in `trim gain path`. A gain of 1000 is unity. Use relative media paths. Pictures can also use `#black`, `#field`, `#grid` and `#orbit`.
- Title (2) and caption (4) end in `x y size style decimalRGB text`. Positions use the 1920 × 1080 frame and x of zero centers the text. Styles 0–5 select regular, semibold, monospace, typewriter, particles and boxed monospace. The two animated styles take ASCII.
- A film holds up to 5,400 frames and 256 cues. Each sound source is limited to 64 MiB and combined input sound to 128 MiB. Studio uses 64-bit chunk offsets when needed for movies larger than 4 GiB. Allow plenty of free space for Photo JPEG and the temporary output file.

## Make a shot

1. Select **Animate**. Click a ring in the viewport or search for it in the Outliner. The inspector shows its keyed transform, material and motion curves.
2. Scrub the ruler to an empty frame. Drag an angle left or right to change the pose. For a static object, set the first key with **K**, move to another frame, then change its pose. Editing a keyed object records a key at the playhead.
3. Drag a diamond to retime a key. Occupied destinations keep the existing key. The first lane follows selection. Scroll the other lanes to reach more tracks.
4. Drag the background to orbit and scroll to zoom. In Move, Rotate or Scale, drag the object itself. Hold Option while dragging to orbit. Snap constrains position drags to five-unit increments. Select a field to type a value, then press Return. Colors take six hexadecimal digits.
5. Click **Save as** for a local `.uestudio` project. **PNG 4K** renders a 3840 × 2160 still. Click **1080p** beside **Movie** to switch to 4K, then click **Movie** to export eight seconds of silent Photo JPEG video as a QuickTime file. Escape cancels the export. Both exports hide selection and the editor grid. Choose a fixed view or a moving camera in the toolbar before rendering. Try Dolly with Meridian or Macro with Atlas.

## Set up a shot

A scene with [camera keys](../UltraEngine/runtime/editor/shot/) opens in **Camera Keys**. Scrub the timeline to see the shot. For command-line rendering select `--camera-keys` after `--open FILE` to require an authored track. Use `--manual`, `--dolly` or `--macro` to override the view. A film follows the embedded keys automatically.

Use **Camera** to switch between your own framing, **Dolly** and **Macro**. Press Space to preview a move. The paused editor keeps your working view so you can still select and move objects. Choose **Globe** in the Meshes shelf to paint a planet, or **Sphere** for a plain surface.

The scene toolbar shows three more controls in windows wider than 1130 points.

- **Final** switches to **Draft**. Draft uses a single Metal sample per pixel at the selected resolution. Final adds shutter and lens sampling, reflections and highlight diffusion. PNG always uses final quality.
- **30 fps** switches to **60 fps**. Studio renders 480 distinct sample times along the same 240-frame timeline. The scene clock and the film editor stay at 30 fps.
- **Shutter** starts at 180°. Click to choose 90°, off, 360° or 180°. Smaller angles reduce blur on fast-moving objects. Off freezes the pose at the center of each exposure.

These settings belong to the current session. In batch mode, put the options before the output. Use `--4k` (3840 × 2160) or `--1080p` (1920 × 1080, the default) for scene movies and film movies or stills. Scene movies also accept `--draft` or `--final` (the default).

`--fps` accepts 30 or 60. `--shutter` takes whole degrees from 0 through 360. Both apply to scene movies. For final movies and 4K stills, `--aperture` sets the lens radius in thousandths of a scene unit (0 through 32000, 0 for pinhole) and `--focus` sets the focal plane in scene units (0 through 50000, 0 for automatic). Omit the aperture to use the lens preset. See [shot sampling and limits](../../docs/rfds/RFD0045-shot-rendering.md).

## Build a game

Open **Circuit** and press **Playtest**. Collect the three gold spheres and enter the green goal. Escape returns to authoring with the scene and history intact. Try changing the layout of the gates before replaying.

To start from scratch, choose **New** then **Game**. Add a sphere from **Content**, give it the **Player** role and position it clear of any walls. Add a second shape, move it aside and give it **Goal**. Add optional **Pickup** and **Wall** objects. Choose **Playtest**. The simulation needs one player, at least one goal and a clear spawn. Movement runs at 60 Hz on XZ. Gameplay objects use their starting footprints. Keyed scenery keeps moving.

| Input | Action |
| --- | --- |
| ⌘N, ⌘O, ⌘S, ⇧⌘S | New, open, save, save as |
| ⌘1, ⌘2, ⌘3 | Layout, Animate, Game |
| ⌘F, Return, Escape | Search by name, type or role, keep the filter, clear the filter |
| Q, W, E, R | Select, move, rotate, scale |
| ⌘D, Delete, Return | Duplicate, remove, rename selection |
| ⌘Z, ⇧⌘Z | Undo, redo |
| Space, ←, →, Shift + arrow | Play or pause, step, jump to either end |
| K, G, F, Tab | Toggle key, grid, reset view, solo viewport |
| ⌘E, ⇧⌘E | Render still, render movie |
| ⌘R, WASD or arrows, R, Escape | Playtest, move, restart, return to editing |

Click the project title to rename it. Save again after changing the playhead if you want that frame restored on open. The history holds 32 changes. The project stores up to 32 primitive objects, their names, roles, current frame, selection and animation tracks. Camera orbit, zoom, grid, tools and panel settings are session state. Names are 1–31 printable ASCII characters. Paths support Unicode.

The curve display is read-only. Drag keys in the sequencer or edit values in the inspector. The scene editor previews a single scene, with a fixed eight-second duration and seven primitive types. External mesh import, scripting, a general physics editor and standalone game packaging remain open.

## Check a batch job

Time arguments to `--at` take a unit such as `0.5s` or `500ms`. Counts such as `--frame`, `--capture` and `--live-ms` take decimal digits alone. For example, use `--live-ms 500`. The player accepts either a timed preview or a frame benchmark per run. An invalid argument reports the option and the reason.

## Rebuild on macOS ARM64

Use a verified native compiler and the repository's [confinement instructions](../../tools/ultraboot/ci/README.md). Run from the root with `ULTRAC` pointing to the compiler launcher and `RUN_NATIVE` pointing to the native execution launcher for a writable scratch root. The packaging helper emits the icon and property list with Ultra's native bundle library.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
work=$(mktemp -d "$TMPDIR/Studio.XXXXXX")
app="$work/UltraStudio.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
bin="$app/Contents/MacOS/UltraStudio"
"$ULTRAC" build --native --deny-legacy-ptrs --strip --lib-dir lib pkg/UltraStudio/main.ultra -o "$bin"
"$ULTRAC" build --native --strip --lib-dir lib pkg/UltraStudio/pack/main.ultra -o "$work/pack"
"$RUN_NATIVE" "$work/pack" "$app/Contents/Info.plist" "$app/Contents/Resources/AppIcon.icns"
"$RUN_NATIVE" "$bin" --meridian --screenshot "$work/Studio.png" --save "$work/Meridian.uestudio"
"$RUN_NATIVE" "$bin" --open "$work/Meridian.uestudio" --dolly --fps 60 --shutter 180 --frame 87 --png "$work/Still.png" --movie "$work/Shot.mov"
"$RUN_NATIVE" "$bin" --open "$work/Meridian.uestudio" --dolly --4k --draft --fps 60 --movie "$work/Draft.mov"
"$RUN_NATIVE" "$bin" --circuit --save "$work/Circuit.uestudio" --playtest --screenshot "$work/Playtest.png"
```

Use **Open** inside Studio to load a document. The app bundle is a local development build. The packaging helper does not install, notarize or publish it. The UI uses AppKit, CoreText and native file panels. [RFD 0043](../../docs/rfds/RFD0043-studio.md) describes the rendering and platform boundaries.

## Render a saved film

Set `film` to the absolute path of a saved project. Use new output names.

```sh
"$RUN_NATIVE" "$bin" --home --screenshot "$work/Projects.png"
"$RUN_NATIVE" "$bin" --film "$film" --frame 0 --screenshot "$work/Edit.png"
"$RUN_NATIVE" "$bin" --film "$film" --movie "$work/Captioned.mov"
"$RUN_NATIVE" "$bin" --film "$film" --4k --movie "$work/Master.mov"
"$RUN_NATIVE" "$bin" --film "$film" --clean --movie "$work/Clean.mov"
```

Use `--frame N --png FILE` to render the picture alone, or `--frame N --capture COUNT FILE` for a silent recording of the workspace. For scene rendering use `--open FILE` followed by `--macro` or `--dolly`. See [RFD 0044](../../docs/rfds/RFD0044-studio-film.md) for the timeline and [RFD 0047](../../docs/rfds/RFD0047-native-movies.md) for native rendering, encoding and output limits.

## Test Studio

A directory containing `main.ultra` runs as one application. To include the standalone tests in its submodules, use the verified native CLI launcher from the repository root on macOS ARM64.

```sh
export ULTRA_LIB_PATH="$PWD/lib"
git grep -l '^test ' -- 'pkg/UltraStudio/*.ultra' | xargs "$ULTRA" test
```

Here `ULTRA` points to the confined `ultra` launcher. The command includes the director, film, archive, platform, realtime and viewport tests.
