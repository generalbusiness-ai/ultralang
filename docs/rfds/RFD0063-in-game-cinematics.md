# RFD 0063 · Hand a running shot to the player

## Decision

The director borrows the existing game scene. [UltraEngine's take clock](../../pkg/UltraEngine/film/take/lib.ultra) tracks the absolute frame across the opening and the encounter. The [native arena](../../bench/showcases/native/arena.ultra) sets up one encounter and samples its initial state while the director owns the camera. The first player update uses tick zero. A second scene, a movie player or a reset at the transition would lose live input or motion history.

## Picture and control

At 60 Hz the opening occupies frames 0 through 359. Camera and actor channels approach the player pose with a quintic ease. The [foundry](../../bench/showcases/native/fps/play.ultra) blends toward the actual mouse aim. The [chapel](../../bench/showcases/native/rpg/opening.ultra) returns to the same projection used for click targets. Both use an independent pose time before combat so the renderer always receives a nonnegative jitter index.

A cut invalidates the previous view. An adjacent handoff keeps it. A dropped picture invalidates history on the next draw. Return jumps directly to the player and clears transient clicks. R builds a new encounter. During ordinary play the arena pauses when the window loses focus. The deterministic capture feeds movement, attacks and spells through the player input path.

## Sound

Each tick spans 800 stereo sample pairs at 48 kHz. Place contacts using absolute frame times, including when a frame falls between milliseconds. Prepare the [clips and room responses](../../bench/showcases/native/sound/voices.ultra) before play. Keep a looping ambience, a directed take with a decay past the handoff and bounded action voices. A strike briefly lowers the background level. Skip discards the unplayed take. A normal handoff leaves its reflections audible.

Starting individual device players during combat can stall the main thread beyond a picture deadline. The [Studio mixer](../../pkg/UltraStudio/platform/mixer.ultra) starts a shared device graph ahead of the first frame. A trigger queues a buffer on a running node. Game logic also drives the offline stereo mix, which can be checked at exact samples. Hardware output latency and the display refresh phase vary independently.

## Verification

For each [game](../../bench/showcases/native/README.md), run `--opening --trace-ms 11000` with a 3840 × 2160 drawable. Check tick 360, adjacent view history, completed and observed frames and the GPU time budget of 16.67 ms. Inspect presentation intervals separately. A display can refresh at a different rate. Use `--opening --profile 3840` to include CPU simulation, mixing, GPU submission and a blocking wait in an offscreen run. The movie export is a separate quality check and includes encoding time.
