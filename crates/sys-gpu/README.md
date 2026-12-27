# sillar-sys-gpu

Direct3D 11, DXGI and DirectComposition behind a safe API, one of the few crates allowed to use `unsafe` (RULES,
rule 3). It is separate from `sillar-sys` so that the renderer, the engine and the rest of what never touches the GPU do
not link it, and so that the graphics code can be audited on its own. See `docs/GPU.md`.

On Linux there is no GPU yet: the same interface compiles, creating a device or compiling a shader answers
"unsupported", and the types that come out of a device have no values.

## Allowed dependencies
`sillar-sys` (windows, shared memory, Media Foundation decoders) and `sillar-sys-ffi` (COM, `kernel32`, loading system
libraries).

## Public interface
- `Device`, `Texture`, `SharedTexture`, `Program`, `compile`, `receive_shared_handle`.
- `gl`: what WebGL needs on top of the same device.
- `Compositor`, `Presenter`, `SurfaceProducer`, `SurfaceView`: composition and presentation.
- `HwDecoder` (HEVC and VP9 by DXVA) and, for the Media Foundation decoders of `sillar-sys`, `DemuxerGpu`,
  `VideoDecoderGpu` and `VideoFrameGpu`.
- `refuse_library_load`: keeps overlay DLLs out of the GPU process.

## Security invariants
- Every `unsafe` block carries `// SAFETY:`.
- No network, files, processes or registry in `src/` (`cargo x comprobar` checks it).
- Shader sources, sizes and handles from other processes are checked before they reach Direct3D.

## How to test
`cargo test -p sillar-sys-gpu` (those that need a real GPU are skipped, saying so). The tests in `tests/` are Windows
only; on Linux there is one that checks that nothing is offered.

## Key files
`src/lib.rs` and `src/gl.rs` (common types), `src/windows.rs` with `src/d3d.rs`, `src/gl/windows.rs`, `src/compose.rs`,
`src/present.rs`, `src/vdec.rs`, `src/video.rs`, `src/refuse.rs`; `src/linux.rs` and `src/gl/linux.rs`.
