# sillar-webapi

Web API for scripts: DOM, Shadow DOM, custom elements, events, event loop, CSSOM, fetch, XHR,
streams, workers, messaging, WebSocket, EventSource, IndexedDB, Canvas 2D, MSE, forms and
storage. It joins `sillar-js` with `sillar-dom`. It is the facade: only `Window`, the worker
thread and the table of area hooks live here (`window.rs`, `worker_thread.rs`). The core is in
`sillar-webapi-core`; WebGL, 2D canvas, IndexedDB, media and WebCrypto in `sillar-webapi-webgl`, `-canvas`, `-idb`, `-media` and
`-crypto`; the `Host` trait and the canvas and WebGL contracts in `sillar-webapi-host`. This crate
re-exports all of it under the same names.

## Allowed dependencies
`sillar-url`, `sillar-dom`, `sillar-html`, `sillar-css`, `sillar-js`, `sillar-webapi-host`, `sillar-webapi-core` and the
areas (in tests also `sillar-idb`, `sillar-webgl`, `sillar-webgl-gpu`, `sillar-sys`). No networking, processes or
layout: the embedder provides them through the `Host` trait.

## Public interface
`Window` (the context of a page: `eval`, tasks, timers, `swap_tree`, `control_state`),
`Host` (what it asks of the embedder), `WindowOptions`, workers and `limits`.

## Security invariants
- Scripts are hostile: limits on nodes, depth, listeners, timers, tasks, workers and
  message queues (`sillar-webapi-core`, `src/limits.rs`).
- CSP (`webapi-core/src/csp.rs`), tainting of cross-origin canvases and realms: each window only
  recognizes the objects of its own realm as its own.
- Structured cloning (`webapi-core/src/message.rs`) validates what it receives from other documents and workers.
- Areas keep their state in their own types (`ObjData::Area`, accessed by exact type): an object from one
  area never passes through another (`tests/areas.rs`). The hook table is set once and is not visible to JavaScript.

## How to test
`cargo test -p sillar-webapi` (per-area tests in `tests/`). WPT: `cargo x suites --solo wpt-webapi`
with `SILLAR_WPT_DIR` (per-folder minimums in `pruebas/minimos.txt`). Smoke: `-p sillar-webapi --test dom`.

## Key files
`src/window.rs` (`Window` and the `AREAS` table), `src/worker_thread.rs`, `src/plugins.rs`
(`navigator.plugins` and `mimeTypes`: Chrome's 5 PDF entries if the viewer is enabled; registered through
`areas`). For the core and the areas, see their crate sheets.
Proposed split of this crate: `docs/CRATE-SPLIT.md`.
