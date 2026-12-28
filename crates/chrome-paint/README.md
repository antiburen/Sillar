# sillar-chrome-paint

Drawing primitives of the browser's own interface over `sillar-gfx`: text in the system font, icons, colors, the text
field and the display list builder that records the clickable zones (and, when a screen reader is listening, what was
painted). It knows nothing about tabs, pages or the profile.

## Allowed dependencies
`sillar-chrome-a11y`, `sillar-gfx`, `sillar-text`.

## Public interface
- `Painter<H>`: rectangles, text, icons and hit zones of the caller's type; `see`, `describe`, `close`, `say_text` and
  `unseen` for what a screen reader is told.
- `Fonts`, `Icon`, `theme::Theme` and `edit::TextEdit`.

## Security invariants
- What `unseen` paints is not told to the screen reader (a password shown in clear).

## How to test
`cargo test -p sillar-chrome-paint`.
