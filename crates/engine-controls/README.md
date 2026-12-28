# sillar-engine-controls

The native form controls of a page: their natural size, the laid out text of the text fields and how
they are painted, date and time fields included. Split out of `sillar-engine` (`controls.rs`,
`moments.rs`); it does not know the engine's view: the engine lends what is read from it (`View`)
and where it is recorded (`Painter`).

## Allowed dependencies
`sillar-compose`, `sillar-css`, `sillar-dom`, `sillar-editing`, `sillar-engine-paint`, `sillar-gfx`,
`sillar-layout`, `sillar-strings`, `sillar-text`. No engine, scripts, network or IPC.

## Public interface
Sizes (`natural_size`, `content_size`, `broken_size`, `raised_line_height`), field text (`field`,
`Field`, `FieldTexts`, `scroll_extent`), painting (`paint_box`, `paint_content`, `paint_broken`,
`paint_meter`, `paint_scrollbars`), scrollbars (`bars`, `Bar`), carets (`edit_caret`,
`field_caret`) and what a press falls on (`on_field_bar`, `part_at`).

## Security invariants
- It only reads the view: whatever changes it (scrolling a field) stays in the engine.
- The value of a password field is shaped and painted as dots.

## How to test
`cargo test -p sillar-engine-controls`; controls in pages are tested in `sillar-engine`.

## Key files
`src/lib.rs`, `src/controls.rs`, `src/moments.rs`.
