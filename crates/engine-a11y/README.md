# sillar-engine-a11y

What a screen reader gets from a document: which nodes are in, their role (WAI-ARIA 1.2/1.3, HTML-AAM, SVG-AAM,
DPUB-ARIA) and their name and description (accname). The engine lends it the DOM, styles, boxes and form state; the
result is a list of `sillar-a11y` changes. States, values, table relations and text lines are not computed yet.

## Allowed dependencies
`sillar-a11y`, `sillar-dom`, `sillar-css`, `sillar-layout`, `sillar-editing`.

## Public interface
- `tree(Source)`: the whole document as `Change::Node` values plus the focus.
- `computed(Source, node)`: role, name and description of one element, for the test runner only.
- `node_id`: the id of a DOM node in the tree.

## Security invariants
- Page content is hostile. No recursion; every list has a limit; names share one work budget per query, proportional
  to the document, so names get truncated instead of the cost growing with the square of the page.
- A password (or a field that has been one, or one painted with `-webkit-text-security`) is only ever a
  `Content::Secret` with a length, and contributes nothing to the name of anything else.
- Nothing here is reachable from page scripts; nothing is computed or kept unless someone asks.

## How to test
`cargo test -p sillar-engine --test accessibility`, and web-platform-tests `accname`, `html-aam`, `wai-aria`,
`svg-aam`, `dpub-aam`, `core-aam`.

## Key files
`src/tree.rs` (what is in), `src/role.rs`, `src/name.rs` (accname), `src/place.rs` (hidden, inert, context),
`src/index.rs` (IDREFs, labels, `aria-owns`), `src/table.rs` (header cells).
