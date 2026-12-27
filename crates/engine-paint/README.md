# rsm-engine-paint

What is painted around the content of a box: shadows, backgrounds, borders and border images,
outlines, masks and `clip-path`. Split out of `rsm-engine` (`paint/boxes.rs`, `border_image.rs`,
`gradient.rs`, `clip.rs`); it does not know the engine's view: it takes the document, its styles and
its layout, and asks the host for images, visited colors and what a `<mask>` needs from the page.

## Allowed dependencies
`rsm-compose`, `rsm-css`, `rsm-dom`, `rsm-gfx`, `rsm-layout`, `rsm-svg`, `rsm-text`. No engine,
scripts, network or IPC.

## Public interface
`Boxes` (the painter: `canvas_background`, `decorate`, `mask`, `clip_path`, `uncover`, `outline`,
`collapsed`), the `Host` trait it asks the page through, `Scene`, `Mosaics`, `within` (hit testing
against `clip-path`) and the small geometry helpers the engine's painter shares.

## Security invariants
- At most 32 layers of background, mask or shadow per box and 4096 copies of one image.
- Coordinates sent to the rasterizer are clamped.
- Visited colors are only what the host says; they are never read back.

## How to test
`cargo test -p rsm-engine-paint`; painting of pages in `rsm-engine`.

## Key files
`src/lib.rs`, `src/boxes.rs`, `src/border_image.rs`, `src/gradient.rs`, `src/clip.rs`.
