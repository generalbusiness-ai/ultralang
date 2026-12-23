# UltraRayTrace

Orbit a woven hat and change the studio lighting at https://ultra.leostera.dev/examples/ultraray/. The camera, surface shading, depth of field, visibility tests, diffuse bounce and color conversion all run in Ultra. The native and browser builds use the same Ultra mesh decoder, ray tracer and PNG encoder.

## Run the example

Unzip the example, enter its folder and use the self-hosted Ultra CLI. The download contains hat.scene. In an UltraLang checkout, build the renderer first, then run `./ultraray unpack hat.scene hat.bin` in examples/ultraray to create that file.

```sh
ultra build main.ultra -o ultraray
./ultraray hat.scene frame.png 1280 8 0 0 8
./ultraray hat.scene side.png 1280 8 30 -45 8
ultra test tests.ultra
```

The two paths select the input mesh and output PNG. The five optional numbers set width (64–7680 in multiples of 16), samples per pixel (1–256), camera yaw and light rotation (both −180° to 180°), and threads (1–64). Defaults are 960, 4, 0, 0 and the available CPU count capped at 64. Output is 16:9 RGBA8. Each pixel has its own deterministic sample sequence, so thread count does not affect the image.

## Choose the geometry

- **Woven reference** is a new 3D model based on a concept still. The bundled preview has 202,870 triangles. Full detail has 3,154,262.
- **Original mesh** is the earlier Blender model with a tighter weave and a lower crown. It has 179,574 triangles in preview and 3,733,936 at full detail.
- The browser fetches a single preview first. Choose Render full detail to fetch the selected full mesh (32–38 MB, roughly 600 MB working memory) and use 1536 × 864 at 16 samples or 3840 × 2160 at 24. Dragging or relighting returns to the fast mesh. Use Save PNG after the frame finishes.
- The small source download includes the Woven reference preview. The Studio archive also includes both full meshes in geometry/ and original/ and the second preview in original.bin. To render a full mesh offline, skip the curl command below if that directory already exists. Leave about 500 MB of free space for each unpacked scene and choose a fresh output path.

```sh
mkdir -p geometry
curl -fsS 'https://ultra.leostera.dev/examples/ultraray/geometry/hat-[0-7].bin' -o 'geometry/hat-#1.bin'
./ultraray unpack woven.scene geometry/hat-*.bin
./ultraray woven.scene woven-4k.png 3840 24
```

For the original mesh, substitute original for geometry and woven in those commands. To create new packed pages from an existing preview, build the included packer with `ultra build tools/pack.ultra -o pack`, make an empty folder named packed and run `./pack hat.scene packed 1`. Use eight pages for the full models.

## Read the source

1. trace.ultra traverses a depth-first bounding volume hierarchy. A miss follows the escape index to skip a subtree. A leaf tests four triangles with two-sided Möller–Trumbore intersections.
2. render.ultra generates jittered camera rays, interpolates vertex data, shades three rectangular lights with occlusion rays, and estimates one indirect diffuse bounce on straw. The red fabric uses a softer fill. The stage is an analytic surface. Fixed-point units are 4 µm for position, Q14 for directions and Q12 for light. RGB accumulates in linear space before a highlight shoulder and square-root display transfer.
3. tools/pack.ultra packs triangle attributes into indexed, compressed pages. geometry.ultra decompresses the pages, expands each vertex and builds the bounding volume hierarchy. png.ultra encodes the final RGBA frame. Both codecs use Ultra’s encoding/zlib library.
4. main.ultra distributes scanlines to native threads. web.ultra defines the browser presets, orbit controls and entry points for loading a scene, rendering a strip and exporting a frame. tests.ultra covers triangle intersections, malformed inputs, tiled output and PNG chunks.
5. The browser bridge fetches data, links a larger memory to the standalone Wasm module, schedules strips across workers, passes input, displays pixels and saves files. Cross-origin isolation enables shared memory. Other environments use a single worker.

This is a fixed-scale studio example. The scene loader expects trusted URAY0001 files prepared for the supplied geometry, with bounded edge lengths and coordinates. It does not interpret Blender shader graphs. The lighting, approximation of indirect light and display transform differ from Cycles.
