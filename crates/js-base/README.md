# sillar-js-base

Base of the JavaScript engine: the 8-byte value (NaN-boxing without `unsafe`) with its identifiers and
property keys, Latin-1/UTF-16 strings, number-to-text conversion (`Number.prototype.toString`,
`toFixed`, `toExponential`...), `Date` calendar arithmetic and `Date.parse` and big integers for
`BigInt`. The Unicode tables live in `sillar-unicode`. Split out of `sillar-js`
(docs/CRATE-SPLIT.md); embedders keep using `sillar-js`.

## Allowed dependencies
None (only `std`).

## Public interface
- `value::Value`, re-exported as `sillar_js::Value`.
- The rest is internal to sillar-js (`#[doc(hidden)]`): heap identifiers, `PropKey`, `Str`,
  `Big`, `numconv`, `date` and the `ids!` macro.

## Security invariants
- A `Value` is a checked index, not a pointer: a stale or forged one does not compromise
  memory; at worst it refers to another object.
- `BigInt` conversions and arithmetic are bounded (`MAX_LIMBS`); never a panic caused by
  page input.

## How to test
`cargo test -p sillar-js-base`; the integration tests and test262 remain in `sillar-js`.

## Key files
`src/value.rs`, `src/strings.rs`, `src/numconv.rs`, `src/date.rs`, `src/bigint.rs`.
