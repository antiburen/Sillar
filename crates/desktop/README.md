# sillar-desktop

The parts of the Linux windows of `sillar-sys` that need neither `unsafe` nor its types: where the sockets of the
compositor and of the session bus are, the files that the user configuration names, the desktop settings,
followed on their own thread, and the portal requests (file dialogs, inhibiting idle), each on its own thread
and connection. Empty outside Linux.

## Allowed dependencies
`sillar-dbus`, `sillar-wayland` (its `file:` address reader) and `sillar-xkb`. Used by `sillar-sys` (Linux only).

## Public interface
- `wayland_socket`: the socket that `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR` name.
- `read_data`, `compose`: a regular file with a size limit; the Compose table of the user or of the system.
- `bus::connect`, `bus::Watcher`, `bus::dark`, `bus::reduced_motion`: the session bus and the desktop settings.
- `portal::Chooser` (`Ask`, `FileKind`): a file dialog; dropping it cancels it. `portal::Inhibition`.

## Security invariants
- `#![forbid(unsafe_code)]`. What needs a system call (who we are, for the bus) is handed in by the caller.
- What the file dialog answers is foreign data: only absolute `file:` paths of this host, all of them or an
  error.
- A file is read only if it is a regular one and fits its limit; opening it never waits (`O_NONBLOCK`).

## How to test
`cargo test -p sillar-desktop` (names, filters and addresses); the rest through `sillar-sys`:
`cargo test -p sillar-sys` (its Linux window tests).

## Key files
`src/files.rs`, `src/bus.rs`, `src/portal.rs`.
