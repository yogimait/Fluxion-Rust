# Fluxion (Rust)

Particle image morph: every pixel of the source photo becomes a particle, each
one is assigned a slot in the target photo, and the particles are then advected
into place. The render is a pure permutation — no blending, no neural network —
so the result reads as a mosaic of the source's own colours wearing the target's
shape.

This is a Rust rewrite of the Python project in `../Fluxion`, at 160×160 instead
of 98×98, with a browser UI.

```
python (98x98,   9,604 particles)  ~96 s
rust   (160x160, 25,600 particles) ~1.0 s
```

That is ~90× less wall clock while rendering 2.7× more pixels — about 250× faster
per particle.

## Run it

```bash
cargo run --release
```

Then open <http://127.0.0.1:8080>. The console also prints a `192.168.x.x`
address — open that on your phone (same Wi-Fi) to show someone.

No build step for the frontend: the HTML is embedded in the binary, and the
sample photos are compiled in, so the `.exe` is self-contained.

## The UI

Pick a **source** and a **target** from the samples, upload your own with the **+**
tile, or drag image files onto the source or target column. Press **Morph**.

Each side keeps up to **six** of your own images alongside the samples. An upload
is downscaled to a 1024 px edge and re-encoded as JPEG, then stored in
`localStorage`, so your set survives a reload. The **×** removes one; if it was
the selected image, the slot falls back to a sample.

| Control | What it does |
| --- | --- |
| **frames** | Animation length, 20–120 frames at 10 fps. |
| **swirl** | Tangential rotation around the centre plus a curl-noise eddy field. Higher = more turbulent motion. |
| **proximity** | Weight of position against colour. Higher = subtler, closer to the original layout. Lower = colour wins and the picture scrambles harder. |
| **repulsion** | Short-range push so particles do not stack. |
| **flow field** | Gaussian-smoothed velocity grid; makes distant particles drift together. |
| **crop** | Centre-crop to a square (proportions kept). Off = squash the whole image (distorts faces). |

Playback: play/pause, scrub, and **⇄** to run the animation backwards. Space
toggles play. PNG and GIF downloads appear after a morph.

## CLI

```bash
fluxion --source a.jpg --target b.jpg --out outputs
```

Flags: `--frames`, `--swirl`, `--proximity`, `--no-repulsion`, `--no-grid`,
`--stretch`, `--port`, `--help`.

## How it works

1. **Decode** both images to 160×160 RGB, one particle per pixel (`[y, x]`
   position, `[r, g, b]` colour).
2. **Assign** source particles to target slots one-to-one, minimising
   `spatial × proximity + colour`. Solved down a ladder of square sizes: blocks
   are assigned first, then each matched square is split into quadrants and the
   quadrants are assigned, down to single pixels. A final local-swap pass polishes
   the result.
3. **Render** the assignment by writing each colour into its rounded slot;
   colliding particles take the nearest free cell, found through a bucket index.
4. **Animate** by advecting particles: attraction to the assigned slot, curl-noise eddies, a swirl
   around the centre, local repulsion, and a smoothed velocity field, with a
   cubic pull toward the target that guarantees convergence.

Details in [`docs/Algorithm.md`](docs/Algorithm.md) and
[`docs/Architecture.md`](docs/Architecture.md).

## Why not one global assignment?

The obvious approach — one exact 25,600 × 25,600 assignment — is a dead end on
real photographs. The cost surface is full of near-ties (lots of pixels share a
colour), so Jonker-Volgenant's augmenting paths explode.

Measured on the same image pair:

| Approach | Time |
| --- | --- |
| `perfect-matching` `sapjv`, full matrix at 10,000 | 156 s |
| `perfect-matching` `csa`, full matrix at 10,000 | > 15 min, killed |
| scipy `linear_sum_assignment`, 98×98 | 10.5 s |
| **ladder assignment, 25,600** | **~85 ms** |

A full matrix at this size would also need 2.6 GB as `f32`. The ladder solve
never allocates more than a 1024 × 1024 matrix, and on photo-like costs stays
within 1.5× of the globally optimal total cost (see `assign::tests`).

## Numbers

Machine: Windows, release build, `lto = "thin"`, `codegen-units = 1`, bundled
samples.

| Stage | 160×160 |
| --- | --- |
| assignment + still render | ~85 ms |
| 60 frames × 4 sub-steps | ~750 ms |
| PNG + sprite sheet + GIF | ~225 ms |
| **total** | **~1.0 s** |

Absolute numbers drift by ±40% with machine load; run with `FLUXION_TIMING=1` to
see the motion/scatter split for a run.

## Layout

```
src/config.rs     grid size, motion constants, Options
src/image_io.rs   decode/crop, PNG + GIF + sprite-sheet encode
src/assign.rs     ladder one-to-one assignment + swap polish
src/render.rs     particles -> pixels, two-pass collision placement
src/motion.rs     velocity field, bucket grid, advection, frame loop
src/pipeline.rs   decode -> assign -> render -> animate
src/web.rs        tiny_http routes, base64 JSON transport
src/samples.rs    sample images embedded with include_bytes!
src/main.rs       CLI + server entry point
assets/index.html the whole frontend, embedded
```

## Limits

- The grid is `SIZE` in `config.rs`. Changing it is safe: the ladder adapts,
  and the UI reads the size from the server at load. Cost grows faster than
  linearly, though — 160×160 is ~2.7× the pixels of 100×100 and ~1.6× the time.
- The GIF download is 256 colours (GIF's limit). The on-screen animation uses a
  PNG sprite sheet, so it keeps full 24-bit colour — the GIF is only for
  sharing.
- The server is a single-threaded request loop. One morph at a time; that is
  deliberate for a local demo tool.
