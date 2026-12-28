# sillar (crates/browser)

The application: window and UI, tabs, omnibox, profile, downloads, passwords, network broker
and process orchestration (sandboxed per-site renderers and media processes).

## Allowed dependencies
Any workspace crate it needs (`sillar-sys`, `sillar-net`, `sillar-protocol`, `sillar-engine`...). It is the
only one that talks to both the system and the network. The renderer code (`src/renderer/`) only
uses the engine and the protocol.

## Public interface
Binary `sillar`. Modules: `app` (window and UI), `host` (renderers, frames, ports, sockets,
IndexedDB, media), `renderer` (renderer process), `media` (media process), `profile`, `storage`,
`passwords`, `downloads`.

## Security invariants
- Every message from the renderer is hostile: its shape and ownership (page, document, request) are
  validated; speaking on behalf of another page gets the renderer killed.
- The browser sets the origin, top-level site and isolation; it applies the embedding policy
  (`host/embed.rs`) and the cookie and local-network policies.
- Processes are launched only through `sillar_sys::sandbox::launch`.

## How to test
`cargo test -p sillar` (real processes: `tests/processes.rs`, `frames.rs`, `idb.rs`, `media.rs`,
`autofill.rs`). Smoke: `-p sillar --test processes`. Test servers only on 127.0.0.1.

`tests/wpt.rs` runs web-platform-tests (an external copy, never in the repository) on the browser's processes, frames
included: `SILLAR_WPT_DIR` (the copy) and `SILLAR_WPT_DIRS` (folders or files), or `cargo x suites --solo wpt-browser`.
The runner (`tests/wpt_runner/`) is a loopback HTTP proxy, so no WPT host name is ever resolved, with no windows and no
sound. `SILLAR_WPT_INFORME=<file>` writes every subtest, `SILLAR_WPT_HILOS` sets how many files run at once (4) and
`SILLAR_WPT_CHROME=<chrome>` runs the same files headless in another browser, to compare.

## Key files
the broker in `sillar-host` (`crates/host`), `src/renderer/`,
`tests/wpt_runner/` (WPT runner), `src/app/mod.rs`, `src/startup.rs` (what is decided before the first window), `src/app/window.rs`, `src/app/permissions.rs` (site permissions per profile and the prompt queue), `src/commands.rs` (menus and shortcuts), `src/omnibox.rs`, `src/profile.rs`.
