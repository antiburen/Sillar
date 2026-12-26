# rsm-scroll-timeline

Scroll-driven animations (`animation-timeline`): which box each linked animation follows (`scroll()` or a
`scroll-timeline` name looked up in its ancestors) and how far that box has scrolled. It reads styles and
layout and hands `rsm-anim` a progress; `rsm-anim` samples and `rsm-engine` decides when to measure.

## Allowed dependencies
`rsm-anim`, `rsm-css`, `rsm-dom`, `rsm-layout`. No engine, network or IPC.

## Public interface
`update`, `hide_document` (for printing), `Page`.

## Security invariants
- The cost of a measurement grows with the number of linked animations (bounded by `rsm-anim`) times the
  depth of the tree; it never loops until a layout settles.
- With no linked animation it does no work.

## Tests
`cargo test -p rsm-engine --test scroll_timeline`.
