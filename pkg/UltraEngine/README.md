# UltraEngine

[Build a film from a function of time](film/cinema/). [UltraUmbra](../../examples/ultraumbra/) combines a tracking camera, timed light and mechanical foley, with direct 30 or 60 fps output and editable scene keys.

[Play and record UltraRelay](../../examples/ultrarelay/). Combine [actor rules](runtime/behavior/), [timed events](animation/events/) and [scene programs](runtime/program/) to turn live input into editable animation. [Reuse a cut](film/compose/) or [export a static mesh as GLB](assets/glb/).

Build a fixed-step game or sample a short film at a specific frame. Ultra handles simulation and sampling. The optional native film renderer supplies Metal shading code to the host. Browser examples can present a software framebuffer or send projected triangles and Ultra-generated shaders to WebGL2.

## Create a film or game

[Write a movie in Ultra](film/) with keyed 3D scenes, cuts, sound, titles and captions. Start from [Iris](../../examples/ultrafilm/main.ultra) or the [game reel](../../bench/showcases/native/).

[UltraStudio](../../pkg/UltraStudio/) runs on Apple silicon. Start with a keyed scene or playable level, change a pose or game role, test your edits, and export a 4K still or an eight-second film. The [document, history and playtest runtime](runtime/editor/document/) are portable Ultra. [RFD 0043](../../docs/rfds/RFD0043-studio.md) covers the editor and its limits.

| Runtime task | Module |
| --- | --- |
| Distribute CPU work across cores | [Jobs, worker budgets and dependencies](core/jobs/) and [scaling benchmark](../../bench/engine/scaling/) |
| Evaluate an animation between authored frames | [Document motion](runtime/editor/document/motion.ultra) |
| Encode a camera move and shutter samples | [Shot](runtime/editor/shot/) and [optics](render/optics/) |
| Render native games with Metal | [Scene backend](render/metal/native.ultra), [hardware rasterizer](render/metal/raster/) and [pass scheduling](../../docs/rfds/RFD0051-native-game-rendering.md) |
| Build the native film shader | [Metal](render/metal/) and [shot rendering](../../docs/rfds/RFD0045-shot-rendering.md) |
| Draw the flight examples at 3840 × 2160 in a browser | [Draw stream](render/stream/) and [live 4K cameras](../../docs/rfds/RFD0046-live-flight-rendering.md) |
| Keep nearby parts of a level resident | [Streaming](world/stream/) |
| Pack and verify game assets | [UPAK archives](assets/pak/lib.ultra) and [UltraPak commands](../../docs/rfds/RFD0065-asset-archives.md#tools-and-games) |
| Choose separate camera and shadow lists | [Filtered device](render/device/) and [district benchmark](../../bench/engine/city/) |
| Switch and blend skeletal clips | [Animation controller](animation/controller/) |
| Align mixed PCM to rational video frames | [Audio timeline](audio/timeline/) |

## Edit and render an instrument

[Build the Observatory editor](../../bench/engine/foundry/README.md) to inspect an animated scene in a browser. Orbit, click an object, move it, save the local pose and reopen it. The same Ultra scene drives a frame-indexed film capture. See [RFD 0042](../../docs/rfds/RFD0042-retained-scenes.md) for the device boundary and remaining work.

| Goal | Start here |
| --- | --- |
| Reuse geometry and draw many instances | [Device meshes, materials and shadows](render/device/) |
| Build cylinders and tori | [Surface generation](render/mesh/#turn-a-profile-around-the-y-axis) |
| Inherit named rules and settings across creatures | [Creature models](runtime/prototype/) |
| Instance a saved subtree | [Prefabs](world/prefab/) |
| Reverse edits and restore a pose | [Editor commands](runtime/editor/) |
| Blend two clips and deform an actor | [Skeleton](animation/skeleton/) and [mesh skinning](runtime/play/skin/) |
| Solve a large set of moving spheres | [Indexed physics](physics/#accelerate-larger-scenes) |
| Route through a changing level | [Grid navigation](navigation/) |
| Emit a timed burst of sparks | [Particle pools](effects/) |
| Mix a sound at a moving position | [Spatial audio](audio/) |

## Where to start

| Goal | Import | Read a working example |
| --- | --- | --- |
| Move and replay at 60 Hz | `UltraEngine/core` | [UltraDrift](../../examples/ultradrift/main.ultra) |
| Handle brief taps and held buttons | `UltraEngine/runtime/input` | [UltraBreach](../../examples/ultrabreach/main.ultra) |
| Draw labels, gauges and shapes | `UltraEngine/render/hud` | [UltraOrbit](../../examples/ultraorbit/main.ultra) |
| Blend light on a 2D surface | `UltraEngine/render/surface/effects` | [UltraGlass](../../examples/ultraglass/main.ultra) |
| Draw and pick a solid in perspective | `UltraEngine/render/scene` | [UltraMesh](../../examples/ultramesh/main.ultra) |
| Light a moving mesh | `UltraEngine/render/scene/lighting` | [UltraRift](../../examples/ultrarift/main.ultra) |
| Smooth high-contrast edges | `UltraEngine/render/surface/antialias` | [UltraAfterlight](../../examples/ultraafterlight/main.ultra) |
| Spread the light from bright pixels | `UltraEngine/render/surface/bloom` | [UltraRift](../../examples/ultrarift/main.ultra) |
| Attach an object to a moving parent | `UltraEngine/world` | [UltraAfterlight](../../examples/ultraafterlight/main.ultra) |
| Sample hold, linear or eased keys | `UltraEngine/animation/tracks/scalar` | [Film score](../../examples/ultraafterlight/main.ultra) |
| Step, seek and loop a sequence | `UltraEngine/animation/playback/clock` | [Film capture](../../examples/ultraafterlight/README.md) |

Choose a narrow import for a deployment. `use UltraEngine` loads the complete package, including public functions a small WebAssembly example may never call. The nested `lib.ultra` files group modules for convenience. Leaf modules can be used directly.

## Render a frame

```ultra
use UltraEngine/render/scene

test first_frame
  pixels = ptr_cast(u32, buf_alloc (640*360*4))
  view = scene_create pixels 640 360
  scene_begin view 0 0 0 0 0 0 360
  view.tag = 42
  scene_box view 0 0 600 80 80 80 256 0xffa747
  assert_eq (scene_pick view 320 180) 42
end
```

The caller supplies a contiguous surface with at least `width * height` words and keeps it alive for the view. Allocate a view once. Paint the background each frame. `scene_begin` resets depth, IDs, camera and viewport, leaving the surface colors alone. Use `scene_point` for projection and `scene_visible` for occlusion after submitting opaque geometry. A hit reports the tag of the visible pixel. Background returns −1.

* X points right, Y up and Z forward. The camera looks down positive Z at zero rotation. Pixel rows increase downward. Angles use 4096 units per turn. Focal length is in pixels. A 640-pixel-wide view at focal length 320 spans 90 degrees horizontally.
* `scene_tri` takes world coordinates. `model_tri` and `model_quad` transform local coordinates through a pose. Submit both windings. Triangles clip against both depth planes. `scene_box` shades and culls its own faces.
* HUD shapes and RGB geometry take `0xRRGGBB`. The surface stores little-endian RGBA bytes. `hud_ink` packs a literal, and `fx_rgb` packs three numeric channels. The HUD drawing routines use a fixed 640 × 360 stride. Use the scene API or your own bounds-aware raster code for other dimensions.

## Light and finish a scene

1. Allocate `light_create` once and use `light_set` for the world direction toward the key light and the RGB colors of the key and sky. Submit local-space geometry through `lit_tri` or `lit_quad`. The shader uses the transformed normal, eye position and a gloss value from 0 to 256. Use plain model geometry for self-lit panels.
2. Finish picking and any material passes that read tags and depth. Both flight examples reconstruct visible points from the camera and reciprocal depth for surface detail.
3. Use `aa_create width height` and `bloom_create width height` once per resolution. Call `aa_apply aa pixels bars` before `bloom_apply bloom pixels strength bars frame`. Bars specify how many rows to exclude at each end. Paint interface elements last.
4. If the tags have no remaining readers, `aa_attach width height (ptr_cast(u32, view.ids))` can borrow the tag buffer as scratch. The next `scene_begin` clears it. This saves 31.6 MiB at 3840 × 2160. Keep the color and scratch buffers separate.

The fixed-stride helpers in `surface/effects` use a 640 × 360 canvas. Antialiasing and bloom take their own dimensions. Both cameras keep their allocations across resolution changes. Hosts must read the current Wasm memory after a change and use the returned pixel address.

## Run a game or film

Collect events with `pad_push`. Consume one transition with `pad_tick` on each simulation tick, then read held, pressed and released masks. Clear the pad and gesture state on focus loss. The queue holds 32 snapshots. On overflow the newest state survives, including a release.

For motion, evaluate a root with `pose_set` and compose each local attachment using `pose_child`. Update parents first and keep distinct input and output poses. Each pose stores a world-space origin and basis, so no chain traversal occurs during drawing.

For a shot, append keys in increasing frame order. Check `track_key` for rejection of duplicates, invalid curves or capacity overflow. Sample at `play.frame`. A hold key changes value on the next key's frame. `playback_seek` samples directly and clears loop crossings. `playback_step` keeps the remainder and reports signed crossings. At 60 Hz a ten-second film uses frames 0 through 599.

[UltraRift](../../examples/ultrarift/) uses the camera for its flight guide. [UltraPutt](../../examples/ultraputt/) projects a trajectory using the same simulation that advances the ball. Their scoring, physics and rules live beside the games.

## Build a shared scene

Start with [a pickable indexed box](render/pipeline/). The [camera-cut test](runtime/play/lib.ultra) then puts two moving bodies in front of a textured set, changes cameras during a collision and verifies what the viewer can pick on each frame.

| Task | Module and contract |
| --- | --- |
| Create, attach and remove objects | [World hierarchy and handle lifetimes](world/scene/) |
| Reuse vertices and compute bounds | [Indexed meshes](render/mesh/) |
| Store or load geometry | [UMSH version 1](assets/mesh/) |
| Sample a repeating texture | [Bilinear filters and mip levels](render/material/) |
| Bind meshes, light, cull and pick | [Render passes and GPU streams](render/pipeline/) |
| Move bodies and cast rays | [Fixed-step physics](physics/) |
| Animate transforms and cameras | [Sequences and cuts](animation/sequence/) |

For a game, advance the solver only on fixed ticks. For a film, sample the desired frame with `sequence_seek`. Call `sequence_view` to begin the selected camera and `render_world` to submit the scene. Use separate entities for bodies and animated attachments so two systems never overwrite the same translation. Seeking a camera does not rewind the simulation.

The [initial capability map](../../docs/rfds/RFD0041-ultra-engine-runtime.md) describes current limits and the [scene benchmark](../../bench/engine/) compares both software paths with the GPU stream.

## Check a change

From the repository root, use the verified toolchain to run `ultrac test --native --lib-dir lib --deny-legacy-ptrs pkg/UltraEngine/lib.ultra`. Also run `ultra test pkg/UltraEngine --verify-opt` to compile each test module with its own imports. The full package can supply a dependency that an individual module forgot to import. Run `node bench/showcases/check-layers.mjs` for the import checks and see the [frame results](../../bench/showcases/README.md) for replay methodology. The [architecture decision](../../docs/rfds/RFD0040-ultra-engine.md) describes where a new module belongs.
