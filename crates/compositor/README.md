# sillar-compositor

Test-only headless Wayland compositor: the fake one of `sillar-wayland` (`fake`, acting as a desktop) served
on a socket, so that the whole browser can run without a desktop session. Never part of the browser.

## Allowed dependencies
`sillar-sys` (stream sockets with descriptors, shared memory) and `sillar-wayland`, both with `pruebas`.
Everything is behind the `pruebas` feature of this crate and Linux only.

## Public interface
- `Compositor`: listens on a path for one client and tells what it saw (`Seen`).
- `serve`: every client of a listener, each with its own isolated compositor.
- Binary: `sillar-compositor [--jaula DIR] [--] command args...` runs a command with `WAYLAND_DISPLAY`,
  `XDG_RUNTIME_DIR`, `HOME` and the XDG folders of its own, without session bus. `cargo x compositor` builds
  and runs it. With `--jaula` it first copies itself into `DIR` and runs from there, so that everything it
  launches inherits what the system grants to that folder (in Ubuntu, the AppArmor profile that allows user
  namespaces).

## Security invariants
- `#![forbid(unsafe_code)]`.
- The socket lives in a folder created for the run with mode `0700`.
- Clients are isolated from each other: no shared clipboard, focus or windows.

## How to test
`cargo test -p sillar --test linux_page`; `cargo x compositor -- cargo test -p sillar --test windows`.

## Key files
`src/lib.rs` (serving a client), `src/main.rs` (the runner).
