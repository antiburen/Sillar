# rsm-webapi-fsaccess

`showOpenFilePicker`, `showDirectoryPicker` and the `FileSystemHandle`, `FileSystemFileHandle` and
`FileSystemDirectoryHandle` objects, in windows of secure contexts.

## Allowed dependencies
`rsm-js`, `rsm-webapi-core`, `rsm-webapi-host` (`pruebas/capas.txt`). The facade installs it.

## Public interface
`install` (the names, built on first use) and `answer` (what the browser replies, delivered in a task).

## Invariants
- A script only holds a permission number and names below it; the browser checks every request.
- A picker needs a user gesture, and uses it up.
- Handles cannot be cloned (`DataCloneError`): they do not survive their document.

## How to test
`cargo test -p rsm-webapi --test fsaccess`.

## Key files
`src/fsaccess.js` (the interfaces), `src/lib.rs` (the natives and the answers).
