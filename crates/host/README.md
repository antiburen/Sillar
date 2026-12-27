# sillar-host

The browser's broker: it orchestrates the renderers (one per site) and the media and GPU processes, acts as
network broker (cookies, CORS, policies), and manages frames, ports, sockets, fonts, WebGL,
storage and the browser-side IndexedDB (`idb`). Split out of `sillar` (`src/host/`, `src/idb.rs`,
`src/inbox.rs`; docs/CRATE-SPLIT.md); `sillar` re-exports it as `sillar::host`, `sillar::idb` and
`sillar::inbox`.

## Allowed dependencies
`sillar-sys`, `sillar-sys-devices` (the passkey provider), `sillar-url`, `sillar-net`, `sillar-protocol`, `sillar-media`, `sillar-idb`, `sillar-gfx`, `sillar-text`,
`sillar-webgl`, `sillar-webapi` (only `validate_message` and the IndexedDB extractor and injector), `sillar-strings`,
`sillar-profile`, `sillar-host-base`, and the browser's side of the GPU and of playback (`sillar-gpuhost`,
`sillar-mediahost`). It must not reach, not even indirectly, the renderer or the page engine (`prohibido sillar-host` in
`pruebas/capas.txt`).

## Public interface
`host` (the browser's `Host` and its types), `idb` (`IdbHub`) and `inbox`, for `sillar`.

## Security invariants
- Everything that comes from a renderer is validated before use (messages, URLs, permissions); a
  disallowed message shuts down the renderer (`GoneReason::Killed`).
- The network is only reached from the broker; renderers ask and the broker decides (origin, cookies, CORS).
- The test hooks (`pruebas`) only exist with that feature, which only `sillar`'s tests
  enable; the normal binary does not include them.

## How to test
`cargo test -p sillar-host`; the whole broker, through `sillar`: `cargo test -p sillar` (`frames`, `processes`,
`idb`, `media`, `gpu`, `webgl`...).

## Key files
`src/host/mod.rs` (processes and pages), `src/frames.rs` (frames, ports, storage access),
`src/network/` (network broker, sockets, scripts), `src/graphics/webgl.rs` (WebGL of the pages),
`src/embed.rs`, `src/idb.rs`. The public modules keep their usual paths (`host::gpu`, `host::media`,
`host::broker`...): the GPU and playback ones come from `sillar-gpuhost` and `sillar-mediahost`, and `inbox` from
`sillar-host-base`.
