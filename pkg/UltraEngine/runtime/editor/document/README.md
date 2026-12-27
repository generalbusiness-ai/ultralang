# Studio projects

[Meridian](meridian.ultra) animates a brass astrolabe. [Circuit](circuit.ultra) is a playable maze built entirely from editable primitives. Both are ordinary documents.

```ultra
use UltraEngine/runtime/editor/document

test edit_a_key
  d = document_create
  document_meridian d
  document_seek d 15
  gem = document_object d d.selected
  old_y = gem.y
  document_begin d
  gem.y += 6
  document_commit d
  assert_eq (document_has_key d d.selected 15) 1
  document_undo d
  assert_eq gem.y old_y
end
```

## Editing

A document has 32 slots. `document_add d kind` and `document_duplicate d id` select and return a slot, or −1 on failure. `document_delete d id` releases a slot. `document_object d id` returns zero for an invalid or empty slot. Deleted slots can be reused. Reacquire the object after structural changes.

Call `document_begin d` before a drag or direct property change. Finish with `document_commit d` or `document_cancel d`. Commands join an open transaction or create their own. Invalid edits roll back. Undo and redo restore the project, frame, selection and revision token. Compare `d.revision` to the last saved token to detect edits. The history retains 32 changes and discards redo only on a new change.

| Property | Range and meaning |
| --- | --- |
| `name` | 1–31 printable ASCII bytes for each object and project |
| `x, y, z` | integer world units from −4096 to 4096, Y up |
| `yaw, pitch, roll` | 4096 units per turn, signed 16-bit angles, larger edits wrap on commit |
| `size` | 1–1024, box or plane half extent, sphere or crystal radius, torus major radius, cylinder radius |
| `minor` | 1–1024, torus tube radius or cylinder half height |
| `rgb, metal, glow` | 0xRRGGBB, metal and glow from 0 to 255 |
| `role` | 0 Scenery, 1 Player, 2 Wall, 3 Pickup, 4 Goal |

Use `document_seek d frame` outside edits for frames 0–239 at 30 fps. `document_key d id` captures all numeric properties except kind and role. Subsequent edits update or insert the current key. Sampling interpolates across the loop seam, using short angular arcs and separate RGB channels. `document_unkey d id` resamples from remaining keys or leaves the last pose static.

## Camera optics

Use `document_optics_key d frame values` to attach a lens and lighting setup to an existing [camera key](../shot/). The command copies twelve signed 32-bit words and returns one on success. A missing camera key or an invalid row returns zero without changing the document. Pass a row of twelve zeros to remove the setup. Editing the camera pose keeps the setup, and deleting the camera key removes both. Both commands can share one undo step inside `document_begin` and `document_commit`.

| Word | Value | Inclusive range |
| --- | --- | --- |
| 0, 1 | Target X and Z in world units | −4096 to 4096 |
| 2 | Roll in 4096 units per turn | −32768 to 32768 |
| 3 | Focal length in thousandths of a millimeter | 5000 to 300000 |
| 4 | Exposure in thousandths of a stop | −8000 to 8000 |
| 5, 6, 7 | Key light X, Y and Z | −4096 to 4096 |
| 8, 9, 10 | Red, green and blue light intensity, 1000 per unit | 0 to 16000 |
| 11 | Saturation, 1000 for original color | 0 to 3000 |

Two adjacent setups follow the camera curve, including a hold at a hard cut. Target coordinates and roll retain twelve fractional bits through shutter sampling. When one setup is absent, the key at the exposure center selects the setup for the entire exposure.

## Playtest

Create `g = play_create`, then call `play_start g d` and render `g.scene`. The copy starts at the authored frame. A valid level requires one player, a clear spawn and at least one goal. Call `play_step g dx dz` at 60 Hz. Map A/D or left/right to −1/+1 X and S/W or down/up to −1/+1 Z, using zero for released axes. Collect every pickup and touch a goal to set `g.won`. Call `play_reset g` to restart or `play_stop g` to return to the untouched authoring document.

Gameplay uses the XZ plane. The player moves as a disc in one-unit steps. Boxes and planes use yawed square footprints, cylinders use projected capsules, and other shapes use their outer radii. Gameplay bodies use the pose at launch. Scenery tracks keep playing. Treat the playtest scene and its reset buffer as read-only.

## Files

Choose **Globe** in the Meshes shelf for a planet surface. **Sphere** stays a plain sphere at every radius and camera setting. Both use the same radius controls. When Studio opens an older project named `Atlas`, it upgrades the sphere named `Globe` to the explicit globe kind. The next save preserves that choice through renaming, duplication and animation.

`document_save d` returns the byte length to write from `d.data`, or zero on failure. For a **.uestudio** file, check the input fits `d.capacity` before copying into this buffer, then call `document_load d length`. Invalid input leaves the project and history intact. Successful loads reset undo history.

[Version 1](project.ultra) stores little-endian 32-bit words with a UESD header, sorted slot records, bounded names and sparse animation rows. A static object has one row with frame code zero. Animation rows use one-based frame codes. Each document reserves about 13 MiB up front for the maximum project and undo history. No allocation is required during editing or play.

[Version 2](camera.ultra) appends a count and 1–240 sorted [camera keys](../shot/), each eight signed 32-bit words with a zero-based frame. A document without camera keys saves as version 1. Earlier readers require version 1.

Version 3 appends one twelve-word optics row per camera key, in the same order, after the version 2 camera data. The camera count gives the number of rows. `d.optics_count` counts only enabled rows. Removing the last setup restores version 2 on the next save.

The [executable tests](lib.ultra) cover full capacity, rejected files, undo rollover, animation at the loop seam and a complete Circuit playthrough.

## Checking timeline navigation

[Studio's history proof](../../../../../tests/modelcheck/studio_history_spec.ultra) imports [the same controls](controls.ultra) that the editor calls to begin, seek, commit, undo and redo. The editor keeps the mutable fields on each document. Only the proof declares checker registers, so ordinary Studio builds never run this search.

From the repository root, use the verified native CLI under the usual host confinement.

```sh
ultra check --strict-exhaustive --max-states 400000 tests/modelcheck/studio_history_spec.ultra
ultra test pkg/UltraEngine/runtime/editor/document
ultra test pkg/UltraStudio/workflow.ultra --filter studio_pointer_drag_and_retime
```

There are 561 possible cursor and history-length pairs. Each supports 240 frame positions and an open or closed edit. The four properties share a single search of 269,280 states. The checker verifies the cursor bounds, the lock against navigation during an edit, adjacent undo and redo steps, and the effect of a new change on the redo branch. The frame participates in the actual edit and commit guards. Removing the editing guard from `doc_history_target` exposes an illegal undo in the sequence `BEGIN_EDIT → COMMIT → BEGIN_EDIT → UNDO`.

For history navigation the model checks the destination checkpoint. It leaves the contents of the checkpoint and the frame restored from those bytes to native tests. The test `document_navigation_across_every_checkpoint_and_frame` reaches every control tuple through the document API, including cancellation and unchanged commits. The macOS Studio test drives the pointer from frame 30 to 41 and undoes the edit.
