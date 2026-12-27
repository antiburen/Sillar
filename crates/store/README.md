# sillar-store

What the profile stores share: the sealing interface, deletions the system refuses to do, and the
validated list format.

## Allowed dependencies
None.

## Public interface
- `Cipher`: how a store seals what it writes (each store gives its own DPAPI entropy), and how it
  learns that something can no longer be unsealed.
- `erase`: `Erase`, a sealed list of files a folder still has to delete; retried, and done before
  anything is read.
- `tlv`: tagged list items with lengths; also the message format of IndexedDB.

## Security invariants
- Names in a pending-deletion list cannot leave their folder.
- Decoding validates tags, lengths, numbers, depth and trailing bytes, with a memory budget.

## How to test
`cargo test -p sillar-store`.

## Key files
`src/lib.rs`, `src/erase.rs`, `src/tlv.rs`.
