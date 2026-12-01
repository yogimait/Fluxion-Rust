# Performance

All numbers from this machine, `cargo build --release` with `lto = "thin"` and
`codegen-units = 1`, on the bundled samples at 160×160 (25,600 particles).

Absolute timings drift by ±40% with machine load — the machine runs a browser and
other agents during measurement. The relative numbers below were taken
back-to-back under the same conditions, which makes them the reliable part.
`FLUXION_TIMING=1` prints the motion/rendering split for a single run.

## End to end

| Stage | Time | Share |
| --- | --- | --- |
| decode + crop + resize (both images) | ~15 ms | 2% |
| assignment + still render | ~80 ms | 8% |
| 60 frames: 4 sub-steps + splat | ~525 ms | 54% |
| PNG + sprite sheet + GIF | ~220 ms | 23% |
| JSON + base64 assembly | ~125 ms | 13% |
| **total** | **~1.0 s** | |

Versus the Python original at 98×98 (9,604 particles, ~96 s): about **90× less
wall clock while rendering 2.7× more pixels**, so ~250× per particle.

## What each optimisation bought

| Change | Motion stage | Total |
| --- | --- | --- |
| Python (98², 9,604 particles) | ~90 s | ~96 s |
| straight Rust port (98²) | 2.08 s | 2.55 s |
| `nearest_free` square rescan → perimeter test | 1.14 s | 1.48 s |
| neighbour passes on `rayon` | 0.32 s | 0.65 s |
| GIF quantiser speed 1 → 10 | — | encode 414 ms → 91 ms |
| 100² → 160² with two-pass bucket placement | 0.75 s | 1.4 s |
| ladder assignment + bilinear splat | 0.52 s | 1.0 s |

## Rendering: two very different costs

| Mode | 60 frames | Note |
| --- | --- | --- |
| `RenderMode::Smooth` (default) | **22 ms** | bilinear splat, O(n), no collision handling |
| `RenderMode::Crisp` | ~200 ms | nearest-free placement through the bucket index |

The crisp path used to dominate the whole animation: 1.2 s of a 1.8 s motion
stage. Mid-animation spill rates reach ~40% (measured: 136/25,600 on the first
frame, 8,262/25,600 by frame 12, still rising), and the first implementation
expanded a square around each spilled particle, rescanning the whole square at
every radius — `O(r³)`.

Two fixes, in order:

1. Walk only the perimeter of each radius. **No measurable change** — the loop
   still iterated the square interior and filtered it, so the cost stayed put.
2. Two passes with a bucket index over the free cells, walking bucket rings by
   perimeter: **1205 ms → 173 ms**.

## Assignment

The Python original used `scipy.optimize.linear_sum_assignment` on the full
9,604² matrix: 10.5 s and a 738 MB `f64` copy. Reproducing that in Rust looked
easy — `perfect-matching` provides two solvers.

It was not. On the **synthetic** matrix used for the first benchmark (same grid
for source and target, colours differing) both solvers were quick. On a **real
photo pair** they collapse:

| Solver | Synthetic | Real photos |
| --- | --- | --- |
| `sapjv` (Jonker-Volgenant) | 0.32 s | **156 s** |
| `csa` (cost-scaling auction) | 2.49 s | **> 15 min**, killed |
| scipy, same stage at 98×98 | — | 10.5 s |

Real photographs produce a cost surface full of near-ties: many pixels share a
colour, so the reduced-cost landscape is nearly flat and augmenting paths become
very long. Measured scaling on real data is ≈ `n^2.8`:

| n | `sapjv` |
| --- | --- |
| 1,024 (32²) | 0.21 s |
| 1,600 (40²) | 0.69 s |
| 2,500 (50²) | 2.63 s |
| 6,400 (80²) | 76 s |
| 10,000 (100²) | 156 s |

### Things that did not work

- **Random dithering** to break ties (`±0.002`, `±0.01`, `±0.04` added to the
  cost). No effect: 0.21 s → 0.21 s at n = 1,024, 2.63 s → 2.45 s at n = 2,500.
  The ties are structural, not accidental floating-point collisions.
- **`csa` with default epsilon scaling**. Did not finish in 15 minutes.
- **Reducing memory to `f32`.** Halves the allocation but the solver is the wall.
- **One flat block solve.** 5-pixel blocks were fast but left 5-cell patches
  visible in the mosaic; 2-pixel blocks fixed the look but cost 76 s.

### What worked

The ladder. Blocks of 4 px are assigned exactly (40 × 40 = 1,600 blocks), then
each matched square splits into quadrants and those are assigned, down to single
pixels. Largest matrix built: 1,600 × 1,600, about 10 MB, ~80 ms including the
summed-area tables and the swap polish.

Quality: `assign::tests::stays_within_budget_of_the_global_optimum` compares the
ladder cost against an exact global solve at 48×48 with smooth photo-like
colours; it must stay within 1.5×.

### The swap-polish sign bug

The polish pass accepts a swap when it lowers total cost. The delta is

```
gain = cost(i, now) + cost(other, other_now)
     - cost(i, candidate) - cost(other, now)
```

An earlier version had it backwards, so the pass *maximised* cost. The symptom
looked exactly like a rendering problem — grain and patchiness — and two
renderer changes were made chasing it before the sign was checked against the
identity case: for identical images the pass must find nothing to swap, and it
was finding plenty. Keep that invariant as the test.

## Memory

| Approach | Peak |
| --- | --- |
| full assignment at 25,600, `f32` matrix | 2.6 GB |
| full assignment at 25,600, `f64` | 5.2 GB |
| **ladder assignment** | **< 20 MB** |
| frames (60 × 160 × 160 × 3 × 4 bytes) | 18.4 MB |
| sprite sheet + GIF buffers | ~6 MB |

The 400 MB figure at 100×100 is why `IMAGE_HEIGHT = 98` existed in the Python
config: it was the largest grid that fit comfortably. Removing the global matrix
removes that ceiling.

## Where the remaining time goes

The physics is now 54% of the total: 240 sub-steps of neighbour work at 25,600
particles. Already parallel across cores; the next real win would be keeping the
bucket grid across sub-steps instead of rebuilding it 240 times, or moving the
stage to a compute shader.

Encode is 23%, dominated by GIF quantisation over 60 frames. It could leave the
request path entirely — generate the GIF only when the download is clicked — at
the cost of a second endpoint.

## Cross-check

`obamify` (a different Rust morph tool) reaches the same conclusion from the
other direction: it offers an exact solver labelled "extremely slow for high
resolutions" and a randomised local-swap solver as the default. Slow exact
assignment on this cost structure is intrinsic, not a porting defect.

Related: [[Algorithm]], [[Decisions]]
