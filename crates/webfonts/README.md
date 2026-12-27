# sillar-webfonts

The web fonts of a document (`@font-face` and `FontFace`): which faces the text needs, their download, the
`font-display` deadlines and the font database of the page with the ones that have arrived. Opening a downloaded
file runs on the threads of `sillar-pool`. Split out of `sillar-engine` (docs/CRATE-SPLIT.md), which asks the embedder
for the bytes.

## Allowed dependencies
`sillar-css`, `sillar-dom`, `sillar-text`, `sillar-layout` (how a font is asked for), `sillar-webapi-host` (the `FontFace` entry), `sillar-pool`.

## Public interface
`limits`. The rest is internal to the engine.

## Security invariants
- Downloaded fonts are hostile input: they are bounded per file and per page (`limits`), and a file that does not
  parse is just a face that failed.

## How to test
Through the engine: `cargo test -p sillar-engine`.

## Key files
`src/lib.rs`.
