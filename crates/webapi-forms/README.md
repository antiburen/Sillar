# sillar-webapi-forms

Forms for scripts: control values, constraint validation, form submission and reset, activation behaviour
(`click`), `details`, `img`, `meter`, `progress` and `select`. `dialog` and popover are in `sillar-webapi-dialogs`.
Split out of `sillar-webapi-core` (docs/CRATE-SPLIT.md): the core keeps the state of the document and the pure queries
over it (form owner, selected options, disabled controls, the `multipart` body) and calls here through its hooks
(`areas.rs`, `Forms`); the `sillar-webapi` facade registers them.

## Allowed dependencies
`sillar-dom`, `sillar-css`, `sillar-html`, `sillar-js`, `sillar-url`, `sillar-strings`, `sillar-formvalue`, `sillar-webapi-host`, `sillar-webapi-core`.

## Public interface
None for embedders: the facade is the only user (`HOOKS`, and what the engine drives through it: implicit
submission, the values the user types and what is restored on going back).

## Security invariants
- A submission honours the frame sandbox and the `form-action` directive of the policy before anything is requested.
- Only `click` events made by the browser carry user activation; the events fired here are made with
  `new_trusted_event`.

## How to test it
`cargo test -p sillar-webapi --test dom --test events`.

## Key files
`src/lib.rs`.
