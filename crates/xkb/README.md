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
  `set_compose` gives it the table for dead keys and Compose; AltGr counts as Control+Alt, as on Windows
  (`Stroke::altgr_control` is the Control that goes before it). A dead key that does not combine with what follows
  is written before it, as Windows and GTK 3 do (GTK 4 drops both).
- `Compose::parse`, `Compose::load` (the user's file or the one of the locale; the caller reads the files).
- `Sym::to_char`.

## What it does not do
Actions, indicators and geometry are skipped. A keysym name that is not in the table is an opaque symbol: it
takes its level and writes nothing. With Caps Lock and AltGr together, a few exotic letters differ from
`libxkbcommon`. Compose lines that ask for modifiers are skipped, and two names of one character (the legacy
one and the Unicode one) are the same key in a sequence. `keyCode` of punctuation follows Windows for the
Spanish, Latin American, German and French layouts; for the others it is that of the position.

## Security invariants
- `#![forbid(unsafe_code)]`. The map is foreign data: at most 1 MiB, with caps on keys, types, levels, groups,
  interpretations and virtual modifiers; what is skipped is skipped without recursion.
- Compose files: 4 MiB a file, 8 MiB in all, 32 includes, 5 deep, 16 keys a sequence, 256 bytes a result,
  131072 nodes. A line that is not understood is skipped.

## How to test
`cargo test -p sillar-xkb`: a small two-group map written by hand, the limits and thousands of mutated maps and
Compose tables.

## Key files
`src/parse.rs`, `src/keymap.rs` (types, interpretations, virtual modifiers), `src/keyboard.rs`,
`src/compose.rs`, `src/keysym.rs`, `src/vk.rs`.
