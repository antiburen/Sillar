# sillar-image

PNG/APNG, JPEG, GIF, WebP (VP8 and VP8L), BMP and ICO decoders, on-demand animations and a
PNG encoder. Everything to premultiplied RGBA8. AVIF: the HEIF container (`avif.rs`), the YUV to RGB conversion
(`yuv.rs`) and AV1 through `sillar-av1` (8 to 12 bits, any subsampling).

## Allowed dependencies
`sillar-arch` (SIMD), `sillar-codec`, `sillar-av1`, `sillar-vp8`.

## Public interface
`detect`, `read_info`, `decode`, `decode_scaled` (1/2, 1/4, 1/8), `Animation` (with `suspend`/`resume`, to go on later
without keeping the bytes borrowed), `timeline` (the whole frames of a file that may still be arriving, without
decompressing), `Image`, `Limits`, `encode_png`.

## Security invariants
- Declared dimensions are checked against `Limits` before allocating anything.
- A truncated image returns what was decoded up to the cut (`complete == false`), without panicking.
- JPEG: at most 99 scans (each one walks the whole image); with 100 or more decoding fails, as in Chrome.
- AVIF: caps on boxes, items, extents, properties, references, tiles, `av1C` OBUs and ICC (`avif::MAX_*`); item
  data never adds up to more than the file; each image is checked against `Limits` (also for 16-bit planes)
  before decoding it, and the planes the decoder hands back are validated before reading them.

## How to test
`cargo test -p sillar-image` (vectors in `tests/data`, fuzzing with `SILLAR_FUZZ_ITERS`; external AVIF images with their
PNG in `SILLAR_AVIF_IMAGENES`). Not part of the smoke tests: it is covered by `sillar-engine` when loading images.
Performance: `examples/imgtool.rs`.

## Key files
`src/png.rs`, `src/jpeg.rs` (the 8x8 IDCT with AVX2 and SSE4.1 in `src/jpeg_simd.rs`), `src/gif.rs`, `src/webp.rs`, `src/webp_yuv.rs`, `src/vp8l.rs`, `src/anim.rs`, `src/timeline.rs`.
