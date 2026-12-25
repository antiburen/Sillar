# rsm-vp8

VP8 decoder written from [RFC 6386](https://www.rfc-editor.org/rfc/rfc6386), in safe Rust. For now it decodes key
frames (the ones in lossy WebP): boolean decoder, coefficients, intra prediction, inverse transforms and loop
filter. Output is the Y, U and V planes; colour conversion belongs to the caller.

## Allowed dependencies
None.

## Public interface
`dims`, `decode`, `Decoded`, `Error`.

## Security invariants
- The declared size is checked against `max_pixels` before allocating anything.
- A truncated frame returns the rows decoded up to the cut (`rows`), without panicking.

## How to test
`cargo test -p rsm-image` (lossy WebP vectors). Performance: `crates/image/examples/imgtool.rs`.
