# sillar-host-sw

The service worker registrations of a profile on disk, for the broker (`sillar-host`).

## Allowed dependencies
`sillar-sys` (DPAPI and file replacement), `sillar-codec` (CRC-32), `sillar-idb` (sealing and message format), `sillar-sw`
(keys). Never the network, the IPC protocol or the broker.

## Public interface
- `Store`: one file per partition and origin, sealed like the rest of the profile, with site and byte caps.
- `Disk`: the `Store` on its own thread; whoever browses does not wait for the disk to open or to save.
- `Dpapi`: the cipher of the profile.

## Security invariants
- What is on disk is hostile: every length and checksum is verified, and a damaged file is deleted, never trusted.
- A file that cannot be read is left alone; deleting a site takes it too.
- No `unsafe`.

## How to test
`cargo test -p sillar-host-sw`.

## Key files
`src/store.rs`, `src/disk.rs`.
