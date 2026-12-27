# sillar-webapi-dialogs

`dialog`, the `popover` attribute with its invokers, command buttons (`command`, `commandfor`) and `CloseWatcher` for
scripts, and the close watcher stack that decides what Escape or a click outside closes.
Split out of `sillar-webapi-forms` (docs/CRATE-SPLIT.md): the core keeps the state of the document and calls here through
its hooks (`areas.rs`, `Forms`), and forms reach dialogs the same way; the `sillar-webapi` facade registers them.

## Allowed dependencies
`sillar-dom`, `sillar-js`, `sillar-webapi-core`.

## Public interface
None for embedders: the facade is the only user (`hooks`).

## Security invariants
- Only `click` events made by the browser carry user activation; the events fired here are made with
  `new_trusted_event`.
- Dialogs opened without a new user gesture close together with one Escape, and `cancel` can only be prevented with a
  gesture that has not been used.
- Popover and dialog state is per document and goes with it.

## How to test it
`cargo test -p sillar-webapi --test command --test dom --test events`; `cargo test -p sillar-engine --test dialogs --test inert`.

## Key files
`src/dialog.rs`, `src/popover.rs`, `src/closewatch.rs`, `src/command.rs`.
