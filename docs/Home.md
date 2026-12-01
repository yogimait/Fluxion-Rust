# Fluxion (Rust) — docs

Rust port of the Python `../Fluxion` particle morph, raised to 160×160 and given
a browser UI. Everything the code does is described here.

- [[Architecture]] — module map, data flow, HTTP surface, UI structure.
- [[Algorithm]] — the cost function, the ladder assignment, and the motion
  model with its constants.
- [[Performance]] — measured timings, the solver experiments that shaped the
  design, and where the remaining budget goes.
- [[Decisions]] — why the ladder solve replaced the global assignment, and
  what was borrowed from `obamify`.

## In one paragraph

Each image becomes 25,600 particles (a pixel position plus an RGB colour). A
one-to-one assignment maps every source particle to a target slot, minimising a
weighted sum of squared distance and squared colour difference. The still image
is that permutation rendered to a grid. The animation advects particles from
their source positions to their assigned slots under attraction, swirl, local
repulsion and a smoothed velocity field.

## Quick facts

| | |
| --- | --- |
| Grid | 160 × 160 (25,600 particles) |
| Language | Rust 2021, `image`, `perfect-matching`, `rayon`, `tiny_http` |
| Assignment | ladder descent + swap polish, ~85 ms |
| Animation | 60 frames × 4 sub-steps, ~535 ms |
| Total | ~1.0 s per morph |
| Original Python | ~96 s at 98 × 98 (9,604 particles) |

## Run

```bash
cargo run --release            # UI on http://127.0.0.1:8080
cargo run --release -- --source a.jpg --target b.jpg --out outputs
cargo test --release
```

Related: [[Working-Style]]
