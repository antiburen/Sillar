# sillar-dbus

A D-Bus client in safe Rust with only what the Linux side of `sillar-sys` uses: the message format, the
connection to the session bus and three desktop portals. It opens no socket: the caller hands it one already
connected (`Read` + `Write`), with its timeouts set.

## Allowed dependencies
None. Used by `sillar-sys` (Linux only), which owns the sockets and the threads.

## Public interface
- `session_addresses`: where the session bus is (`DBUS_SESSION_BUS_ADDRESS`, or `$XDG_RUNTIME_DIR/bus`).
- `Conn`: `EXTERNAL` authentication, `Hello`, `send`, `receive`, `call`. `Message`, `Kind`, `Value`.
- `Settings`: `org.freedesktop.portal.Settings` (dark theme, reduced motion), read and followed.
- `Inhibitor`: `org.freedesktop.portal.Inhibit` (idle, suspend); it lasts as long as its connection. `reach`
  asks only the bus whether there is a portal, and `on` asks it, for who cannot wait for it.
- `FileChooser`: `org.freedesktop.portal.FileChooser` (open, save, pick a folder); closing its connection
  cancels the dialog.
- `fake` (feature `pruebas`): a bus and a portal for tests.

## Security invariants
- `#![forbid(unsafe_code)]`. What arrives is foreign data: a message that does not follow the specification
  is an error; no panic, no unbounded recursion, loop or memory.
- Limits: message 4 MiB (checked before reading it), 32 nested containers, 65536 values, 64 messages kept
  while waiting for a reply, 1024 unrelated ones read at most, 4096 chosen files.
- Signals are believed only from the unique name that owns the portal, and a reply only from the callee or the
  bus.

## How to test
`cargo test -p sillar-dbus`: conversations with the fake bus, hand-written byte vectors, the limits and
thousands of mutated and random messages.

## Key files
`src/wire.rs`, `src/message.rs`, `src/conn.rs`, `src/portal.rs`, `src/chooser.rs`, `src/address.rs`, `src/fake.rs`.
