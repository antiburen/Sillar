# sillar-webapi-core

Core of the web API for scripts: DOM and Shadow DOM, custom elements, events and event loop,
CSSOM, form queries, fetch, XHR, streams, storage, canvas surfaces,
messaging between threads and windows, and the installation of a window's global object (`global.rs`). Script loading
and workers are in `sillar-webapi-scripts`, the interfaces of `Window` in `sillar-webapi-window`. Split out of `sillar-webapi`
(docs/CRATE-SPLIT.md); embedders keep using the `sillar-webapi` facade.

## Allowed dependencies
`sillar-url`, `sillar-dom`, `sillar-html`, `sillar-css`, `sillar-js`, `sillar-idb`, `sillar-crypto`, `sillar-shmem`, `sillar-webapi-host`,
`sillar-sys`.

## Public interface
Re-exported by `sillar-webapi`. Whatever is marked `#[doc(hidden)]` is internal to sillar-webapi (used by the areas and the
facade).

## Security invariants
- A window of another document is only reachable as the standard's cross-origin `WindowProxy` and `Location`
  (`sillar-webapi-frames`); which window each object of one runtime belongs to is decided here (`src/blank.rs`).
- Scripts are hostile: limits in `src/limits.rs`; CSP in `src/csp.rs`; structured cloning that
  validates what it receives in `src/message.rs`. `SharedArrayBuffer` and WebAssembly objects only travel within
  the agent cluster (the window and its dedicated workers): `message.rs` (another process, disk) rejects them.
- The areas (WebGL, 2D canvas, IndexedDB, media, WebCrypto) keep their state in `ObjData::Area`, which can only be read with its
  exact type (`ObjData::area::<T>`), giving the same error as before if it is not. The core calls them through the
  table in `src/areas.rs`, which is set only once when the first window is created and is not reachable from
  JavaScript; hooks that receive `&ObjData` do not touch `cx.s` or call back into JavaScript.

## How to test
`cargo test -p sillar-webapi-core` (unit tests). The rest, through the facade: `cargo test -p sillar-webapi`, the
`wpt-webapi` and `wpt-engine` suites.

## Key files
`src/cx.rs`, `src/obj.rs`, `src/areas.rs`, `src/global.rs`, `src/bind.rs`, `src/events.rs`,
`src/eventloop.rs`, `src/node.rs`, `src/element.rs`, `src/forms.rs`, `src/net.rs`, `src/worker.rs`,
`src/message.rs`, `src/canvas.rs`, `src/window_api.rs`, `src/blank.rs`. In-house JavaScript: `*.js` in `src/`.
