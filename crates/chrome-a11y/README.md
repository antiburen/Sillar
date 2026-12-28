# sillar-chrome-a11y

What a screen reader sees of the browser's own interface. It builds the tree from what the browser says it painted
(zones, texts and groups), sends the changes to the system (`sillar-sys-a11y` on Windows) and queues what the reader
asks for. It knows nothing about tabs or pages: it gets plain data and a target of the caller's choice.

## Allowed dependencies
`sillar-a11y`, `sillar-strings`, `sillar-sys`; on Windows also `sillar-sys-a11y`.

## Public interface
- `Reader<T>`: `attach` / `detached`, `listening`, `just_asked`, `tick` (stops after `IDLE_MS` without questions),
  `show`, `focus_moved`, `take`, `target`, `say`, `invoked`; `dump`, `ask` and `ask_line` for tests.
- `Seen<T>` (`Open`, `Close`, `Zone`, `Text`) and `Look`, with `Control` for buttons that only carry an icon. A
  `Look::id` names what a zone stands for: a node keeps its meaning when rows move, and is gone when its row is.
- `reveal`: the scroll that brings a zone into view, if any. `follow`: where the keyboard focus goes after repainting.
- `click` and `replace`: the events that stand for a press and for writing a value.

## Security invariants
- A password has no place for its value (`Look::password` takes a length).
- A request is only a request: it names a node and the caller does it with the same events, checks and delays as the
  mouse and the keyboard, or refuses. The queue, the nodes and the strings are capped (a value to write, at
  `MAX_SET_VALUE`).
- Nothing is built and no system object exists until something asks.

## How to test
`cargo test -p sillar-chrome-a11y`; with the whole browser, `cargo test -p sillar --test reader`. Measurements:
`cargo run --release -p sillar-chrome-a11y --example medir`.
