# ULTRA // BELOW

A small, asset-free first-person shooter written in Ultralang. Clear the three
monsters in the maze. The lower-left bar is health; the three lower-right lights
turn green as you clear the map. A green top border means you won; red means you died.

```sh
ultra run examples/doomlike
```

Requires SDL2 at `/opt/homebrew/lib/libSDL2.dylib`, like the Galaga example.
Adjust the library path in `schema.ultra` if SDL2 is installed elsewhere.

| Key | Action |
| --- | --- |
| W / S | Walk forward / backward |
| A / D | Strafe left / right |
| ← / → | Turn |
| 1 / 2 / 3 | Sidearm / scattergun / automatic |

| Space | Fire (hold for the automatic) |
| R | Restart |
| F / F11 | Toggle fullscreen |

| Esc | Quit |

The renderer casts 320 rays through a 16×16 tile map and draws the scene using
SDL textures and rectangles. Walls stop both movement and shots. Monsters are stationary
and damage you at close range. `ultra run` watches the sources for live swaps.

The game opens a 1920×1080 HiDPI-capable window with a 640×360 logical
canvas. Steel textures are generated at startup; no asset downloads are needed.
The sidearm has unlimited ammo; the scattergun costs two rounds and works at
close range. The automatic uses one round per shot. Green tiles on the minimap
mark medkits, which restore up to 40 health. The amber bar tracks shared ammo.

### Weapon art

The three viewmodels use an original 768×432 ARGB sprite atlas (192×144 per
frame), with nearest-neighbor scaling, four poses per weapon, muzzle flashes,
and movement bob. Run from the repository root so the game can find the atlas.
To regenerate it after editing the art source:

```sh
python3 examples/doomlike/assets/draw_weapons.py
```

The atlas is cached by the renderer; restart the game to load changed atlas
pixels. Changes to animation code can still hot-swap.
