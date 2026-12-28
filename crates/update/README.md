# sillar-update

Signed updates: the manifest format, its strict parser and its verification, plus the client's schedule,
saved state and what it offers. No network, no disk, no clock and no randomness: everything comes in as an
argument. `sillar-updater` does the rest.

## Allowed dependencies
`sillar-crypto`. `#![forbid(unsafe_code)]`.

## Public interface
- `verify(data, trust, channel, platform, seen, clock)`: a signed manifest to a `Verified` one, or why not.
- `TRUST`: the root public keys compiled into the program. They are undefined, so verification always fails.
- `Trust`, `Seen`, `Verified` (`applies`, `artifact`), `Manifest` (`parse`, `to_body`), `Artifact`, `Version`.
- `due`: whether the staged rollout has reached this user's draw.
- `State` (`encode`, `decode`), `is_newer`: what the client remembers, as versioned text.
- `next_check`, `start_delay`, `automatic`, `first_valid`, `record`, `offer`, `stale`: when to ask, which origin
  counts and what to show.
- `wanted`, `keeps`, `Record`, `is_rest`, `strong_etag`, `space_needed`, `Sha256`: which artifact to hold,
  what is left over, the note kept to resume it and what is accepted from the server.
- `CURRENT`: this program's version (`[workspace.package]`).
- `Authorization` and `sign_manifest`: the signing side, used by `cargo x clave` and `cargo x publicacion`.

## Security invariants
- The body is not parsed until both signatures hold; signatures are domain separated and cover the epoch.
- A repeated key, a number not written in its only form or a missing field rejects the whole manifest.
- Neither an older key epoch nor an older serial is accepted, and nothing expired, even with the clock set back.
- The same or a lower version never applies.

## How to test
`cargo test -p sillar-update`. Test keys are generated on the fly; there is no private key in the repository.

## Key files
`src/signed.rs` (envelope and verification), `src/manifest.rs` (body), `src/state.rs`, `src/schedule.rs`,
`src/check.rs` (client), `src/download.rs`, `src/tests.rs` (attacks), `src/tests_client.rs`.
