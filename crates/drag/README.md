# sillar-drag

HTML drag and drop without an engine or processes: what can be dragged, the drag processing model of a document,
the effects, the scrolling near an edge and the session that the browser keeps while the button is down.

## Allowed dependencies
`sillar-dom` (`pruebas/capas.txt`). Used by the engine (the document side) and by the broker (the session).

## Public interface
- `Offer`: what a drag carries (types and strings), what it allows and whether it can be moved.
- `effect`: the `dropEffect` a document starts with and the one that counts.
- `target::Target`: which element gets `dragenter`, `dragover`, `dragleave` and `drop`, over a `Tree` that fires them.
- `source::find`: what a press would drag.
- `page`: what a page keeps while it drags, the data a drag starts with and where moved text goes.
- `session::Session`: steps between the document that started the drag and the one under the pointer.
- `Provider`: who carries a drag for the system. Without one there is no drag at all; `Fake` (feature
  `pruebas`) is for tests.

## Security invariants
- One step in flight at a time; a document that does not answer in a second does not accept, and releasing over it
  cancels. Escape ends the drag at once, waiting for nobody.
- A document only gets the data with the drop; until then, the types.
- An effect outside what the source allows counts as none, whoever says it.
- What a drag carries is bounded and lives only as long as the drag.
