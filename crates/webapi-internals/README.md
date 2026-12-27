# sillar-webapi-internals

`ElementInternals` for scripts: `shadowRoot`, `CustomStateSet` (whose states the `:state()` selector matches) and,
for form-associated custom elements, `form`, `labels`, `setFormValue` and `setValidity`.
`attachInternals` stays in `sillar-webapi-core`, which knows the element of each object; the `sillar-webapi` facade adds
the members here to the class.

## Allowed dependencies
`sillar-dom`, `sillar-js`, `sillar-webapi-core`.

## Public interface
None for embedders: the facade is the only user (`shadow_root_member`, `states_member`, `form_member`,
`labels_member`, `value_members`, `register`).

## Security invariants
- The script that builds `CustomStateSet` captures what it uses before the page runs.
- The names a set holds live in the page heap; the document keeps a copy that goes with its element.
- What `setFormValue` and `setValidity` store belongs to the element and goes with it.

## How to test it
`cargo test -p sillar-webapi --test internals`; `cargo test -p sillar-engine --test custom_states --test form_associated`.

## Key files
`src/lib.rs`, `src/face.rs`, `src/states.js`.
