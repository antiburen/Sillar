# rsm-fsaccess

What a page may open with `showOpenFilePicker` and `showDirectoryPicker`, on the browser side: which places are never
given, and how what was opened is walked without leaving it. A renderer never names a path: it holds a number for what
the user picked and the names below it.

## Allowed dependencies
None (`pruebas/capas.txt`). Used by the broker only, which runs it on its file threads.

## Public interface
- `Places`: built from the environment and the browser's own folders. `pick` accepts or refuses what the user chose
  (and says why, `Refusal`); `resolve` walks from an accepted folder to an entry under it; `list` lists a folder.
- `valid_name`: the names a page may ask for.

## Security invariants
- Nothing on a network drive or a device path, nothing under the system folders, the application data folders, the
  browser's own folders, or any entry starting with a dot directly under the user's folder.
- Links and junctions are never followed below the picked entry, and every path reached is compared, resolved, against
  the refused places (short names included).
- In write mode the user's folder, Desktop, Documents and Downloads are not given whole, nor a folder that contains
  the user's folder. A drive root is never given.

## How to test
`cargo test -p rsm-fsaccess` (files in a temporary folder of its own, with invented places).

## Key files
`src/places.rs` (what is refused), `src/walk.rs` (names, walking and listing).
