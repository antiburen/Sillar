# sillar-rehearsal

What tells a rehearsal build of the updates from the published program: the mark it carries inside, and the
stamp appended to its executable (the version it says it is, the throwaway root keys it trusts, a port of
127.0.0.1 and the folder it lives in). `cargo x ensayo-actualizacion` writes stamps; `sillar-setup`,
`sillar-updater` and `sillar-upgrade` read them, only with their `ensayo` feature.

A normal build has none of that code. A rehearsal build does nothing without a stamp, outside its folder or
without the folder's marker file; it only downloads from 127.0.0.1 and never touches the user's folders or
registry. `release.yml`, `package-release.ps1` and `cargo x comprobar` reject an executable with the mark.

## Allowed dependencies
None. `#![forbid(unsafe_code)]`.

## Public interface
`MARK`, `Stamp` (`encode`, `decode`, the folders inside its root, `log`, `take_cut`), `Fail`, `stamp`.
