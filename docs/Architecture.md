# Architecture

One binary, two entry points: a CLI and a local HTTP server that serves an
embedded single-page UI. All image work happens in Rust; the browser only picks
images, sends a JSON request and plays back the returned sprite sheet.

The grid size is a compile-time constant (`config::SIZE`), but nothing in the
frontend hardcodes it: `/api/samples` returns `size`, and the page sizes its
canvas, chips and sprite-sheet slicing from that.

## Data flow

```mermaid
flowchart TD
    A[source image bytes] --> C[decode + crop to SIZE x SIZE]
    B[target image bytes] --> C
    C --> D[Particles: positions + colours]
    D --> E[assign: ladder of squares, down to single pixels]
    E --> F[mapping: source index -> target index]
    F --> G[render still: collision-free permutation]
    F --> H[animate: advect particles]
    H --> I[60 frames of SIZE x SIZE RGB]
    G --> J[PNG]
    I --> K[sprite sheet PNG]
    I --> L[GIF]
    J --> M[JSON: base64 data URLs + timings]
    K --> M
    L --> M
```

## Modules

| File | Responsibility |
| --- | --- |
| `src/config.rs` | `SIZE`, motion constants, `Options` (frames, swirl, proximity, toggles, fit, render mode) with clamping. |
| `src/image_io.rs` | Decode JPEG/PNG, crop or stretch to a square, resize with Catmull-Rom, split into particles. Encode PNG, a horizontal sprite sheet, and an animated GIF. |
| `src/assign.rs` | Cost function, ladder assignment, swap polish, quality test. |
| `src/render.rs` | Draw particles to pixels: bilinear splat (default) or hard permutation with bucket-indexed collision placement. |
| `src/motion.rs` | Bucket grid for neighbour queries, velocity field, separable Gaussian blur, Euler advection, the frame loop. |
| `src/pipeline.rs` | `decode -> assign -> render -> animate`, returning raw frames plus timings. |
| `src/web.rs` | `tiny_http` routing, base64 transport, request validation, logging. |
| `src/samples.rs` | Nine sample photos embedded with `include_bytes!`. |
| `src/main.rs` | Argument parsing, CLI mode, server mode, LAN address discovery. |
| `assets/index.html` | The entire frontend: markup, CSS, canvas player. Embedded via `include_str!`. |

## HTTP surface

```mermaid
sequenceDiagram
    participant B as Browser
    participant S as fluxion server
    B->>S: GET /
    S-->>B: index.html
    B->>S: GET /api/samples
    S-->>B: {status, statusCode, data:{size, frames, source[], target[]}}
    B->>S: GET /api/samples/source/batman.jpg
    S-->>B: image bytes
    B->>S: POST /api/morph {source, target, frames, swirl, proximity, fit}
    S->>S: decode -> assign -> animate -> encode
    S-->>B: {status, statusCode, data:{static_png, sheet_png, gif, timings}}
```

Every JSON body is produced by `api::ok` / `api::fail` in `src/api.rs`, so the
shape cannot drift:

```json
{ "status": true,  "statusCode": 200, "data": { } }

{ "status": false, "statusCode": 404,
  "message": "no sample source/nope.jpg",
  "error": { "code": "UNKNOWN_SAMPLE", "details": { "kind": "source", "name": "nope.jpg" } } }
```

`statusCode` in the body always equals the HTTP status. `error.details` is
omitted when there is nothing to add. Registered codes live in `api::codes`:
`BAD_REQUEST_BODY`, `PAYLOAD_TOO_LARGE`, `INVALID_REFERENCE`, `UNKNOWN_SAMPLE`,
`PIPELINE_FAILED`, `ENCODE_FAILED`, `NOT_FOUND`. The client reads only `status`,
`message` and `data`.

Image bytes (`GET /api/samples/<kind>/<name>`) and the HTML page are not JSON and
are not wrapped.

`source` and `target` accept three forms:

- `sample:<kind>/<name>` — resolved against the embedded table, so picking a
  built-in image never uploads bytes.
- `data:image/...;base64,...` — an uploaded file.
- raw base64 — accepted for CLI-style callers.

Body size is capped at 40 MB. The server is a blocking loop; a morph occupies it
for about a second.

## Frontend

No framework, no build step. `assets/index.html` holds everything:

- A `<canvas>` sized from `/api/samples`, scaled up with
  `image-rendering: pixelated`, so the mosaic stays crisp at any size.
- The animation arrives as **one wide PNG** (frames side by side). The player
  slices frame `i` with `drawImage(img, i*size, 0, size, size, ...)`. This keeps
  full 24-bit colour, unlike the GIF.
- The GIF is generated only for the download button.
- Playback is a `requestAnimationFrame` loop with a 10 fps accumulator, a scrub
  slider, and a direction toggle.
- Selection state is kept in a small `state` object; each thumbnail stores a
  reference string (`sample:...` or a data URL) in a `Map` keyed by element id,
  so the raw base64 of an upload never lives in the DOM.
- Files can be dragged onto either picker column. Each column tracks
  `dragenter`/`dragleave` depth so the highlight does not flicker over child
  elements, and a window-level drop handler stops the browser navigating away
  from the page when a file lands outside a drop zone.
- Uploads and the current selection are stored in `localStorage` under
  `fluxion.picks` (schema `version: 2`: per side, an `uploads` array plus the
  selected reference). Raw camera files exceed the ~5 MB quota as data URLs, so
  an upload is drawn to a canvas at a 1024 px long edge, re-encoded as JPEG q0.85
  (white backdrop, since JPEG has no alpha) and only then stored — typically
  100–250 KB. Caps: 6 per side, 700 KB per image, 1.6 MB per side; the oldest is
  evicted first. Writes are wrapped in `try/catch`: private mode or a full quota
  degrades to session-only and shows one status warning.
- The server accepts JPEG, PNG, GIF and WebP bodies. The browser re-encodes every
  upload to JPEG, so WebP support only matters for direct API callers.
- An uploaded thumbnail is a `div` containing a select button and a remove
  button, because a `<button>` may not nest another button.

## Concurrency

| Stage | Parallel? |
| --- | --- |
| decode / resize | no, once per image |
| cost matrix fill | yes, `rayon` over rows |
| assignment | no, solver is sequential |
| velocity field | yes, `rayon` over particles (two passes) |
| render scatter | no, collision order is meaningful |
| encode | no |

The two `rayon` passes are what make the motion stage cheap: each particle's
force only depends on its neighbours and its own target, so the work splits
cleanly.

## Failure modes

- Unreadable image bytes → HTTP 422 with the decode error.
- More than 40 MB body → 400.
- Unknown sample → 404.
- If the solver ever returns fewer pairs than particles, the pipeline errors
  instead of rendering a half-empty image.

Related: [[Algorithm]], [[Performance]], [[Decisions]]
