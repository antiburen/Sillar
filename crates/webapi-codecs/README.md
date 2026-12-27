# sillar-webapi-codecs

WebCodecs data for scripts, shaped as in Chrome: `VideoFrame`, `AudioData`, `EncodedVideoChunk`,
`EncodedAudioChunk` and `VideoColorSpace`, in windows and dedicated workers. A frame comes from a buffer, from
another frame or from an image, and is a source for canvas and WebGL. Pixels that came from a canvas, an image or a
video are read with the same noise as `getImageData`. All the media data a document and its workers keep alive
counts against one memory cap. The decoders that make this data are in `sillar-webapi-decoders`.

Not supported yet: the encoders. Their names do not exist. Details and differences with Chrome in
`docs/estado/webapi.md`.

## Allowed dependencies
`sillar-js`, `sillar-webapi-core`.

## Public interface
For the core, through its hooks (`areas.rs`): `register`, `kind`, `export` and `import` (clone and transfer to
workers), `image_of` (the frame as a source for canvas and WebGL) and `released` (an `ImageBitmap` let its pixels
go). `holding` is how much media data is alive. For `sillar-webapi-decoders`: the modules of the data (`audio`, `chunk`,
`color`, `frame`, `layout`, `memory`) and the shared argument reading of `lib.rs`. When data is closed, the hook
`media_freed` lets a decoder that was waiting for memory go on.

## Security invariants
- The page chooses sizes, offsets and strides: they are checked with arithmetic that cannot overflow, and the
  destination buffer is read again after any script of the page has run.
- Whether a frame may be read is decided when it is made: a source from another origin without CORS never makes one.
- The memory cap counts what is alive, also on its way to a worker; closing the document or the worker frees it.

## How to test
`cargo test -p sillar-webapi --test codecs` (buffers and clone) and
`cargo test -p sillar-engine --test codecs` (canvas, WebGL, workers and origins).

## Key files
`src/frame.rs` (`VideoFrame`), `src/audio.rs` (`AudioData`), `src/memory.rs` (the cap), `src/color.rs` and
`src/layout.rs` (pixel formats), `src/transfer.rs` (clone and transfer).
