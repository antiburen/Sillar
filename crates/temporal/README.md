# sillar-temporal

The logic of `Temporal` (TC39): ISO 8601 / RFC 9557 parsing and formatting, exact 128-bit nanosecond
arithmetic, rounding, durations, time zones given as transition tables, the arithmetic calendars and
the classes and members the script sees. It knows nothing about the engine: `sillar-js` implements the
`Host` trait and installs the members.

## Allowed dependencies
None (only `std`).

## Public interface
- `CLASSES` and `call`: the members of each class and how to run one.
- `Host`, `Slot`, `Val`, `Error`: what the engine provides and what an object holds.
- `Calendar`, `Duration`, `IsoDate`, `Time`, `DateTime`, `TimeZone`, `NamedZone`, and the modules
  `parse`, `units`, `iso`, `num`, `zone`, for `Intl` and tests.

## Supported calendars
`iso8601`, `gregory`, `japanese`, `roc`, `buddhist`, `coptic`, `ethiopic`, `ethioaa`, `indian`,
`islamic-civil`, `islamic-tbla`, `persian` and `hebrew`. `chinese`, `dangi` and `islamic-umalqura`
need astronomical data or tables that are not included: `RangeError`.

## Security invariants
- Every input comes from the page: strings are limited (`parse::MAX_STRING`), years and dates are
  range-checked before any loop, and no calculation walks a span proportional to its values.
- No floating point where the specification asks for exact mathematics; no panics on any input.

## How to test
`cargo test -p sillar-temporal`; the conformance suite is test262 (`test/built-ins/Temporal`,
`test/intl402/Temporal`) through the `test262` example of `sillar-js`.

## Key files
`src/api/` (what the script calls), `src/calendar.rs`, `src/diff.rs`, `src/zone.rs`, `src/parse.rs`.
