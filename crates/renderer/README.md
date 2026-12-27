# sillar-renderer

The browser's renderer process, sandboxed: one process per site with the engines of its pages
(`sillar-engine`), the compositor that rasterizes and presents to the shared surface, the fonts and the
provisional text engine. Also the identity it reads from the environment at startup (`identity`) and the
`Shm` wrapper for shared memory (`media`). Split out of `sillar` (`src/renderer/`, docs/CRATE-SPLIT.md);
`sillar` re-exports it as `sillar::renderer` and starts it from `main_entry`.

## Allowed dependencies
`sillar-sys`, `sillar-url`, `sillar-image`, `sillar-text`, `sillar-gfx`, `sillar-protocol`, `sillar-engine`, `sillar-media`,
`sillar-webapi`, `sillar-webgl`, `sillar-pdf`, `sillar-strings`. It must not reach, even indirectly, the network, the
broker, the profile or the media and GPU processes (`prohibido sillar-renderer` in `pruebas/capas.txt`).

## Public interface
`renderer` (`child_main`, `engine::PageEngine`, `webgl::ENV_NO_WEBGL2`...), `identity` (`ClientHints`,
`ENV_*`, `apply_in_renderer`) and `media::Shm`, all for `sillar`.

## Security invariants
- It verifies its isolation before anything else (`child_main`); it only talks to the browser over IPC.
- The identity is only read from the environment set by the browser; nothing on the page changes it.
- `media::Shm` is a copy of the one in `sillar-mediaproc` (to avoid depending on that crate); the
  `shm_del_renderer_igual_que_el_de_medios` test in `sillar` checks that both behave the same.
- The test hooks (`pruebas`) only exist with that feature, which only the `sillar` tests
  enable; the normal binary does not include them.

## How to test
`cargo test -p sillar-renderer` (unit tests for `compositor`, `page`, `provisional`, `pdf_view`...). The whole process, through
`sillar`: `cargo test -p sillar` (`processes`, `frames`, `webgl`, `identity`...).

## Key files
`src/renderer/mod.rs`, `src/renderer/page.rs`, `src/renderer/compositor.rs`, `src/renderer/engine.rs`,
`src/renderer/webgl.rs`, `src/pdf_view.rs` (visor de PDF: sustituye al motor de paginas cuando
la respuesta es un PDF; pinta con `sillar-pdf`, sin JavaScript), `src/identity.rs`, `src/media.rs`.
