# sillar-engine-host

The contract between the page engine (`sillar-engine`) and whoever embeds it: the `Host` trait and the types that cross
it. The engine re-exports it as `sillar_engine::host`.

## Allowed dependencies
The crates its types come from. Never the network, the IPC protocol or the engine itself.

## Public interface
- `Host`: everything the engine asks for is asynchronous; the answers come back through methods of `Page`.
- Requests and responses (`FetchRequest`, `ResponseHead`, `NavigationRequest`), input (`InputEvent`), what the page
  asks the embedder to show or do, and the services of worker threads (`ScriptServices`).

## Security invariants
- No `unsafe`, no I/O: only types and default implementations that refuse or do nothing.

## How to test
It has no behaviour of its own; `cargo test -p sillar-engine` exercises it.

## Key files
`src/lib.rs`.
