# sillar-engine

Page engine: progressive loading, style, layout, painting, images, web fonts, basic SVG,
interaction, forms, CSS animations, media and scripts. It knows nothing about processes, IPC or the network.

## Allowed dependencies
The renderer crates: `sillar-url`, `sillar-dom`, `sillar-html`, `sillar-css`, `sillar-image`, `sillar-text`,
`sillar-gfx`, `sillar-layout`, `sillar-js`, `sillar-webapi`, `sillar-media`, `sillar-svg`, `sillar-pictures` (the page's images), `sillar-strings` (visible text of the controls). Never
`sillar-sys`, `sillar-net` or the protocol.

## Public interface
`Page` (document bytes, input, `Commit` with the display list of what is visible), `host::Host` (what
it asks the host for: resources, clock, dialogs), `compose`, `autofill`, `limits`, `MediaUpdate`.

## Security invariants
- Everything a page loads is hostile: memory budgets for images, fonts and SVG
  (`src/limits.rs`); resources only arrive through the `Host`.
- Damaged regions are computed so as not to repaint or leak content from another page.

## How to test
`cargo test -p sillar-engine` (end-to-end tests with a fake `Host` in `tests/common`).
WPT through the engine (folders with minimums in `pruebas/minimos.txt`): `cargo x suites --solo wpt-engine`; by hand,
`SILLAR_WPT_DIR`, `SILLAR_WPT_DIRS` (comma-separated folders), `SILLAR_WPT_HILOS` and `SILLAR_WPT_VERBOSE` with `--test wpt`.
Only subtests from files that finish count toward the minimums: one that hangs is given up as lost after
300 turns and 10 real seconds without new subtests, and whatever it manages to add before that depends on the machine. The
WPT server (files, `.headers`, `.sub.`, rewritten `.py` handlers, WebSocket) lives in `tests/wptserve`, with no network.
Smoke: `--test lifecycle` and `--test scripts`.

## Key files
`src/page.rs`, `src/view.rs`, `src/paint/`, `src/script.rs`, `src/scripted.rs`, `src/input.rs`,
`src/forms.rs`, `src/pictures.rs`, `src/fonts.rs`, `src/svg.rs` (what `sillar-svg` takes from the page), `src/media.rs` (what `sillar-engine-media` needs from the page),
`Host` and its types are in `sillar-engine-host`.
