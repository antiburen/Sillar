# rsm-formvalue

The values of numeric and date and time form fields, as HTML defines them: parsing and formatting,
`min`, `max` and `step` (constraint validation and `stepUp`/`stepDown`), and how each language
writes dates and times. It is the single place for these rules: the engine's forms (`rsm-editing`)
and the script API (`rsm-webapi-core`) both use it.

## Allowed dependencies
`rsm-strings` (validation messages).

## Public interface
`Kind`, `MomentType`, `number`, `format`, `sanitize`, `Limits`, `range_message`, the calendar
functions, `Style` with `Part` and `Piece`, and `autofill` (`Role`, `FormKind`, `Submitted`, `FieldInfo`,
`classify`, `submitted`): the role of each field of a form and what was submitted.

## Security invariants
- All input is hostile: years are bounded (`MAX_YEAR`), parsing never panics and allocates no more
  than the length of its input.

## How to test
`cargo test -p rsm-formvalue`.

## Key files
`src/lib.rs` (values and limits), `src/style.rs` (languages), `src/autofill.rs` (autofill heuristics).
