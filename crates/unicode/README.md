# sillar-unicode

Unicode character properties (general category, identifier start and continue, scripts, binary
properties as `\p{...}` needs them) and normalization (NFC, NFD, NFKC, NFKD). Shared by the JavaScript
engine, `Intl` and whatever else needs the tables without depending on the engine.

## Allowed dependencies
None (only `std`).

## Public interface
The functions of `src/unicode.rs`: `normalize`, `property`, `is_letter`, `is_id_start`,
`is_id_continue` and the category names.

## Security invariants
- Every function accepts any `u32`; code points outside Unicode are unassigned.
- Decomposition is bounded: the tables have no cycles and are at most three levels deep.

## How to test
Through its users: `cargo test -p sillar-js -p sillar-intl`.

## Key files
`src/unicode.rs` and `src/emoji.rs` (`string_property`, the properties of strings of `\p{...}`).
Generated: `src/unicode_data.rs` and `src/emoji_data.rs` (by `tools/gen_emoji.py`, from `emoji-data.txt`
and the CLDR annotations).
