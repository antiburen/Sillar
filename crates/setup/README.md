# sillar-setup

The Windows installer, inside the program itself: install, update and uninstall for one user, without
administrator rights. `sillar.exe --install` / `--uninstall` (first argument only), or a copy of the program named
`sillar-setup*.exe`. The portable program is not affected.

## Allowed dependencies
`sillar-sys` and `sillar-strings` (`pruebas/capas.txt`); `sillar-rehearsal` with the `ensayo` feature, which replaces
the real Windows with a fake one. Used by the application and `sillar-upgrade`.

## Public interface
- `run_if_asked`: the entry point of the application; returns the exit code if the command line asked for setup.
- `install` and `uninstall`, over `System` (registry, shortcuts, running programs), `Ui` (questions) and `Paths`.
- `refresh`, `registered_version`, `user_system`, `SETUP_LOCK` and the names `NEW_NAME`, `PREVIOUS_NAME`,
  `STATE_NAME`, `LOCK_NAME` and `START_NAME`: for `sillar-upgrade`, which changes the version of the installed copy. A new install removes
  whatever a version change left behind, and uninstalling removes it too.
- `parse` and `Options`: `--silent`, `--desktop-shortcut`, `--delete-profile`, `--allow-downgrade`, `--lang=`.
- `Exit`: 0 done, 1 failed, 2 bad arguments, 3 Sillar or another setup running, 4 cancelled, 5 newer installed.

## Security invariants
- Only `HKEY_CURRENT_USER`; never elevation.
- Nothing from the folder the setup runs from is loaded or run; only the program itself and the license texts are
  copied.
- Links and junctions are never followed to write or delete. A folder is removed only when empty; the profile only
  when asked, when it looks like a Sillar profile and no browser has it open, keeping its downloads.
- Uninstalling removes what `install.list` names and the installer would write: a changed list points nowhere else.
- An update is written beside the old file and renamed over it.

## How to test
`cargo test -p sillar-setup`: temporary folders and an in-memory registry. The real registry, the user's folders
and the message boxes are not exercised.

## Key files
`src/plan.rs` (registry values and the list), `src/install.rs`, `src/uninstall.rs`, `src/windows.rs` (the real
system), `src/tests.rs`.
