# sillar-pdf

PDF interpreter (ISO 32000-1/2) for the document viewer: lexer and, by phases, objects, xref, filters,
standard encryption, painting and text. Plan and status: `docs/estado/pdf.md`.

## Allowed dependencies
`sillar-codec` and `sillar-sys` (only CNG for encryption); from F2 on, `sillar-image`, `sillar-text` and `sillar-gfx`. Never the
network, the DOM, JavaScript, the protocol or the broker (`prohibido sillar-pdf` in `pruebas/capas.txt`).

## Public interface
`Document` (`open`, `open_with_password`, `get`, `resolve`, `stream_data`, `pages`), `Page`, `Object`, `Dict`, `Ref`,
`Stream`, `Limits`, `Budget`, `Error`; by module, `lexer`, `parser`, `xref`, `filters` and `crypt`.

## Security invariants
- It runs in a sandboxed renderer, never in the browser.
- No unbounded recursion, no panics and no allocations dictated by the input: everything goes through `Limits`.
- Work and decoded bytes are charged to a `Budget` before doing them; when painting, to the page's budget
  (`Limits::max_page_steps` and `max_page_bytes`), with the estimated cost of rasterizing what was recorded.

## How to test
`cargo test -p sillar-pdf`. One test per limit in `tests/limites.rs` (document) and `tests/limites_pintura.rs`
(painting and the fixes from the third review). Mutation fuzzing with a fixed seed in `tests/hostile.rs`
(`SILLAR_FUZZ_ITERS` raises the iterations). External pdf.js corpus with `SILLAR_PDFJS_DIR` (`pdfjs` suite,
`tests/corpus.rs`). The test PDFs are generated in `tests/common/mod.rs`. Not part of the smoke tests.

## Key files
`src/document.rs`, `src/xref.rs`, `src/parser.rs`, `src/filters.rs`, `src/crypt.rs`, `src/lexer.rs`, `src/limits.rs`,
`tests/common/mod.rs` (PDF writer), `tests/common/enc.rs` (test encryption).
