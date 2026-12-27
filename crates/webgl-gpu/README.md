# sillar-webgl-gpu

Executor of WebGL commands on Direct3D 11, in the GPU process: one `Server` per context, on the
compositing device.

## Allowed dependencies
`sillar-sys`, `sillar-sys-gpu`, `sillar-webgl`.

## Public interface
`Server` (handles the `sillar_webgl::gl::remote` messages), `Executor` (already decoded commands), `ReadBack`, `Lost`.

## Security invariants
- Every command is decoded and validated again against the GL state in `sillar-webgl`; if it does not pass, the context is
  lost and the reply is `Rejected` (the browser kills the renderer).
- Resources are created zeroed; vertex and index ranges are validated before drawing; Direct3D only through
  `sillar_sys_gpu`.

## How to test
`cargo test -p sillar-webgl-gpu` (pixels on WARP, hostile messages, chunked stream).

## Key files
`src/exec.rs`, `src/server.rs`.
