# sillar-mediahost

The browser's side of playback: the players in the media processes (`sillar-mediaproc`), the range downloads of what
they play, the mixing of the tabs' audio, and what is remembered of the GPU's formats. Split out of `sillar-host`
(docs/CRATE-SPLIT.md), which re-exports it as `sillar_host::host::{media, mixer, gpu_memory}`.

## Allowed dependencies
`sillar-sys`, `sillar-url`, `sillar-net`, `sillar-protocol`, `sillar-media`, `sillar-profile`, `sillar-mediaproc` (its startup contract
and `Shm`), `sillar-gpuhost` (video on the GPU), `sillar-host-base` (`pruebas/capas.txt`). It must not reach the broker,
renderer, engine, web API or JavaScript.

## Public interface
`media` (`MediaHub`, `MediaConfig`, `HubEvent`), `mixer` and `gpu_memory`.

## Security invariants
- One media process per renderer and isolation profile; what it says is validated as hostile.
- An opaque response is only decoded if it starts like audio or video (ORB), and documents are never decoded.
- What a renderer can make the browser keep or repeat is bounded (queued operations, restarts).

## How to test
`cargo test -p sillar-mediahost` (no processes); the whole path through `sillar`: `cargo test -p sillar --test media`
(and `mediapanel`, `pictureinpicture`, `hevc`, `vp9`).

## Key files
`src/media.rs` (players and processes), `src/mediastream.rs` (downloads), `src/mixer.rs`, `src/gpu_memory.rs`.
