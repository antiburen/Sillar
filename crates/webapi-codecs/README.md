# rsm-webapi-codecs

WebCodecs data for scripts, shaped as in Chrome: `VideoFrame`, `AudioData`, `EncodedVideoChunk`,
`EncodedAudioChunk` and `VideoColorSpace`, in windows and dedicated workers, and, in secure contexts, `ImageDecoder`
(still and animated pictures, from a buffer or a stream) and `AudioDecoder` (Opus, AAC LC, MP3, Vorbis, FLAC, PCM and
G.711). A frame comes from a buffer, from
another frame or from an image, and is a source for canvas and WebGL. Pixels that came from a canvas, an image or a
video are read with the same noise as `getImageData`. All the media data a document and its workers keep alive
counts against one memory cap.

Not supported yet: the video decoder and the encoders. Their names do not exist. Details and differences
with Chrome in `docs/estado/webapi.md`.

## Allowed dependencies
`rsm-codecs`, `rsm-opus`, `rsm-image`, `rsm-js`, `rsm-webapi-core`.

## Public interface
`register` (the core calls it through its hooks, `areas.rs`), `kind`, `export` and `import` (clone and transfer to
workers), `image_of` (the frame as a source for canvas and WebGL), `offloaded` (what another thread decoded),
`released` (an `ImageBitmap` let its pixels go), `hide_if_insecure` and `frames_made` (for tests: what was decoded).

## Security invariants
- The page chooses sizes, offsets and strides: they are checked with arithmetic that cannot overflow, and the
  destination buffer is read again after any script of the page has run.
- Whether a frame may be read is decided when it is made: a source from another origin without CORS never makes one.
- The memory cap counts what is alive, also on its way to a worker; closing the document or the worker frees it.
- Image bytes are hostile and may never end: `ImageDecoder` takes at most 64 MiB, decodes off the page thread with the
  limits of `rsm-image`, and no borrow of its state is held while a script of the page can run.
- Audio chunks are hostile: the queue of an `AudioDecoder` is bounded in calls and bytes, one chunk cannot decode to
  more than 64 MiB, `reset()`, `close()` and closing the document stop the other thread, and what it did for an
  earlier configuration is thrown away.

## How to test
`cargo test -p rsm-webapi-codecs`, `cargo test -p rsm-webapi --test codecs` (buffers and clone) and
`cargo test -p rsm-engine --test codecs` (canvas, WebGL, workers and origins), `--test image_decoder` and
`--test audio_decoder`.

## Key files
`src/frame.rs` (`VideoFrame`), `src/image.rs` (`ImageDecoder`), `src/audio_decoder.rs` (`AudioDecoder`),
`src/audio_codec.rs` (its codecs, on the other thread), `src/memory.rs` (the cap), `src/color.rs` and `src/layout.rs` (pixel formats).
