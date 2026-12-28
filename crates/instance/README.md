# sillar-instance

One browser per profile, like Chrome: a second start passes what it was asked to the one already open
and exits. Two processes on one profile would overwrite each other's files.

## Allowed dependencies
`sillar-sys`, `sillar-strings`. `#![forbid(unsafe_code)]`.

## Public interface
- `claim(dir, request, forward, older, ask)`: take the profile, or hand `request` to its owner.
- `Launch` (what a start asks for, `decode` on the receiving side), `Claim`, `Ask` and `dialog`.
- `in_use(dir)` (Windows): for the installer.

## Invariants
- Without `forward` (test scripts) nothing is ever sent to an open browser: it may be the user's.
- A second browser is never opened on top of a taken profile unless the other cannot be reached at all.

## How to test
`cargo test -p sillar-instance`.
