# rsm-webapi-codecs

WebCodecs data for scripts, shaped as in Chrome: `VideoFrame`, `AudioData`, `EncodedVideoChunk`,
`EncodedAudioChunk` and `VideoColorSpace`, in windows and dedicated workers. A frame comes from a buffer, from
another frame or from an image, and is a source for canvas and WebGL. Pixels that came from a canvas, an image or a
video are read with the same noise as `getImageData`. All the media data a document and its workers keep alive
counts against one memory cap.

Not supported yet: `ImageDecoder`, the decoders and the encoders. Their names do not exist. Details and differences
with Chrome in `docs/estado/webapi.md`.

## Allowed dependencies
`rsm-js`, `rsm-webapi-core`.

## Public interface
`register` (the core calls it through its hooks, `areas.rs`), `kind`, `export` and `import` (clone and transfer to
workers), `image_of` (the frame as a source for canvas and WebGL).

## Security invariants
- The page chooses sizes, offsets and strides: they are checked with arithmetic that cannot overflow, and the
  destination buffer is read again after any script of the page has run.
- Whether a frame may be read is decided when it is made: a source from another origin without CORS never makes one.
- The memory cap counts what is alive, also on its way to a worker; closing the document or the worker frees it.

## How to test
`cargo test -p rsm-webapi-codecs`, `cargo test -p rsm-webapi --test codecs` (buffers and clone) and
`cargo test -p rsm-engine --test codecs` (canvas, WebGL, workers and origins).

## Key files
`src/frame.rs` (`VideoFrame`), `src/memory.rs` (the cap), `src/color.rs` and `src/layout.rs` (pixel formats).
