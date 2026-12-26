# rsm-scroll-timeline

Scroll-driven animations (`animation-timeline`): which box each linked animation follows (`scroll()`, `view()` or a
`scroll-timeline`/`view-timeline` name, global unless `timeline-scope` keeps it in a subtree) and where it is within the
range it takes of that timeline (`animation-range`). It reads styles and layout and hands `rsm-anim` a progress and,
for keyframes placed on named ranges, where those ranges fall; `rsm-anim` samples and `rsm-engine` decides when to
measure.

## Allowed dependencies
`rsm-anim`, `rsm-css`, `rsm-dom`, `rsm-layout`. No engine, network or IPC.

## Public interface
`update`, `hide_document` (for printing), `Page`, `Names` (the index of who declares a name; the caller keeps it).

## Security invariants
- The cost of a measurement grows with the number of linked animations (bounded by `rsm-anim`) times the
  depth of the tree; it never loops until a layout settles.
- Looking names up never walks the tree once per animation: `Names` follows what the style engine
  recalculates and only exists while an animation follows a name.
- With no linked animation it does no work.

## Tests
`cargo test -p rsm-engine --test scroll_timeline`.
