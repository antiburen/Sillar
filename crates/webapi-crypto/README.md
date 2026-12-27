# sillar-webapi-crypto

WebCrypto for scripts: `crypto.subtle` and `CryptoKey` on top of `sillar-crypto`. Split out of `sillar-webapi` (docs/CRATE-SPLIT.md): the core
(`sillar-webapi-core`) calls it through its hooks (`areas.rs`) and the `sillar-webapi` facade registers and
re-exports it.

## Allowed dependencies
`sillar-crypto`, `sillar-js`, `sillar-webapi-core`.

## Public interface
None for embedders: whatever is marked `#[doc(hidden)]` is internal to sillar-webapi.

## Security invariants
- Its state lives in `ObjData::Area` with the area's own types: an object from another area, of another type or a
  plain object gives the same error as always (`crates/webapi/tests/areas.rs`).
- A key's material is wiped when its last reference is dropped; secure contexts only.

## How to test
Through the facade: `cargo test -p sillar-webapi` (`tests/window.rs`, `tests/areas.rs`) and the `wpt-engine` suite (`WebCryptoAPI`).

## Key files
`src/subtle.rs`.
