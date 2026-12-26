# Play a cinematic scene on Metal

Use the [UltraUmbra](../../../examples/ultraumbra/) executable to play its scene and generated stereo sound directly. The project path anchors relative asset names. Playback leaves the project untouched.

```sh
./UltraUmbra Umbra.ufilm --realtime --4k
./UltraUmbra Umbra.ufilm --set finish copper --realtime --4k --at 1.8s
./UltraUmbra Umbra.ufilm --realtime --4k --at 2.123456789s --png Still.png
./UltraUmbra Umbra.ufilm --save
./UltraStudio --film Umbra.ufilm --realtime --4k
```

Put `--realtime` immediately after any director settings or after `--film PROJECT.ufilm` in Studio. Use a fresh folder when saving. Playback needs a continuous track of `.uestudio` shots, with optional PCM sound. For edits with imported footage, built-in backgrounds, titles or captions, use [the Film preview](../director/).

**Space** pauses or resumes. The left and right arrows move one 60 Hz tick. Hold Shift to move a second. **R** returns to the beginning. **Esc** closes the window. On each seek the sound restarts from the nearest 48 kHz stereo sample pair. A late picture skips ahead on the same clock.

| Option | Effect |
| --- | --- |
| `--1080p` or `--4k` | Render 1920 × 1080 by default or 3840 × 2160, independent of window size. |
| `--final` or `--draft` | Default to two Metal passes with defocus and glow. Use draft for one pass. |
| `--at TIME` or `--frame N` | Start at a time in ns, ms or s, or an edit frame on the 30 Hz timeline. |
| `--png FILE` | Write one frame at the requested time to a new path. The window stays closed unless `--live-ms` is also supplied. |
| `--live-ms N` | Play in a window for at most N milliseconds or until the film ends. |
| `--bench-frames N` | Run 1 to 10,800 offscreen frames, wrapping at the end of the film. |

Live Ultra programs evaluate poses at the requested time. Saved projects interpolate the editor's keys at 1/256 of an edit frame. The realtime renderer samples one instant per picture. The [movie exporter](../director/) also supports shutter integration.

## Measure a run

```sh
./UltraUmbra Umbra.ufilm --realtime --4k --bench-frames 300
./UltraUmbra Umbra.ufilm --realtime --4k --live-ms 5000
```

The first command renders one warm-up frame and then samples the five-second shot at 60 Hz without sleeping. Per-frame CSV rows give the sample time, wall time from pose evaluation through completed Metal work, and Metal's GPU interval, all in nanoseconds. The summary reports the mean, 95th percentile, maximum and count over 1/60 second. These numbers exclude setup, sound playback, window presentation, file output and reporting.

The second command includes window rendering and sound. The live report counts completed Metal command buffers, repeated draws of the same timestamp and skipped playback ticks. A completed command does not establish when the display actually presented the image.
