# sillar-updater

Looking for a new version, saying so and, in the installed copy, leaving it downloaded and checked.
Nothing is installed. One anonymous request a day for the signed manifest (`sillar-update`), with a
network client of its own. No request at all without root keys, outside a publication build or in
test mode; on Linux none of it is compiled.

## Allowed dependencies
`sillar-strings`; on Windows also `sillar-sys`, `sillar-url`, `sillar-net`, `sillar-update`
(tests: `sillar-crypto`, `sillar-tls`; rehearsal builds, `ensayo` feature: `sillar-rehearsal`). `#![forbid(unsafe_code)]`.

## Public interface
- `Updates`: `start`, `view`, `take_changed`, `set_enabled`, `check_now`, `download_now`,
  `notice_painted`, `dismiss_notice`. No call waits for the network.
- `View`, `Status` and `Stage`: what the interface shows (`status_text`, `menu_item`, `dot`).
- `WEB`, `PUBLICATION`.

## Security invariants
- The request says nothing: no cookies, cache, `Referer`, `Accept-Language`, Client Hints, parameters,
  version or system; `User-Agent: SillarUpdate`; no connection shared with browsing.
- HTTPS only, redirects included, followed one by one, never to the local network; 16 KiB at most and a
  total deadline.
- Nothing is asked unless the attempt could be written down first; a state file that is damaged counts
  as switched off, and one of a later format is left alone.
- Only this crate's tests can change the trusted keys or the addresses; the `pruebas` feature does not
  compile in a publication build.

- Downloads only in the installed copy, switched on, of exactly the size and SHA-256 of a manifest
  verified again before use; names are ours. The folder is not followed through links or junctions,
  nothing is written into a file this download did not create, and one process downloads at a time.

## How to test
`cargo test -p sillar-updater`: HTTPS servers on 127.0.0.1 and keys made on the fly.

## Key files
`src/net.rs` (the client), `src/engine.rs` (state and schedule), `src/service.rs` (thread),
`src/download.rs` (files and transfer), `src/view.rs` (texts), `src/tests.rs`, `src/tests_download.rs`.
