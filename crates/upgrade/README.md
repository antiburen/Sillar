# sillar-upgrade

Puts the already downloaded version in place of the installed one, and goes back if it does not start. Windows only.
The lower half of the updates: the application calls it; checking and downloading is `sillar-updater`.

## Allowed dependencies
`sillar-sys`, `sillar-setup` (names, lock, registry) and `sillar-update` (verification).

## Public interface
`Env::installed` (`None` for the portable copy and in test mode); `startup` and `started_well` for every start of the
browser, over the same `Env`; `ready`, `prepare` and `Prepared::hand_over` to install; `activate` for `--activar`.

## Security invariants
- The signed manifest is verified again and the copy is hashed from a handle that denies writing, deleting and
  renaming until the process that launches it exits. The one that renames does it through its own checked handle.
- Never a version equal or older than the running one, nor one that already failed.
- One change at a time, also across Windows sessions of the same user. A state file that cannot be read is
  never taken as empty, or the versions that failed would be forgotten.
- There is always a `sillar.exe`: it is replaced by one rename. The previous one is a copy, not a hard link:
  with a second link Windows lets a running program be renamed over.
- Links and junctions are never followed. No registry outside `HKEY_CURRENT_USER`.
- `--ensayo`, `--activar` and the state file are a contract between versions.

## How to test
`cargo test -p sillar-upgrade`: temporary folders, a registry in a file and fake programs that are this test
binary. The real installed program is never run.

## Key files
`src/prepare.rs`, `src/activate.rs`, `src/start.rs`, `src/state.rs` (pure), `tests/cambio.rs`.
