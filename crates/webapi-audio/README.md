# sillar-webapi-audio

Web Audio for the scripts of a window: `AudioContext`, `OfflineAudioContext`, the nodes, `AudioParam`,
`AudioBuffer` and `decodeAudioData`, shaped like Chrome's.

- `src/audio.js`: the interfaces, their checks, the context states, the promises and the events. It is evaluated on
  the first use of any of its global names.
- `src/audio.rs`: the primitives that `audio.js` uses (one `sillar-webaudio` graph per context, its clock, the output
  through `Host::audio_*`, WAV decoding and trusted events).
- `src/live.rs`: realtime contexts. One audio thread per renderer process computes them; each context keeps a graph
  for the scripts (answers at once, never rendered) and the one that sounds, which receives each call as it is made
  and applies it before the next quantum. `currentTime` is the next frame to render, so it advances while a task runs,
  as in Chrome.
- `src/decode.rs`: `decodeAudioData` of compressed audio in steps, with the decoders of `sillar-codecs` and `sillar-opus` and the
  demuxers of `sillar-media`.

The core (`sillar-webapi-core`) installs it through its hook `areas::Areas::audio_install`; the `sillar-webapi` facade
registers it. Status and what is pending: `docs/estado/webaudio.md`.
