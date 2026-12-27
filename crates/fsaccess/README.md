# sillar-fsaccess

What a page may open and change with the file system access API, on the browser side: which places are never given,
which are never written, and how what was opened is walked without leaving it. A renderer never names a path: it holds a number for what
the user picked and the names below it.

## Allowed dependencies
None (`pruebas/capas.txt`). Used by the broker only, which runs it on its file threads.

## Public interface
- `Places`: built from the environment and the browser's own folders. `pick` and `pick_save` accept or refuse what
  the user chose (and say why, `Refusal`); `resolve` walks from an accepted folder to an entry under it; `list` lists a
  folder; `writable`, `child` and `removable` say what may be changed.
- `valid_name` and `writable_name`: the names a page may ask for, and those it may write.

## Security invariants
- Nothing on a network drive or a device path, nothing under the system folders, the application data folders, the
  browser's own folders, or any entry starting with a dot directly under the user's folder.
- Where `/` is a whole path (not Windows): nothing under `/bin`, `/boot`, `/dev`, `/efi`, `/etc`, `/lib*`, `/opt`,
  `/proc`, `/root`, `/run`, `/sbin`, `/snap`, `/sys`, `/usr`, `/var/{cache,lib,log,run,spool}`, the XDG and GnuPG
  folders the environment puts elsewhere, or `~/snap`. The user's folder and `/run/media` are given even when one of
  those holds them. Without an absolute `HOME`, nothing is given. Names are compared ignoring case to refuse (more, never
  less) and exactly to tell whether something is inside what was picked.
- `..` in a chosen path is refused; links are resolved before comparing. What is checked here is a path: whoever opens
  it afterwards uses `sillar-sys`'s `links` (`sillar-fswrite` does), and a process that can already write inside the
  picked folder can still race the reading of a file.
- Links and junctions are never followed below the picked entry, and every path reached is compared, resolved, against
  the refused places (short names included).
- The user's folder, Desktop, Documents and Downloads are not given whole, nor a folder that contains the user's
  folder. A drive root is never given.
- Nothing is written under `.hg` or `.jj`, nor under `.git` except its objects, references, logs, index and messages.
- Shortcuts and the file types Chrome marks as dangerous are neither listed nor opened by name; a few more that the
  shell acts on are never written.

## How to test
`cargo test -p sillar-fsaccess` (files in a temporary folder of its own, with invented places).

## Key files
`src/places.rs` (what is refused), `src/walk.rs` (walking, listing and removing), `src/names.rs` (names and file
types), `src/vcs.rs` (what is not written in a repository).
