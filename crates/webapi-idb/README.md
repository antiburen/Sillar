# sillar-webapi-idb

IndexedDB for scripts: the API in JavaScript (`idb.js`) and its binding, through messages, to the browser's storage engine (`sillar-idb`). Split out of `sillar-webapi` (docs/CRATE-SPLIT.md): the core
(`sillar-webapi-core`) calls it through its hooks (`areas.rs`) and the `sillar-webapi` facade registers and
re-exports it.

## Allowed dependencies
`sillar-idb`, `sillar-js`, `sillar-webapi-host`, `sillar-webapi-core`.

## Public interface
None for embedders: whatever is marked `#[doc(hidden)]` is internal to sillar-webapi.

## Security invariants
- Its state lives in `ObjData::Area` with the area's own types: an object from another area, of another type or a
  plain object gives the same error as always (`crates/webapi/tests/areas.rs`).
- Values are cloned and validated when crossing to the browser; a broken incoming stream is no longer
  listened to.

## How to test
Through the facade: `cargo test -p sillar-webapi` (`tests/idb.rs`) and the `wpt-webapi` suite (`IndexedDB`).

## Key files
`src/idb.rs`, `src/idb.js`.
