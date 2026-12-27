# sillar-webapi-webgl

WebGL 1 and 2 for scripts: contexts, GL objects, extensions and their validation against the GL state in `sillar-webgl`; commands go to the embedder through `WebGlBackend`. Split out of `sillar-webapi` (docs/CRATE-SPLIT.md): the core
(`sillar-webapi-core`) calls it through its hooks (`areas.rs`) and the `sillar-webapi` facade registers and
re-exports it.

## Allowed dependencies
`sillar-dom`, `sillar-js`, `sillar-webgl`, `sillar-webapi-host`, `sillar-webapi-core`.

## Public interface
None for embedders: whatever is marked `#[doc(hidden)]` is internal to sillar-webapi.

## Security invariants
- Its state lives in `ObjData::Area` with the area's own types: an object from another area, of another type or a
  plain object gives the same error as always (`crates/webapi/tests/areas.rs`).
- Every command is validated here before being sent; the renderer does not touch the GPU. Limited fingerprinting
  surface (generic parameters, `readPixels` perturbation).

## How to test
Through the facade: `cargo test -p sillar-webapi` (`tests/webgl.rs`, `tests/webgl2.rs`, `tests/webgl_scenes.rs`) and the Khronos suites (`webgl-khronos`, `webgl2-khronos`).

## Key files
`src/webgl.rs`, `src/webgl/` (`methods`, `v2`, `exts`, `upload`, `params`).
