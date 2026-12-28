# sillar-replace

Files of the profile that are rewritten whole: nothing new is lost when the old one cannot be replaced, and nothing
that cannot be read now is written over.

## Allowed dependencies
`sillar-sys`. `#![forbid(unsafe_code)]`.

## Public interface
- `write`, `write_unless`, `remove`, `exists`, `purge`.
- `load`, `load_now`: what is there, `Stored` (a value, nothing, unreadable); `share_wait` for several reads in a row.
- `beside`, `set_aside`, `lost`, `found`: what to do with a file that cannot be read or understood.

## Invariants
- What cannot be read now, or a newer version wrote, is never written over nor set aside.
- `<file>.nuevo` is always whole; an empty one means the file was deleted.

## How to test
`cargo test -p sillar-replace`.
