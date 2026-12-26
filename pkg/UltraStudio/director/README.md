# Direct a film from the command line

[Play a live program or saved scene at 60 Hz](../realtime/) with `--realtime`. Add `--4k` for 3840 × 2160, `--at 1.5s --png Still.png` for a single frame or `--bench-frames 300` for timing.

Import `UltraStudio/director` to declare controls once and use the returned values in your [film script](../../UltraEngine/film/). Read the controls before building scenes or generating sound. A program that needs to inspect settings before doing any work can call `director_inspect` directly.

```ultra
use UltraStudio/director

fn main () effects(io,state,trap)
  s = film_script "Pulse"
  d = director s
  beats = director_int d "beats" 6 2 12
  rate = director_float d "rate" 1.0 0.5 2.0
  labels = director_flag d "labels" 1
  finish = director_choice d "finish" "cold" "cold|gold|rose"
  impact = director_time_ns d "impact" 500000000 0 2000000000
  if !(director_valid d); println s.error; return 1; end
  length = i64_from_f64 ((f64_from_i64 (beats*30))/rate)
  film_clip s "#grid" 0 length
  if labels
    at = impact*30/1000000000
    if at < length; film_caption s finish at (length-at); end
  end
  return director_run d
```

Give the project location first, followed by up to 32 `--set NAME VALUE` pairs and then the action. Use `--params` on its own after the settings to inspect the result. It needs no existing project, media files or picture cues and opens no Studio host.

```sh
./pulse Pulse.ufilm --params
./pulse Pulse.ufilm --set finish gold --set rate 0.8 --set impact 1.5s --params
./pulse Pulse.ufilm --set labels off --set beats 8 --check --save
```

The second command prints the following rows in declaration order.

```text
beats int [2, 12] default=6 value=6
rate float [0.5, 2] default=1 value=0.8
labels flag [0|1] default=1 value=1
finish choice [cold|gold|rose] default=cold value=gold
impact time [ns|ms|s] [0ns, 2000000000ns] default=500000000ns value=1500000000ns
```

| Declaration after `d` and the parameter name | Accepted override |
| --- | --- |
| `director_int` with default, low, high | Decimal integer, at most ten characters including a minus sign |
| `director_float` with default, low, high | Finite decimal, including scientific notation |
| `director_flag` with default 0 or 1 | `0`, `no`, `off`, `false` or `1`, `yes`, `on`, `true` |
| `director_choice` with default and a pipe-separated string | One exact, case-sensitive entry |
| `director_time_ns` with default, low, high in nanoseconds | Signed decimal with `ns`, `ms` or `s`. Up to zero, six or nine fractional digits respectively |

Bounds are inclusive and apply to defaults too. Omitted settings retain the declared defaults. Empty values, repeated declarations or overrides, and unknown names fail. A script retains its first error in `s.error`. Call `director_valid d` after all declarations before using values for side effects. It returns 1 on success. Both `director_run d` and `director_inspect d` validate the controls and return process status, with 0 for success.

## Preview without saving

```sh
./pulse Pulse.ufilm --set finish rose --preview
./pulse Pulse.ufilm --preview --live-ms 300
```

Preview starts playback in a read-only Studio window. Press Space to pause or resume, drag the ruler to scrub, use the arrow keys to step and press C to toggle captions. Esc closes the preview. The second example closes the window automatically after 300 ms. This timed mode also requires a desktop session.

Preview alone writes no files. Use `--save` explicitly with a fresh project path to publish the timeline, embedded scenes and staged PCM. Open that project in Studio to edit it. Use `--check` for an offscreen check.

## Export at 30 or 60 fps

```sh
./pulse Pulse.ufilm --save --fps 30 --movie Pulse30.mov
./pulse Pulse.ufilm --fps 60 --shutter 180 --movie Pulse60.mov
./UltraStudio --film Pulse.ufilm --fps 60 --movie Reopened60.mov
```

Choose the rate before `--movie` or `--capture`. The default is 30 fps. Both rates use the same 30 Hz edit positions for `--frame`, cue lengths, trims and capture lengths. A 30-frame edit produces one second of picture and 48,000 stereo sample pairs at either rate. Screen captures remain silent.

At 60 fps, the movie samples executable scenes twice per edit frame, evaluating each half-frame at its absolute time. Saved scenes use the editor's interpolated keys. Imported footage, built-in backgrounds, fades and text advance on the 30 Hz edit clock. The shutter angle sets exposure duration relative to the output frame interval. Use `--shutter 0` to sample a single instant.

## Inspect executable shots

Use the [UltraUmbra example](../../../examples/ultraumbra/) to try each command with the same settings.

```sh
./UltraUmbra Umbra.ufilm --set impact 1.65s --inspect 1649.999999ms
./UltraUmbra Umbra.ufilm --set impact 1.65s --scout
./UltraUmbra Umbra.ufilm --set impact 1.65s --final --at 1.65s --png Contact.png
```

`--inspect` prints the camera, light and each actor at the requested timeline instant. `--scout` summarizes center visibility and peak motion between edit frames for each programmable cue. Both run without opening a Metal window. Use either on its own after the settings.

`--at` positions the playhead and includes the fractional offset for PNG stills. Use ns, ms or s, ending before the film duration. `--frame` clears that offset. A saved scene uses its interpolated keys at 1/256 of an edit frame. Screenshots and playback use the containing edit frame. Movie export always renders the full timeline.
