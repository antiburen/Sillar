# sillar-intl

The data and algorithms behind `Intl` (ECMA-402) that know nothing about the JavaScript engine, so that `sillar-js`
only keeps the `Intl.*` objects.

## Allowed dependencies
`sillar-js-base` (its strings) and `sillar-unicode`. Never the runtime.

## Public interface
- `data`: the CLDR and UCD tables in `data/intl.bin`, read in place.
- `locale`: BCP 47 tags (`Tag`), canonical form and likely subtags.
- `locale_info`: what is usual in a region or language.
- `collator`: comparison of strings (`Collator`).
- `plural`: the plural category of a number.
- `number`: exact decimals, rounding and number formatting (`NumberFormat`).
- `datetime`: date formatting (`DateFormat`); the caller says what the time zones do (`ZoneClock`).
- `list`, `relative`, `names`: lists, relative times and display names.
- `pattern`: CLDR patterns and the parts of a formatted text.
- `segmenter`: grapheme, word and sentence boundaries.

## Security invariants
- No `unsafe`. Reading the data never goes out of bounds: a bad offset gives an empty node.
- Its inputs are strings of pages: none of the algorithms may panic on them.

## How to test
`cargo test -p sillar-intl` (with `SILLAR_UCD_DIR` set, the UCD break tests too).

## Key files
`src/data.rs`, `src/locale.rs`, `src/number.rs`, `src/datetime.rs`, `src/collator.rs`, `src/segmenter.rs`; `tools/gen_intl.py` and
`tools/gen_locale_info.py` generate `data/`.
