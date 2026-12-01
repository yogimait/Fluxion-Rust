# Decisions

Short record of the choices that shaped this port, with the evidence behind each.

## Ladder assignment instead of one global solve

**Context.** The Python original solves one exact 10,000 × 10,000 assignment. In
Rust that measured 156 s and 400 MB (`sapjv`), and the auction solver did not
finish in 15 minutes. scipy does the same stage in 10.5 s at 98×98, which is
still far too slow for a UI with a Morph button.

**Decision.** Solve down a ladder: assign blocks of 4 px exactly (40 × 40 at
160), then split each matched square into quadrants, assign those exactly, and
recurse to single pixels. Finish with a local swap polish.

**Consequences.**
- ~80 ms and under 20 MB instead of minutes and gigabytes.
- Not mathematically global-optimal, but within 1.5× of it on photo-like costs,
  and visually close to a flat 2-pixel block solve that takes 76 s.
- A flat block solve is not enough: 5-pixel blocks leave visible 5-cell patches,
  because a whole source block can only land in one target block. Refining the
  *placement* to pixel granularity is what removes them.

**Rejected alternatives.**
- Lazy cost evaluation (compute on demand, as `obamify` does): saves the matrix
  allocation, not the solver time.
- Randomised local swaps as the *primary* solver (`obamify`'s default): works, but
  the ladder already reaches pixel granularity; swaps are kept as a cheap polish
  on top instead.
- Dithering the cost to break ties: measured, no effect.

## Browser UI served by the binary, not a native GUI

**Decision.** `tiny_http` + one embedded HTML file.

**Why.** The deliverable is "something to show friends". A page opens on a phone
over Wi-Fi with no install; a native window does not. It also kept the Rust side
small — no GUI framework, no event loop, no widget tree.

**Consequence.** Single-threaded request loop; one morph at a time. Acceptable for
a local demo. An async stack would be needed for concurrent users.

## Sprite sheet for playback, GIF only for download

**Decision.** The animation travels as one wide PNG (60 × 100 px), sliced by
`drawImage` in the browser. The GIF is generated in the same request but used only
by the download link.

**Why.** GIF caps at 256 colours; a 25,600-colour permutation loses a lot. The
sprite sheet keeps full 24-bit colour, is one request, and gives a free scrub bar.
GIF stays because it is the shareable artifact.

**Cost.** ~1 MB of base64 per morph and ~90 ms of encoding even if the user never
downloads the GIF.

## `proximity` as the main tuning knob

Borrowed from `obamify` ("proximity importance"). It multiplies the spatial term,
so one slider spans "barely rearranged" to "colour-driven scramble" without
changing the algorithm. Default 1.0 keeps both terms balanced after percentile
normalisation.

## Centre crop by default, stretch as a toggle

`obamify` crops to a square and lets the user adjust the offset. Stretching a
portrait into a square visibly distorts faces, so crop is the default here.
Stretch stays available because it preserves the whole image, which sometimes
makes a better palette.

## Neighbour search: bucket grid, not a KD-tree

The radius is fixed at 2 px and positions are bounded, so a uniform grid with cell
size equal to the radius is exact (3×3 cells is a superset, the caller filters by
distance) and needs no dependency. Building it is a counting sort.

## Velocity averaging rather than full boids

`obamify` integrates acceleration with alignment, cohesion and wall forces. That
is a richer model, but it needs tuning to stay stable. This port keeps a direct
velocity field with a neighbour average plus a cubic direct pull, which converges
without tuning and was verified by a convergence test. Adopting the boids model
remains the obvious next step for a more organic look.

## Collision placement: two passes with a bucket index

Still used, but only by the `Crisp` render mode; the default `Smooth` mode
splats bilinearly and never needs a free cell.

**Context.** Rounding fractional particle positions onto a grid produces
collisions; the count of particles equals the count of cells, so every particle
needs a unique cell. Resolving each collision with an expanding square around the
preferred cell is `O(r³)` per particle, and mid-animation spill rates reach ~40%
with clustering, so radii grow. Measured: 1.2 s of a 1.8 s motion stage at
160×160.

**Decision.** Pass 1 claims preferred cells; pass 2 indexes the free cells in a
4 px bucket grid and each spilled particle takes the nearest, walking bucket rings
by perimeter.

**Consequences.** 1.2 s → 0.17 s for placement, same visual result, and the
nearest-free property is exact rather than "first square that contains a free
cell". A unit test compares the bucket query against brute force.

## Smooth splat by default, hard mosaic behind a flag

**Context.** The result is a permutation of source pixels onto a grid. At
160 × 160 upscaled 3× in the browser, every cell edge is a hard 3-pixel step, and
the user feedback was "blocky big pixels".

**Decision.** Default to bilinear splatting: each particle contributes to four
cells, each cell is normalised by its weight. A still frame of integral positions
is reproduced exactly, so nothing is lost where it matters, while sub-cell
offsets soften every edge. Keep the hard permutation available as `--crisp` /
`"smooth": false`.

**Consequences.** Rendering drops from ~200 ms to ~22 ms for 60 frames, and the
mosaic no longer reads as a pixel grid. The distinctive hard mosaic look is one
flag away.

Related: [[Algorithm]], [[Performance]], [[Architecture]]
