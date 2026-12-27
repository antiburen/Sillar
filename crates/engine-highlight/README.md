# sillar-engine-highlight

What the ranges registered in `CSS.highlights` paint: for each text node, the backgrounds and the
changes to its letters (colour and decoration) that the `::highlight()` rules of its ancestors give.
It reads styles and layout and changes neither; `sillar-engine` draws what it returns.

## Allowed dependencies
`sillar-css`, `sillar-dom`, `sillar-editing`, `sillar-gfx`, `sillar-layout`, `sillar-webapi-cssom`. No engine, network or IPC.

## Public interface
`gather`, `Backgrounds`, `Inks`, `Ink`, `Line`.

## Security invariants
- Styles are computed for at most 20000 elements in one repaint; a page cannot make it grow beyond that.
- With nothing registered it does no work.

## Tests
`cargo test -p sillar-engine --test highlights`.
