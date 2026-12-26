# RFD 0060 · Play a film on the game clock

## Decision

[Studio's player](../../pkg/UltraStudio/realtime/) evaluates the same [shot program](RFD0059-cinema.md) used for export and sends one pose per picture to a dedicated [Metal renderer](../../pkg/UltraEngine/render/metal/cinema.ultra). Run `./UltraUmbra Umbra.ufilm --realtime --4k` to direct a shot with sound, pause on the action and step either way. The player can also open saved scenes. It leaves the timeline and file formats unchanged.

## Timing and picture

The playback clock drives a 60 Hz picture and 48 kHz stereo sound. Compute each time from its index. Seek the soundtrack and picture together on a jump. When rendering runs late, advance to the current tick so the next cut and its sound stay together. Playing exported frames would require a new export after each script edit.

The existing offline renderer integrates multiple poses across the shutter. Sampling once per frame keeps camera, lighting, material and actor changes live at the cost of temporal blur. The default live pass shades at the chosen output resolution, then filters highlights and uses depth for lens blur. Thin silhouettes and occlusion edges can differ from an export. Draft skips the second pass. Window size affects presentation only.

## Scope and verification

Playback accepts continuous scene clips with optional PCM audio. Studio rejects unsupported tracks, gaps and overlays before playback. The existing preview and export tools remain available for those edits.

Use `--bench-frames 300` to measure the complete five seconds of [UltraUmbra](../../examples/ultraumbra/) after one warm-up frame. This includes evaluating poses, encoding commands and waiting for the GPU. Use `--live-ms 5000` separately to inspect playback with audio, including repeated and skipped ticks. Neither measure establishes physical scanout. Compare a still at the same time using `--at 2.47s --png Contact.png` and the offline preview.
