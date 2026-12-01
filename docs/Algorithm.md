# Algorithm

Two independent problems: **which particle goes where** (assignment) and **how
it travels** (motion). They share only the particle array.

## Particles

An image at `SIZE = 160` becomes 25,600 particles, row-major:

| Field | Range | Meaning |
| --- | --- | --- |
| `position[0]` | 0..99 | y in pixels |
| `position[1]` | 0..99 | x in pixels |
| `colors[0..3]` | 0..1 | linear RGB |

Positions are pixel coordinates, not normalised. The Python original normalised
them and multiplied back in `main.py`; the result is identical.

## Cost

For source particle `i` and target particle `j`:

```
spatial(i, j) = (y_i - y_j)² + (x_i - x_j)²
colour(i, j)  = (r_i - r_j)² + (g_i - g_j)² + (b_i - b_j)²

cost(i, j) = spatial(i, j) / P90(spatial) × proximity
           + colour(i, j) / P90(colour)
```

Each term is divided by its own 90th percentile so neither dominates: without
that, squared pixel distance (up to ~20,000) would drown squared colour
difference (up to 3).

`P90` is estimated from 2²⁰ uniform random index pairs rather than sorting all
10⁸ entries. A 1M sample puts the estimate within a fraction of a percent and
costs a few milliseconds.

`proximity` is the user-facing weight from the UI: above 1 the spatial term wins
and the morph stays close to the source layout; below 1 colour wins and the
picture rearranges harder.

## Ladder assignment

A single global 25,600 × 25,600 assignment is correct but unusable on real
photos (see [[Performance]]). The grid is therefore solved down a ladder of
square sizes.

1. **Top level.** Blocks of `top` pixels are assigned exactly. `top` is the
   largest power of two that divides `SIZE` and leaves at least 20 blocks per
   side — at 160 that is 4, giving 40 × 40 = 1,600 blocks. The block side is a
   mean colour, and its centre gives the position term.
2. **Descent.** For every matched pair of squares, split both into four
   quadrants, build the 4 × 4 cost of matching those quadrants, solve it
   exactly, then recurse into each matched quadrant pair.
3. **Leaf.** A square of side 1 writes the final pixel mapping.

```mermaid
flowchart TD
    A[SIZE x SIZE] --> B[blocks of top px: exact assignment]
    B --> C[split each matched square into 4 quadrants]
    C --> D[exact 4x4 assignment of quadrants]
    D --> E{side == 1?}
    E -->|no| C
    E -->|yes| F[pixel mapping]
```

Every step is exact for its own sub-problem and composing bijections gives a
bijection. Mean colours come from a summed-area table, so a quadrant descriptor
is O(1). The largest matrix ever built is `(SIZE/top)²` — 1,600 × 1,600 at
160 × 160, about 10 MB.

Why a ladder rather than one flat block solve: a flat solve with 5-pixel blocks
leaves visible 5-cell patches in the mosaic, because a whole block of source
pixels can only land in one block of target slots. Measured with 2-pixel blocks
the image is dramatically smoother, but that exact assignment takes 76 s. The
ladder reaches pixel granularity through small exact solves instead.

### Swap polish

The quadrant choices are greedy at each level, so a final pass trades slots
between particles within 3 cells of each other, accepting a swap only when it
lowers the total cost. Eight sweeps or until no swap is found.

The sign convention matters: `gain = current_i + current_other - after_i -
after_other`. An earlier version had the sign inverted, which *maximised* cost;
it produced exactly the grainy, patchy result it was meant to remove.

## Render

`render::draw` turns particle positions into pixels. Two modes:

### Smooth (default) — bilinear splat

Each particle contributes to its four nearest cells with bilinear weights, and
each cell is divided by its total weight. A particle sitting on a cell centre
lands entirely in that cell, so a still frame of integral positions is
reproduced exactly; sub-cell offsets bleed a fraction into neighbours, which is
what removes the hard pixel edges. Cost is O(n) per frame with no collision
handling at all.

### Crisp — hard permutation

One cell per particle. Because a bijection is not guaranteed after rounding, it
runs in two passes:

1. **Claim.** Every particle computes its rounded cell. If the cell is still
   free it writes its colour there; otherwise it joins a spilled queue.
2. **Place.** The free cells are indexed by a uniform bucket grid (4 px per
   bucket). Each spilled particle takes the nearest free cell and removes it from
   its bucket.

The nearest query walks only the *perimeter* of each bucket ring, so a long
search costs `O(r²)` rather than the `O(r³)` of rescanning each square in full.
That single detail was worth 1.0 s of a 1.8 s motion stage at 160 × 160: the
first version expanded a square per particle, and mid-animation spill rates reach
~40%, so thousands of particles were scanning large areas every frame.

One extra ring is examined after the first hit, because a diagonal bucket can
hold a closer cell than the one already found.

Because particle count equals slot count, the grid fills exactly; a test asserts
no cell is left unwritten even when every particle starts in one corner.

## Motion

The animation is an Euler integration of a velocity field built fresh each
sub-step. Constants live in `config.rs`.

Per sub-step, each particle first derives its own progress `s` from the global `t`
and a fixed per-particle delay; `s = 0` until the delay elapses and `s = 1` at the
end, so every particle still lands together:

```
s = clamp((t - 0.2 × phase_i) / (1 - 0.2 × phase_i), 0, 1)
```

| Force | Formula | Purpose |
| --- | --- | --- |
| Attraction | `d × 0.3 × (1 + 1.5 s³)` | pull toward the assigned slot, tightening late |
| Swirl | `unit(⊥(p − centre)) × swirl × sin(πs) × (1−s) × m(p)` | tangential rotation; `m(p) = 0.7 + 0.3 sin(x·k) cos(y·k)` makes neighbouring regions rotate differently |
| Curl noise | `curl(noise(p, t)) × 0.9 × sin(πs) × (1−s)` | divergence-free eddies: neighbouring particles take different paths instead of sliding as one sheet |
| Repulsion | `Σ unit(p − q) × 0.5` over neighbours within 2 px, times `(1−s)` | stop particles stacking |
| Cohesion | `v = 0.7 × mean(neighbourhood) + 0.3 × v` | coherent flow without turning every neighbourhood into a rigid block |
| Grid smoothing | scatter to a `SIZE × SIZE` grid, divide by count, Gaussian σ = 0.5, sample back | lets distant particles move together |
| Damping | `× 0.85 × 3.0` | tune the effective step |
| Momentum | `v = 0.4 v_prev + 0.6 v` | remove frame-to-frame jitter |

The eddy field is computed once per frame on a 14 × 14 grid and sampled
bilinearly, so the cost is a hash per grid cell, not per particle.

Then:

```
p += dt × v
p = clamp(p, 0, SIZE-1)
p = (1 - blend) × p + blend × target      blend = t³ × 0.2
```

with `dt = 1 / (frames × substeps)` and `substeps = 4`.

The last line is what guarantees arrival. The velocity field alone only
approaches the target asymptotically; the blended pull snaps the final frames
into place.

### Neighbour lookup

A Poisson/KD-tree query is unnecessary here. Positions are confined to
`[0, SIZE-1]²` and the query radius is 2 px, so a uniform bucket grid with cell
size equal to the radius works: the 3 × 3 surrounding cells are a **superset** of
every point within the radius, and the caller filters by exact distance. Building
it is a counting sort over 25,600 particles and 6,561 cells.

### Constants

| Name | Value | Note |
| --- | --- | --- |
| `SIZE` | 160 | grid side |
| `TOP` | derived | top block side; 4 at `SIZE = 160`, leaving 40 × 40 blocks |
| `SUBSTEPS` | 4 | advection steps per frame |
| `ATTRACTION` | 0.3 | fraction of remaining distance per unit step |
| `LATE_BOOST` | 1.5 | cubic accent near the end |
| `SWIRL_STRENGTH` | 0.045 | default swirl, UI range 0–0.12 |
| `STAGGER` | 0.2 | fraction of the run a particle may start late |
| `CURL_STRENGTH` | 0.9 | peak eddy strength |
| `CURL_CELLS` | 14 | flow-field resolution per side |
| `COHESION` | 0.7 | share of neighbourhood average kept in the velocity |
| `REPULSION_RADIUS` | 2.0 px | also the bucket cell size |
| `REPULSION_STRENGTH` | 0.5 | per neighbour, summed |
| `GRID_SIGMA` | 0.5 | Gaussian on the velocity grid |
| `DAMPING` | 0.85 | |
| `VELOCITY_BOOST` | 3.0 | with damping, effective step ≈ 2.55× |
| `BLEND_STRENGTH` | 0.2 | cubic direct pull |
| `FPS` | 10 | GIF delay 100 ms |

## Deviations from the Python original

Kept intentionally, each for a stated reason:

| Change | Why |
| --- | --- |
| Ladder assignment, not one global solve | 156 s at n=10,000 and 76 s with flat 2-pixel blocks → ~85 ms at n=25,600 |
| Ladder descent | reaches pixel granularity with small exact solves instead of one big one |
| Bilinear splat by default | removes hard cell edges; a still frame of integral positions is reproduced exactly |
| Swap polish | recovers the quality the quadrant choices leave on the table |
| Two-pass bucket placement, not per-particle square search | 1.0 s → 0.2 s of the motion stage; same nearest-free result |
| Bucket grid for neighbours, not `cKDTree` | exact at this radius, no dependency, cache-friendly |
| Coincident neighbours skipped (`d² < 1e-12`) | Python divides by `d + 1e-6` and can produce enormous forces |
| Scatter order is index order | Python sorted all-equal priorities, an unspecified order; index order is deterministic |
| Centre crop default (`Fit::Crop`) | stretching a portrait into a square visibly distorts faces |
| Velocity passes parallel with `rayon` | 1.14 s → 0.32 s, same result |

## Verification

`cargo test --release` — 14 tests:

- assignment: identity for identical images, mapping is a permutation, ladder
  cost within 1.5× of the global optimum on smooth photo-like colours.
- render: a permutation round-trips colours exactly; collisions take a
  neighbouring cell; the bucket index matches brute force; every cell is filled
  even with heavy collisions.
- motion: neighbour query covers everything inside the radius; Gaussian blur
  preserves a constant field; a 40-frame run ends much closer to the target than
  it starts.
- io: decode is row-major and normalised; PNG round-trip; sprite sheet slices
  back into frames.
- samples: all nine embedded images decode at grid size.

Related: [[Architecture]], [[Performance]], [[Decisions]]
