# sillar-mediahost

The browser's side of playback: the players in the media processes (`sillar-mediaproc`), the range downloads of what
they play, the mixing of the tabs' audio, and what is remembered of the GPU's formats. Split out of `sillar-host`
(docs/CRATE-SPLIT.md), which re-exports it as `sillar_host::host::{media, mixer, gpu_memory}`.

## Allowed dependencies
`sillar-sys`, `sillar-url`, `sillar-net`, `sillar-protocol`, `sillar-media`, `sillar-profile`, `sillar-mediaproc` (its startup contract
and `Shm`), `sillar-gpuhost` (video on the GPU), `sillar-host-base` and, on Linux, `sillar-pulse` (`pruebas/capas.txt`). It must not reach the broker,
renderer, engine, web API or JavaScript.

## Public interface
`media` (`MediaHub`, `MediaConfig`, `HubEvent`), `mixer` and `gpu_memory`. On Linux, `sound` (the output through the
sound server) and, with the `pruebas` feature, `private_sound_server` for tests.

## Security invariants
- One media process per renderer and isolation profile; what it says is validated as hostile.
- An opaque response is only decoded if it starts like audio or video (ORB), and documents are never decoded.
- What a renderer can make the browser keep or repeat is bounded (queued operations, restarts).
- On Linux only the browser opens the sound server's socket (it also allows recording); the client only plays. A silent
  or broken server is cut after 5 s and never blocks the caller.

## How to test
`cargo test -p sillar-mediahost` (no processes, except `--test sonido` on Linux, which starts its own `pipewire`); the
whole path through `sillar`: `cargo test -p sillar --test media` (and `mediapanel`, `pictureinpicture`, `hevc`, `vp9`;
on Linux, `linux_media`).

## Key files
`src/media.rs` (players and processes), `src/mediastream.rs` (downloads), `src/mixer.rs`, `src/gpu_memory.rs`,
`src/sound.rs` (Linux).
