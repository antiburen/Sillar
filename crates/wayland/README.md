# sillar-wayland

The client side of the Wayland protocol in safe Rust, without `libwayland`: what the Linux windows of
`sillar-sys` are made of. It does no I/O of its own: it receives bytes and descriptors and leaves the bytes
and descriptors to send.

## Allowed dependencies
None. Used by `sillar-sys` (Linux only), which owns the socket, the shared memory and the clock.

## Public interface
- `Client<P: Platform>`: `receive`, `output`/`sent`, `poll_event`, `ready`, `broken`.
- Windows: `create_window`, `destroy_window`, `info`, `set_title`, `set_min_size`, `set_maximized`,
  `set_fullscreen`, `set_minimized`, `set_size`, `set_visible`, `set_hit_test`, `request_redraw`, `output_of`.
- Popups: `create_popup` (with or without input), `place_popup`, `popup_rect`. No grab.
- Pointer: `set_cursor` (`Shape`): `cursor-shape-v1`, or else an image of the theme (`xcursor`).
- Sizes and coordinates are pixels; `Info::scale` is in 120ths (`UNIT`), up to `MAX_SCALE`.
- Clipboard and primary selection (`copy`, `clear_selection`, `fetch`/`fetched`, `clipboard_changes`, `owns`,
  `offers_image`), only with the keyboard focus; dropped files (`set_accepts_files`, `Event::Drop`). Transfers go
  through pipes that the caller watches (`pipes`, `transfer_deadline`, `pump`).
- Input method (`text-input-v3`): `set_ime_allowed`, `set_ime_secret` (a password: never enabled),
  `set_ime_cursor_area`, `set_ime_surrounding`, `cancel_ime`; `Event::Ime`.
- Pointer lock (`pointer-constraints`, `relative-pointer`): `lock_pointer`, `pointer_locked`, `unlock_pointer`,
  `Event::RelativeMotion`. Released when the keyboard or the pointer goes, on hiding and on destroying.
- `export`, `exported_handle`: the name of a window for other programs (`xdg-foreign`), for portal dialogs.
- `fence`, `passed`: whether the compositor has seen what was asked before.
- `formats`: text, `text/uri-list` and PNG (writing only).
- Painting: `take_canvas`, `commit_canvas` (with damage), `canvas`, `release_surface`, `surface_bytes`.
- `Platform`: what the operating system provides (a pool of shared memory and its descriptor, writing into
  it, reading the keyboard map file, a cursor image, non-blocking pipes).
- `Event`, `HitTest`/`Area`: title bar and resize borders are decided here, on the client side.
- `wire`: the message codec. `fake` (feature `pruebas`): a scripted compositor that also checks what a client
  must not do.

## Security invariants
- `#![forbid(unsafe_code)]`. The compositor is foreign data: a malformed message, an unknown object or opcode
  or a size out of range closes the connection with an error; no panic, no unbounded loop or memory.
- Limits: message 64 KiB, 4096 objects, 512 globals, 32 outputs, 64 queued descriptors, 4 MiB of pending
  output, keyboard map 1 MiB, buffers of 16384 pixels a side and 256 MiB, scale 16, 8 nested popups, 128
  cursor images.
- What another program offers is foreign data: 64 types of 256 bytes an offer, 32 MiB a transfer, 16 transfers,
  no transfer blocks; one that does not end is dropped (the caller's deadline; 10 s for a drop, 30 s without
  progress when sending). Of a dropped list, only absolute `file:` paths of this host, 4096 of 4095 bytes.
- Input method text: control characters removed, a deletion only inside the surrounding text that was given
  (4000 bytes) and between characters. An exported window name: 64 printable ASCII bytes.
- Cursor theme files are foreign data too: 16 MiB a file, 256 pixels a side, 16 themes followed, names that
  cannot leave the theme directory.
- Keyboard focus lost while the compositor runs a move, resize or window menu asked by us, with the window
  still active, is not reported (`KeysReleased` is).
- A buffer the compositor holds is never written; nothing waits for a release: the frame is presented when it
  arrives.
- Each window keeps a private copy of its pixels and two shared buffers; memory is not allocated again at
  each step of an interactive resize.

## How to test
`cargo test -p sillar-wayland`: conversations with the fake compositor, hand-written byte vectors, hostile
messages, caps and thousands of mutated conversations. Against a real compositor:
`cargo run --release -p sillar-sys --example ventana`.

## Key files
`src/client.rs` (registry, seat, outputs, dispatch), `src/window.rs` (surfaces and buffers), `src/popup.rs`,
`src/scale.rs`, `src/input.rs`, `src/text.rs`, `src/lock.rs`, `src/export.rs`, `src/data.rs`, `src/formats.rs`, `src/cursor.rs`, `src/xcursor.rs`, `src/conn.rs` (objects and queues),
`src/wire.rs`, `src/fake.rs`.
