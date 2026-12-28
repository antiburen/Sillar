# sillar-compose

Recording of a page's display list (with the marks that give the damaged area) and composition of its
frames, so that the document can be scrolled without the page. Split out of `sillar-engine`
(`compose.rs` and `display.rs`); the engine re-exports it as `sillar_engine::compose`.

## Allowed dependencies
`sillar-corners`, `sillar-css` (only `PageBox`), `sillar-gfx`, `sillar-layout`, `sillar-text`. No DOM, style computation or scripts.

## Public interface
`Composer`, `Frame`, `ScrollOrder`, `PlacedFrame`, `VideoLayer`, `GlPlace` (used by the host of a page),
`display` (the `Recorder` the engine paints with), `paper` (what printing asks for and returns, and the recording of each
sheet) and `MAX_FRAMES` (re-exported by `sillar_engine::limits`). `Corners` and `Shape` are what the `Recorder`
paints and clips with: ellipses go as radii, other `corner-shape` values become paths.

## Security invariants
- At most `MAX_FRAMES` (256) frame slots per document; a list from a hostile page cannot grow them.

## How to test
`cargo test -p sillar-compose`; composition against a full paint in `sillar-engine` (`tests/compose.rs`).

## Key files
`src/compose.rs`, `src/display.rs`, `src/shaped.rs`.
