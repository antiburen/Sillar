# sillar-webapi-svg

The SVG DOM for scripts: geometry of graphics elements (`getBBox`, `getCTM`, `getScreenCTM`, path lengths and points),
text measurements (`getNumberOfChars`, `getSubStringLength`, `getExtentOfChar`...) and, in `svgdom.js`, the animated
value types (`SVGAnimatedLength` and company). Geometry and text layout are computed by the embedder, in user units;
this crate only asks for them through `sillar-webapi-host`. Split out of `sillar-webapi-core` (docs/CRATE-SPLIT.md): the core
creates each element's interface and calls here through its hooks (`areas.rs`), and the `sillar-webapi` facade registers
it.

## Allowed dependencies
`sillar-dom`, `sillar-js`, `sillar-webapi-host`, `sillar-webapi-core`.

## Public interface
None for embedders: what is marked `#[doc(hidden)]` is internal to sillar-webapi.

## Security invariants
- Every method checks that `this` is an SVG element of the right kind; anything else is `Illegal invocation`.
- Indexes and lengths from scripts are checked against the element's text or path (`IndexSizeError`).

## How to test it
`cargo test -p sillar-engine --test svg_dom` and the SVG WPT suites.

## Key files
`src/lib.rs` (geometry and text methods, registration), `src/svgdom.js` (animated values).
