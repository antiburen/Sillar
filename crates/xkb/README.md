# sillar-xkb

Keyboard maps in the XKB text format (the one a Wayland compositor sends), read in safe Rust, without
`libxkbcommon`.

## Allowed dependencies
None. Used by `sillar-sys` (Linux only).

## Public interface
- `Keymap::parse`, `lookup(code, modifiers, group)` (symbol and consumed modifiers), `base`, `repeats`,
  `modmap`, `alt`, `logo`.
- `Keyboard`: `set_keymap`, `set_modifiers`, `set_repeat`, `key` (a `Stroke`: web `keyCode`, scan code,
  modifiers and text), `deadline`/`repeat` (the clock is given by the caller), `release_all`.
- `Sym::to_char`.

## What it does not do
Dead keys and Compose are not composed. Actions, indicators and geometry are skipped. A keysym name that is not
in the table (among others, Armenian and Sinhala) is an opaque symbol: it takes its level and writes nothing.
With Caps Lock and AltGr together, a few exotic letters differ from `libxkbcommon`.

## Security invariants
- `#![forbid(unsafe_code)]`. The map is foreign data: at most 1 MiB, with caps on keys, types, levels, groups,
  interpretations and virtual modifiers; what is skipped is skipped without recursion.

## How to test
`cargo test -p sillar-xkb`: a small two-group map written by hand, the limits and thousands of mutated maps.

## Key files
`src/parse.rs`, `src/keymap.rs` (types, interpretations, virtual modifiers), `src/keyboard.rs`,
`src/keysym.rs`, `src/vk.rs`.
