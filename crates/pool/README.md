# sillar-pool

The threads that decode off the page thread, shared by all the pages of a process and started with the first job,
and `Waker`, how they tell the engine thread that something is ready. Two queues: what painting needs, and what a
script asked for (`createImageBitmap`, `img.decode()`, `toBlob`), which gives way and leaves a thread free.
Split out of `sillar-engine` (docs/CRATE-SPLIT.md).

## Allowed dependencies
None.

## Public interface
`spawn`, `spawn_behind`, `Waker`.

## Security invariants
- A fixed, small number of threads, whatever the page asks for.

## How to test
`cargo test -p sillar-pool`.

## Key files
`src/lib.rs`.
