# rsm-webapi-internals

`ElementInternals` for scripts: `shadowRoot` and `CustomStateSet`, whose states the `:state()` selector matches.
`attachInternals` stays in `rsm-webapi-core`, which knows the element of each object; the `rsm-webapi` facade adds
the members here to the class.

## Allowed dependencies
`rsm-dom`, `rsm-js`, `rsm-webapi-core`.

## Public interface
None for embedders: the facade is the only user (`members`, `register`).

## Security invariants
- The script that builds `CustomStateSet` captures what it uses before the page runs.
- The names a set holds live in the page heap; the document keeps a copy that goes with its element.

## How to test it
`cargo test -p rsm-webapi --test internals`; `cargo test -p rsm-engine --test custom_states`.

## Key files
`src/lib.rs`, `src/states.js`.
