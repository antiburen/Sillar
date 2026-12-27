# sillar-webapi-fsaccess

`showOpenFilePicker`, `showSaveFilePicker`, `showDirectoryPicker` and the `FileSystemHandle`, `FileSystemFileHandle`,
`FileSystemDirectoryHandle` and `FileSystemWritableFileStream` objects, in windows of secure contexts.

## Allowed dependencies
`sillar-js`, `sillar-webapi-core`, `sillar-webapi-host` (`pruebas/capas.txt`). The facade installs it.

## Public interface
`install` (the names, built on first use) and `answer` (what the browser replies, delivered in a task).

## Invariants
- A script only holds a permission number and names below it; the browser checks every request.
- A picker, and asking to change something opened for reading, need a user gesture, and use it up.
- Writes go to the browser in pieces of at most 1 MiB, one at a time for each writer.
- Handles cannot be cloned (`DataCloneError`): they do not survive their document.

## How to test
`cargo test -p sillar-webapi --test fsaccess`.

## Key files
`src/fsaccess.js` (the interfaces), `src/lib.rs` (the natives and the answers).
