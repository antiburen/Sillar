# sillar-profile

The browser profile, for the broker only: the encrypted profile folder and files, partitioned
`localStorage`, saved passwords and addresses (with CSV import and the generator), downloads and
interface language. Split out of `sillar` (docs/CRATE-SPLIT.md); `sillar` re-exports each module under
its usual name (`sillar::profile`, `sillar::storage`, `sillar::passwords`...).

## Allowed dependencies
`sillar-sys`, `sillar-url`, `sillar-protocol`. It must not reach, even indirectly, the renderer, the engine or the
web API (`prohibido sillar-profile` in `pruebas/capas.txt`): profile data is never linked with code
that processes pages.

## Public interface
`profile`, `storage`, `passwords`, `downloads`, `locale` (used by `sillar`).

## Security invariants
- Everything except the settings is sealed (`sillar_crypto::seal`: DPAPI on Windows; on Linux a key kept in the
  profile, which does not protect against other programs of the same user) and writes are atomic
  (`src/profile.rs`); in incognito the profile is not written.

## How to test
`cargo test -p sillar-profile`; through `sillar`: `cargo test -p sillar` (`autofill`...).

## Key files
`src/profile.rs`, `src/storage.rs`, `src/passwords/store.rs`, `src/downloads.rs`, `src/locale.rs`.
