# sillar-a11y

The accessibility model shared by the renderer (which sends the tree of each document), the browser (which checks it,
keeps a copy and answers screen readers from it) and the operating system layer (`sillar-sys-a11y` on Windows).
The browser tells its own interface with it (`sillar-chrome-a11y`); the pages' trees are not wired yet.

## Allowed dependencies
None. Tests and the measuring example use `sillar-text` (UAX 29 boundaries) and `sillar-sys` (process memory).

## Public interface
- Nodes: `NodeData`, `Role`, `States`, `Content`, `Prop`, `NodeId`.
- Changes and wire format: `Change`, `encode`, `decode` (the protocol only carries the bytes).
- Trees: `DocTree` (one document, `receive` / `apply`), `TabTree` (documents stitched by their frames, focus, bounds,
  announcement rate, `hit_test`, `snapshot` for other threads), `FlatText` (text by paragraph, line, word and character), `dump` for tests.
- `Platform`: what each operating system implements. `invoked` is told by whoever carries out a `Press`, outside the
  action sink. `heard` says whether anybody asked since the last call and `sleep` drops the copies until the next
  query (both optional).

## Security invariants
- Everything a renderer sends is hostile. No recursion, no allocation from a declared count without its bytes, limits
  in `src/limits.rs`.
- One parent per node, no cycles, no orphans; applying costs what is received plus what is removed (which was paid
  when received). A node that changes parent comes whole.
- On any error the document's tree is emptied. `Error::is_hostile` says whether the renderer must be killed.
- A message only touches the document the caller addresses it to; frames are stitched by the caller.
- A secret field has no place for its value (`Content::Secret` holds a length).
- The tree holds page contents: never write it to logs or disk; `dump` is for tests.

## How to test
`cargo test -p sillar-a11y`. Measurements: `cargo run --release -p sillar-a11y --example medir`.

## Key files
`src/doc.rs` (validation and applying), `src/wire.rs` (format), `src/node.rs` (model), `src/tab.rs`, `src/flat.rs`.
