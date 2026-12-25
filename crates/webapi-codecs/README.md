# rsm-webapi-codecs

WebCodecs data for scripts, shaped as in Chrome: `VideoFrame`, `AudioData`, `EncodedVideoChunk`,
`EncodedAudioChunk` and `VideoColorSpace`, in windows and dedicated workers, and, in secure contexts, `ImageDecoder`
(still and animated pictures, from a buffer or a stream), `AudioDecoder` (Opus, AAC LC, MP3, Vorbis, FLAC, PCM and
G.711) and, when the embedder decodes video, `VideoDecoder` (H.264, in windows only). A frame comes from a buffer, from
another frame or from an image, and is a source for canvas and WebGL. Pixels that came from a canvas, an image or a
video are read with the same noise as `getImageData`. All the media data a document and its workers keep alive
counts against one memory cap.

Not supported yet: `VideoDecoder` in workers, other video codecs and the encoders. Their names do not exist. Details and differences
with Chrome in `docs/estado/webapi.md`.

## Allowed dependencies
`rsm-codecs`, `rsm-opus`, `rsm-image`, `rsm-js`, `rsm-media` (only to read `avcC`), `rsm-webapi-host`,
`rsm-webapi-core`.

## Public interface
`register` (the core calls it through its hooks, `areas.rs`), `kind`, `export` and `import` (clone and transfer to
workers), `image_of` (the frame as a source for canvas and WebGL), `offloaded` (what another thread decoded),
`released` (an `ImageBitmap` let its pixels go), `codec_event` (what the embedder decoded), `busy` (a video decoder is
open), `hide_if_insecure` and `frames_made` (for tests: what was decoded).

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
- A `VideoDecoder` sends the embedder at most 8 chunks (16 MiB) it has not taken, and gives a frame's slot back only
  once the frame counts against the memory cap: a page that keeps its frames stops its own decoder and nothing else.

## How to test
`cargo test -p rsm-webapi-codecs`, `cargo test -p rsm-webapi --test codecs` (buffers and clone) and
`cargo test -p rsm-engine --test codecs` (canvas, WebGL, workers and origins), `--test image_decoder` and
`--test audio_decoder` and `--test video_decoder` (with a fake decoder; the real one, in `rsmium`'s
`video_decoder` and `video_decoder_hostile`).

## Key files
`src/frame.rs` (`VideoFrame`), `src/image.rs` (`ImageDecoder`), `src/audio_decoder.rs` (`AudioDecoder`),
`src/audio_codec.rs` (its codecs, on the other thread), `src/video_decoder.rs` (`VideoDecoder`), `src/memory.rs` (the cap), `src/color.rs` and `src/layout.rs` (pixel formats).
