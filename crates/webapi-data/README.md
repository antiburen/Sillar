# sillar-webapi-data

The data interfaces for scripts: `Blob`, `File`, `FileReader`, `FormData`, `URL`, `URLSearchParams`, `TextEncoder`,
`TextDecoder` and `Storage`. Split out of `sillar-webapi-core` (docs/CRATE-SPLIT.md): the core keeps the types and what
other areas do with them (`data.rs`: reading a blob, streams fed by the host, form data entries, storage events) and
registers these classes through its hooks (`areas.rs`); the `sillar-webapi` facade fills them in.

## Allowed dependencies
`sillar-js`, `sillar-html` (decoders of `TextDecoder`), `sillar-url`, `sillar-webapi-host`, `sillar-webapi-core`.

## Public interface
None for embedders: the facade is the only user (`register`).

## Security invariants
- Every method checks what `this` is; what is read from a blob or written to storage is bounded as before.

## How to test
Through the facade: `cargo test -p sillar-webapi`.

## Key files
`src/lib.rs`.
