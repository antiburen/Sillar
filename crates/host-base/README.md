# sillar-host-base

What the broker and the two crates split out of it share to launch and attend child processes. Split out of
`sillar-host` (docs/CRATE-SPLIT.md), below `sillar-gpuhost` and `sillar-mediahost`.

## Allowed dependencies
`sillar-sys`, `sillar-protocol` (`pruebas/capas.txt`). It must not reach the network, broker, profile, renderer or engine.

## Public interface
- `startup`: `wait` for a child's first messages with no wall-clock limit (`Limits`: no progress, CPU spent).
- `hang`: when to give a silent process up for hung (`Silence`, `Unacked`, `cpu`).
- `send`: `post` and `checked`, what every message to a renderer goes through (validation, control or in order).
- `inbox`: the queue to the interface thread (`Inbox`, `Waker`), re-exported as `sillar_host::inbox`.

## Security invariants
- A renderer that says it gave WebAssembly memory back stays charged for what it keeps committed.
- A message the renderer would refuse is never sent: it is counted, and stops a debug build.

## How to test
`cargo test -p sillar-host-base` (fake children and clocks; only `tests/wasm_memory.rs` launches a sandboxed one).

## Key files
`src/startup.rs`, `src/hang.rs`, `src/send.rs`, `src/inbox.rs`, `src/wasm_memory.rs`.
