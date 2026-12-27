# sillar-gpuhost

The browser's side of the GPU process (`sillar-gpuproc`): launching and watching it, windows composited on it, the
video it decodes, the orders of WebGL contexts, and the frame pacing. Split out of `sillar-host`
(docs/CRATE-SPLIT.md), which re-exports it as `sillar_host::host::gpu`. The WebGL contexts of the pages stay in
`sillar-host` (`src/graphics/webgl.rs`).

## Allowed dependencies
`sillar-sys`, `sillar-sys-gpu`, `sillar-protocol`, `sillar-gpuproc` (its startup contract), `sillar-webgl` (the reply of a lost context),
`sillar-host-base` (`pruebas/capas.txt`). It must not reach the network, broker, profile, renderer or engine.

## Public interface
`gpu` (`GpuHost`, `GpuWindow`, `GpuConfig`, `GpuStatus`, `GlSink`, `VideoSink`) and `vsync` (`Vsync`).

## Security invariants
- What the GPU process says is validated as hostile: an answer nobody asked for, or out of order, is a violation.
- A process that stops answering or dies is given up, and after repeated crashes the GPU is not used again.
- The test hooks (`pruebas`) only exist with that feature; the normal binary does not include them.

## How to test
`cargo test -p sillar-gpuhost` (no processes: blocklist, order tables, losses); the whole path through `sillar`:
`cargo test -p sillar --test gpu` (and `webgl`, `hevc`, `vp9`).

## Key files
`src/gpu.rs`, `src/vsync.rs`.
