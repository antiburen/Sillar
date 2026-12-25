# rsm-engine-highlight

What the ranges registered in `CSS.highlights` paint: for each text node, the backgrounds and the
changes to its letters (colour and decoration) that the `::highlight()` rules of its ancestors give.
It reads styles and layout and changes neither; `rsm-engine` draws what it returns.

## Allowed dependencies
`rsm-css`, `rsm-dom`, `rsm-editing`, `rsm-gfx`, `rsm-layout`, `rsm-webapi-cssom`. No engine, network or IPC.

## Public interface
`gather`, `Backgrounds`, `Inks`, `Ink`, `Line`.

## Security invariants
- Styles are computed for at most 20000 elements in one repaint; a page cannot make it grow beyond that.
- With nothing registered it does no work.

## Tests
`cargo test -p rsm-engine --test highlights`.
