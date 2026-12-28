# sillar-question-guard

When the answer to a question of the interface (a permission, several downloads, a dialog of a page) counts:
only if the question was already in sight, so that a double click, or a click or key meant for something
else, never answers what has not been read. No I/O.

## Allowed dependencies
`sillar-protocol` (the page and request identifiers).

## Public interface
`QuestionGuard` (what is painted, what was under the button when it went down), `Question`, `ARM_DELAY` and
`Clock` (the clock of those delays, which the test script stops and moves).

## Security invariants
- `#![forbid(unsafe_code)]`.
- A held key never answers, and each question starts its delay over.

## How to test
`cargo test -p sillar-question-guard`.

## Key files
`src/lib.rs`.
