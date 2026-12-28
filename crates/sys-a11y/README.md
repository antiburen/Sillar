# sillar-sys-a11y

What Windows screen readers (and other UI Automation clients) ask of a Sillar window, one of the few crates allowed to
use `unsafe` (RULES, rule 3). `Uia` implements `sillar_a11y::Platform` for one window of `sillar-sys`. Nothing in the
browser creates it yet.

## Allowed dependencies
`sillar-a11y` (the tree), `sillar-strings` (the program name), `sillar-sys` (the window) and `sillar-sys-ffi` (COM and
the loading of system libraries). The renderer must not reach it (`pruebas/capas.txt`). `uiautomationcore.dll`,
`oleaut32.dll` and `user32.dll` are loaded on first use.

## Public interface
- `Uia::new(window, on_first_query)`: answers `WM_GETOBJECT` for that window. `on_first_query` runs once, inside the
  window procedure: it only notes it and wakes the loop, which then calls `update` with the whole tree.
- `Platform`: `update` after each change of the tree, `focus` (the keyboard may be in the interface), `invoked` once a
  `Press` has been carried out (never from the action channel: raising the event inside the call does not return),
  `announce`, `set_actions` and `close`. The action sink is called from UI Automation threads: it only queues and wakes.
  An action is a request, not a permission: whoever carries it out applies the same checks as for a real click.
- `heard` / `sleep`: whether anybody asked since the last call, and dropping the snapshot until the next query (which
  calls the `wake` given to `sleep`).
- `set_web_document(doc)`: that document is a page. The others are interface of the program.
- `PROGRAM_NAME`, `WEB_FRAMEWORK_ID`: how it names itself (`src/identity.rs`, the only place).

## What it gives
Fragment tree with stable runtime ids, names, roles (control type and, in pages, ARIA role and properties), states,
rectangles, hit testing, focus, the Invoke, Toggle and Value patterns, structure and property events, notifications.
Until something asks, `update` does nothing: no snapshot, no COM objects.

## Security invariants
- Every `unsafe` block carries `// SAFETY:`; no caller can cause undefined behavior with valid Rust arguments.
- Every COM object is reference counted and shares the state through an `Arc`. Questions read an immutable snapshot
  (`TabTree::snapshot`); no lock is held while an event is raised or an action is sent.
- An object that outlives its node, its window or its `Uia` answers `UIA_E_ELEMENTNOTAVAILABLE`.
- A secret field has no value in the model: only dots come out.
- What a client writes is capped (`MAX_SET_VALUE`).
- A panic inside a call from the system ends the process (it cannot cross the boundary).

## How to test
`cargo test -p sillar-sys-a11y`: the providers called as COM calls them, and the system's UI Automation client, in a
child process, over a window that is never shown. No screen reader is started and no other window is looked at.

## Key files
`src/provider.rs` (the COM objects), `src/model.rs` (what each element answers, no `unsafe`), `src/events.rs`,
`src/platform.rs`, `src/identity.rs`, `src/win.rs` (the functions and types of Windows).
