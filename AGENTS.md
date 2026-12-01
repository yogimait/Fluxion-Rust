# Project rules — Fluxion (Rust)

Rust port of `../Fluxion` (Python). 160×160 particle morph with a local web UI.
Read `docs/Home.md` first; it links the architecture, algorithm, performance and
decision notes.

## Commands

```bash
cargo build --release          # must stay warning-free
cargo test --release           # 14 tests, all must pass
cargo run --release            # UI on http://127.0.0.1:8080
cargo run --release -- --source a.jpg --target b.jpg --out outputs
FLUXION_TIMING=1 cargo run --release -- --source a.jpg --target b.jpg   # stage split
```

There is no linter config; `cargo build` warnings are treated as failures.

## Conventions

- Tabs for indentation in `.rs`, matching the surrounding code.- Comments explain *why*, never *what*. Measure before claiming a speedup, and
  put the number in the comment or in `docs/Performance.md`.
- Every non-trivial branch or algorithm leaves one assert-based test in the same
  module (`#[cfg(test)] mod tests`), no test framework.
- `Options` is the only runtime configuration surface. Add a field, clamp it in
  `Options::sanitized`, thread it through `web.rs` and the CLI, and document it in
  `README.md`. Do not add a global or a second options struct.
- Every JSON response goes through `api::ok` / `api::fail` in `src/api.rs`; never
  build an envelope inline. New error codes are added to `api::codes`, never
  written as a string literal at a call site. `statusCode` in the body must equal
  the HTTP status. Clients read only `status`, `message`, `data`.
- `assign.rs` solves down a ladder of square sizes; each level's side must divide
  `SIZE` and the top level must stay small (tens of blocks per side, not hundreds).
  The swap polish must only accept swaps that lower cost — there is a test for it.
- Do not reintroduce a full `N×N` cost matrix, and do not resolve collisions with
  a per-particle square search. Both are measured dead ends; see
  `docs/Performance.md`.

## Layout

| Path | Contents |
| --- | --- |
| `src/config.rs` | constants and `Options` |
| `src/image_io.rs` | decode/crop, PNG/GIF/sheet encoding |
| `src/assign.rs` | ladder assignment, swap polish, quality test |
| `src/render.rs` | particle → pixel scatter with nearest-free collision |
| `src/motion.rs` | velocity field, bucket grid, frame loop |
| `src/pipeline.rs` | stage composition |
| `src/web.rs` | HTTP routes and request validation |
| `src/samples.rs` | embedded sample images |
| `assets/index.html` | the whole frontend, embedded with `include_str!` |
| `docs/` | Obsidian vault, cross-linked |

## Frontend

The UI is one file with inline CSS and JS. Constraints:

- No external fonts, CDN links or network calls — it must work offline on a LAN.
  Font stack is system + monospace only.
- The canvas is sized from `/api/samples` at load and displayed with
  `image-rendering: pixelated`. Never hardcode the grid size in the page.
- Animation colour fidelity comes from the PNG sprite sheet, not the GIF.
- Before calling UI work done, run the Impeccable detector against
  `assets/index.html`. It must report zero findings:

  ```powershell
  & "$env:USERPROFILE\.config\opencode\skills\impeccable\scripts\bin\windows-x64\impeccable.exe" detect assets/index.html --no-config --json
  ```

  Text below 11px and contrast under 4.5:1 are hard failures, not warnings.

## Gotchas

- `include_str!` / `include_bytes!` mean any asset change requires a rebuild.
- The GIF quantiser speed is deliberate (10). Speed 1 cost 414 ms for no visible
  gain at this scale.
- `render::scatter` order is meaningful; do not parallelise it.
- `cargo test` does not refresh `target/release/fluxion.exe`. Run
  `cargo build --release` before timing anything, or you will measure a stale
  binary (this happened).
- Uploads are downscaled to 1024 px before `localStorage`: caps are 6 per side,
  700 KB per image, 1.6 MB per side, oldest evicted first. Do not store raw data
  URLs; the quota is ~5 MB and one phone photo can exceed it.
- `.thumb` is a `<button>` for samples but a `<div>` for uploads (it hosts its own
  remove button). Keep `data-id` on whichever element is the grid child.
- `web.rs` caps bodies at 40 MB; raising it needs a matching limit check on the
  client.

## Documentation duty

Any change to the cost function, the motion model, timings or the HTTP payload
must update `docs/Algorithm.md` or `docs/Performance.md` in the same task.
