# sillar-wayland

The client side of the Wayland protocol in safe Rust, without `libwayland`: what the Linux windows of
`sillar-sys` are made of. It does no I/O of its own: it receives bytes and descriptors and leaves the bytes
and descriptors to send.

## Allowed dependencies
None. Used by `sillar-sys` (Linux only), which owns the socket, the shared memory and the clock.

## Public interface
- `Client<P: Platform>`: `receive`, `output`/`sent`, `poll_event`, `ready`, `broken`.
- Windows: `create_window`, `destroy_window`, `info`, `set_title`, `set_min_size`, `set_maximized`,
  `set_minimized`, `set_size`, `set_visible`, `set_hit_test`, `request_redraw`.
- Painting: `take_canvas`, `commit_canvas` (with damage), `canvas`, `release_surface`, `surface_bytes`.
- `Platform`: what the operating system provides (a pool of shared memory and its descriptor, writing into
  it, reading the keyboard map file).
- `Event`, `HitTest`/`Area`: title bar and resize borders are decided here, on the client side.
- `wire`: the message codec. `fake` (feature `pruebas`): a scripted compositor that also checks what a client
  must not do.

## Security invariants
- `#![forbid(unsafe_code)]`. The compositor is foreign data: a malformed message, an unknown object or opcode
  or a size out of range closes the connection with an error; no panic, no unbounded loop or memory.
- Limits: message 64 KiB, 4096 objects, 512 globals, 32 outputs, 64 queued descriptors, 4 MiB of pending
  output, keyboard map 1 MiB, buffers of 16384 pixels a side and 256 MiB.
- A buffer the compositor holds is never written; nothing waits for a release: the frame is presented when it
  arrives.
- Each window keeps a private copy of its pixels and two shared buffers; memory is not allocated again at
  each step of an interactive resize.

## How to test
`cargo test -p sillar-wayland`: conversations with the fake compositor, hand-written byte vectors, hostile
messages, caps and thousands of mutated conversations. Against a real compositor:
`cargo run --release -p sillar-sys --example ventana`.

## Key files
`src/client.rs` (registry, seat, dispatch), `src/window.rs` (surfaces and buffers), `src/input.rs`,
`src/conn.rs` (objects and queues), `src/wire.rs`, `src/fake.rs`.
