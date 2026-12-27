# sillar-webapi-fullscreen

The Fullscreen API for scripts: `requestFullscreen`, `exitFullscreen`, `fullscreenElement`, their events and the
`webkit` names Chrome keeps. The window belongs to the browser: requests go through the host and the page changes when
its answer arrives. Pointer Lock (`requestPointerLock`, `exitPointerLock`, `pointerLockElement`) lives here too.
Split out of `sillar-webapi-core` (docs/CRATE-SPLIT.md): the core keeps the state of the document (style matching reads
it) and calls here through its hooks (`areas.rs`); the `sillar-webapi` facade registers them.

## Allowed dependencies
`sillar-dom`, `sillar-js`, `sillar-webapi-core`.

## Public interface
None for embedders: the facade is the only user.

## Security invariants
- A request needs a user gesture, which it consumes, a connected element of a supported type and a document the browser
  lets go fullscreen; the browser decides and can take the document out at any time.
- Waiting requests, exits and events are bounded.
- Pointer Lock only follows what the browser answers: it decides, checks the gesture and releases when it wants.

## How to test it
`cargo test -p sillar --test fullscreen`.

## Key files
`src/lib.rs`, `src/pointerlock.rs`.
