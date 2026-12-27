# sillar-webapi-decoders

The WebCodecs decoders for scripts, shaped as in Chrome, on the data of `sillar-webapi-codecs`: `ImageDecoder` (still and
animated pictures, from a buffer or a stream) and `AudioDecoder` (Opus, AAC LC, MP3, Vorbis, FLAC, PCM and G.711) in
secure contexts and, when the embedder decodes video, `VideoDecoder` (H.264, in windows and dedicated workers).

Not supported yet: other video codecs. Details and differences with Chrome in `docs/estado/webapi.md`.

## Allowed dependencies
`sillar-codecs`, `sillar-opus`, `sillar-image`, `sillar-js`, `sillar-media` (only to read `avcC`), `sillar-webapi-codecs`,
`sillar-webapi-host`, `sillar-webapi-core`.

## Public interface
For the core: `register` and `hide_if_insecure`, `offloaded` (what another thread decoded), `codec_event` (what the
embedder decoded), `busy` (a video decoder is open), `wake` (media memory was freed) and `frames_made` (for tests: what
was decoded).

## Security invariants
- Image bytes are hostile and may never end: `ImageDecoder` takes at most 64 MiB, decodes off the page thread with the
  limits of `sillar-image`, and no borrow of its state is held while a script of the page can run.
- Audio chunks are hostile: the queue of an `AudioDecoder` is bounded in calls and bytes, one chunk cannot decode to
  more than 64 MiB, `reset()`, `close()` and closing the document stop the other thread, and what it did for an
  earlier configuration is thrown away.
- A `VideoDecoder` sends the embedder at most 8 chunks (16 MiB) it has not taken, and gives a frame's slot back only
  once the frame counts against the memory cap: a page that keeps its frames stops its own decoder and nothing else.

## How to test
`cargo test -p sillar-webapi-decoders`, `cargo test -p sillar-webapi --test codecs` and
`cargo test -p sillar-engine --test image_decoder`, `--test audio_decoder` and `--test video_decoder` (with a fake
decoder; the real one, in `sillar`'s `video_decoder` and `video_decoder_hostile`).

## Key files
`src/image.rs` (`ImageDecoder`), `src/audio_decoder.rs` (`AudioDecoder`), `src/audio_codec.rs` (its codecs, on the
other thread), `src/video_decoder.rs` (`VideoDecoder`).
