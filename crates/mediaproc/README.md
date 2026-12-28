# sillar-mediaproc

The browser's media process: it runs the system decoders (Media Foundation) on hostile data
in an isolated process; it receives the bytes over IPC and returns metadata, NV12 video frames and audio in
shared memory. Split out of `sillar` (`src/media/`, docs/CRATE-SPLIT.md); `sillar` re-exports it
as `sillar::media` and starts it from `main_entry`.

It also runs the standalone decoders behind WebCodecs' `VideoDecoder` (H.264 only, `src/codec.rs`): the browser sends
compressed chunks already split, and each picture comes back in an NV12 slot of shared memory that the browser creates.
Each decoder has its own thread and stops only itself while it has no free slot.

On Linux there are no system decoders: the same process, in the renderer's jail without any relaxation, demultiplexes
with `sillar_media::file` and decodes only with in-house code (`src/own.rs`); there are no standalone decoders.

## Allowed dependencies
`sillar-sys`, `sillar-media`, `sillar-protocol` and the in-house decoders (`sillar-codecs`, `sillar-opus`,
`sillar-vp8`). It must not reach, even indirectly, the network, the broker, the profile,
the renderer, the engine, the web API or JavaScript (`prohibido sillar-mediaproc` in `pruebas/capas.txt`).

## Public interface
`media` (used by `sillar`): `child_entry`, the startup contract (`ARG_*`, `ENV_*`, `channel_limits`) and `Shm`.

## Security invariants
- It runs with the renderer sandbox plus the bare minimum Media Foundation needs (`sillar_sys::sandbox::media_config`);
  it knows no URLs, cookies or page. If a malicious file brings it down, the page just gets an error.
- Bytes go through a bounded cache; messages from the browser are validated.
- Standalone decoders are bounded: 32 per process, 16 MiB per chunk, 64 MiB of chunks waiting, 2 to 4 slots of at
  most 7680x4320 pixels, and the same 10 s watchdog as the players.

## How to test
Through `sillar`: `cargo test -p sillar --test media` (and `hevc`, `processes`); the `wpt-engine` suite
(`media-elements`, `media-source`). The standalone decoders, with the real system decoder and hand-written H.264
streams: `cargo test -p sillar-mediaproc codec`.

## Key files
`src/codec.rs`, `src/own.rs` (Linux), `src/media/mod.rs`, `src/media/player.rs`, `src/media/mse.rs`, `src/media/remote.rs`, `src/media/cache.rs`.
