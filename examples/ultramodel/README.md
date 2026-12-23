# UltraModel · Hat at sea

Build a straw hat at the edge of a ship's table, trace a still or render a five-second loop. The Blender reference guided the composition and materials. Every vertex, texture, camera ray and output pixel in this example is generated in Ultra. The scene needs no external geometry or image files.

[Watch the loop or rebuild it in your browser](https://ultra.leostera.dev/examples/ultramodel/)

## First frame

Unzip the download. Keep `ultramodel`, `ultraray` and `lib` together. Run the following from the `ultramodel` directory with the Ultra CLI installed.

```sh
ultra build main.ultra -o ultramodel
./ultramodel frame.png 0 960 12
./ultramodel alternate.png 39 960 12 110 95 30 8
./ultramodel mesh stern.scene
```

The first command builds the native program. The second writes a PNG. The third rotates the hat by 30 degrees, widens its brim, lowers its crown and rebuilds the table with eight planks. The last exports the geometry and traversal tree in UltraRayTrace's uncompressed `URAY0001` format. The camera, sea and lighting are evaluated separately in `sunlight.ultra`.

## Render the film

```sh
./ultramodel loop 960 32 24 | \
  ffmpeg -f rawvideo -pix_fmt rgba -s 960x540 -r 24 -i - \
  -vf 'scale=out_color_matrix=bt709:out_range=tv,format=yuv420p' \
  -color_primaries bt709 -colorspace bt709 -color_trc bt709 \
  -c:v libx264 -preset slow -crf 14 -g 120 -movflags +faststart -an stern.mp4
```

Ultra renders the complete sequence into a raw RGBA stream. FFmpeg converts the color format and encodes H.264 in MP4. If you change the width or frame rate, match the FFmpeg input settings. A 24 fps loop contains frames 0 through 119. Frame 120 of the still command repeats frame 0 exactly.

| Command | Positional arguments after the command |
| --- | --- |
| `./ultramodel file.png` | frame, width, samples, brim, crown, turn, planks |
| `./ultramodel loop` | width, samples, frames per second, brim, crown, turn, planks |
| `./ultramodel mesh file.scene` | brim, crown, turn, planks |

Omit trailing arguments for defaults. The frame defaults to 0 and ranges from 0 to 120. Width defaults to 960 and must be a multiple of 16 between 64 and 4096. Height is 9/16 of the width. Samples per pixel range from 1 to 256 and default to 12. The film uses 32. Frame rate ranges from 1 to 60 and defaults to 24.

| Control | Default | Range |
| --- | ---: | ---: |
| Brim radius | 100% | 88–112% |
| Crown height | 100% | 75–125% |
| Rotation | 0° | −180° to 180° |
| Planks | 7 | 4–12 |

## How the scene is built

- `mesh.ultra` builds triangles, sweeps profiles, transforms selected vertices and bakes a spatial search tree. One metre is 250,000 units. Direction vectors use 14 fractional bits.
- `hat.ultra` forms the crown and brim, braids straw around them and adds the cotton band, repairs and loose fibres.
- `stern.ultra` assembles the beveled boards and twisted line from `joinery.ultra` with the rail, turned spindles, rigging and citrus from `vessel.ultra`.
- `model.ultra` validates parameters, bakes the scene and checks its layout for UltraRayTrace. The default film mesh has 997,047 triangles.
- `sunlight.ultra` directs the moving camera, defocus, weathering, shadows and ocean reflection. It calls the same triangle traversal and material routines as UltraRayTrace.
- `main.ultra` distributes native rows over CPU threads. `web.ultra` exposes the same rendering path to one browser worker. The JavaScript host handles controls, playback, transfers and downloads.

## Test and run in WebAssembly

From this directory, a self-hosted `ultrac` can run the tests and build the worker module.

```sh
ultrac test --native tests.ultra --lib-dir ../lib
ultrac build --native --target wasm web.ultra --lib-dir ../lib -o ultramodel.wasm
```

Use a fresh instance per render. Call `web_render(brim, crown, turn, planks, frame, detail)` with integer arguments. A nonzero result is the triangle count. Frame ranges from 0 to 119. Detail 0 draws a 768 × 432 preview with four samples per pixel and a simpler weave. Detail 1 uses the full 960 × 540 film settings with 32 samples and takes considerably longer. The module has no host imports.

Query `web_width()`, `web_height()` and `web_pixels()` after building. Call `web_rows(first, count)` for each strip and read the RGBA rows from memory after the call. A strip also traces its neighboring rows so the depth-of-field filter is independent of strip order. Once all strips are complete, call `web_png()` and `web_png_size()` to read the final PNG. Refresh the memory view after calls that can grow memory.
