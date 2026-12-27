# sillar-vp8

VP8 decoder written from [RFC 6386](https://www.rfc-editor.org/rfc/rfc6386), in safe Rust: single key frames (the
ones in lossy WebP) and video streams, with inter frames, golden and alternate references and hidden frames. Output
is the Y, U and V planes; colour conversion belongs to the caller. An empty packet shows nothing new, so the
previous picture stays.

## Allowed dependencies
None (`sillar-sys` in tests, for MD5).

## Public interface
`dims`, `decode` (one key frame), `Decoder` (a video stream), `Picture`, `Error`.

## Security invariants
- The declared size is checked against `max_pixels` before allocating anything, and a video key frame also has to
  carry enough bytes for the modes of that many macroblocks.
- Partitions that run past the data are an error in video; a truncated still returns the rows decoded up to the cut
  (`rows`), without panicking.
- Motion vectors may point anywhere: outside the picture the edge repeats. Every frame buffer is wholly written before
  it is read, and a key frame of another size drops the old references before reserving.

## Key files
`src/lib.rs` (interface and references), `src/decode.rs` (macroblocks), `src/header.rs`, `src/modes.rs`,
`src/coeffs.rs`, `src/intra.rs`, `src/mc.rs`, `src/filter.rs`, `src/tables.rs`. The `*_simd.rs` files are the same
kernels with SSE (through `sillar_arch::simd`); the scalar code stays as the reference and the tests compare both.

## How to test
`cargo test -p sillar-vp8` (hostile input; the official vectors if `SILLAR_VP8_VECTORES` is set) and
`cargo test -p sillar-image` (lossy WebP). Performance: `examples/vp8bench.rs` (video, on an IVF file) and
`crates/image/examples/imgtool.rs` (WebP).
