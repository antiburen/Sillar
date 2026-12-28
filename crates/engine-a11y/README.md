# sillar-engine-a11y

What a screen reader gets from a document: which nodes are in, their role (WAI-ARIA 1.2/1.3, HTML-AAM, SVG-AAM,
DPUB-ARIA), name and description (accname), states, values, sets, table cells and headers, rectangles, text lines and
live-region announcements. The engine lends it the DOM, styles, boxes and form state; the result is a list of
`sillar-a11y` changes. Frames are not stitched here.

## Allowed dependencies
`sillar-a11y`, `sillar-dom`, `sillar-css`, `sillar-layout`, `sillar-editing`.

## Public interface
- `tree(Source)`: the whole document as `Change::Node` values plus scroll offsets and the focus.
- `Memory::update(Source)`: for a listener; only what changed since the previous call, then the announcements. Names
  of unaffected nodes are reused; the rest of the tree is still walked every time.
- `computed(Source, node)`, `computed_at(Source, path)`: role, name and description of one element, for the test runner only.
- `node_id`: the id of a DOM node in the tree.

## Security invariants
- Page content is hostile. No recursion; every list has a limit; names share one work budget per query, proportional
  to the document, so names get truncated instead of the cost growing with the square of the page.
- A password (or a field that has been one, or one painted with `-webkit-text-security`) is only ever a
  `Content::Secret` with a length, and contributes nothing to the name of anything else.
- Nothing here is reachable from page scripts; nothing is computed or kept unless someone asks.
- The names kept by `Memory` must give the same tree as computing it whole: every input a name reads is part of the
  node fingerprint in `src/memory.rs`. Changes to `src/name.rs` or `src/role.rs` have to keep it so.

## How to test
`cargo test -p sillar-engine --test accessibility`, and web-platform-tests `accname`, `html-aam`, `wai-aria`,
`svg-aam`, `dpub-aam`, `core-aam`.

## Key files
`src/tree.rs` (what is in), `src/role.rs`, `src/name.rs` (accname), `src/place.rs` (hidden, inert, context),
`src/index.rs` (IDREFs, labels, `aria-owns`), `src/table.rs` (which `th` is a header), `src/grid.rs` (cells and
their headers), `src/state.rs`, `src/value.rs`, `src/sets.rs`, `src/geom.rs` (rectangles and lines), `src/live.rs`
(announcements), `src/memory.rs` (what is kept between calls).
