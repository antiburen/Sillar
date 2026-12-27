# sillar-selectors

Level 4 selectors: structure, parsing, specificity, serialization, keys for the style resolver's
buckets and matching against DOM elements without recursion over the tree. Split out of `sillar-css`
(docs/CRATE-SPLIT.md); embedders keep using the `sillar-css` facade.

## Allowed dependencies
`sillar-css-syntax`, `sillar-dom`.

## Public interface
- `selector` and `matching`, re-exported by `sillar-css` (`Selector`, `SelectorList`,
  `parse_selector_list`, `ElementState`, `MatchContext`, `matches`, `query_selector`...).
- Whatever is marked `#[doc(hidden)]` is internal to sillar-css (buckets, `Names`).

## Security invariants
- Hostile selectors: parts, recursion and matching steps are limited (`sillar_css_syntax::limits`);
  once the budget is exhausted, the selector does not match.

## How to test
`cargo test -p sillar-selectors`. The integration tests are in `sillar-css` (`tests/selectors.rs`,
`tests/invalidation.rs`, `tests/hostile.rs`).

## Key files
`src/selector.rs`, `src/matching.rs`.
