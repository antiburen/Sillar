# rsm-engine-media

`<audio>` and `<video>` without the engine's document: the state of each element and its player, audio
outputs, and the layout and drawing of the native controls and of the subtitles. Split out of
`rsm-engine` (`media.rs`, `mediaui.rs`, `cues.rs`, `webaudio.rs`); the engine keeps what needs the
page: scripts, host calls, layout and styles.

## Allowed dependencies
`rsm-compose`, `rsm-css`, `rsm-dom`, `rsm-editing`, `rsm-gfx`, `rsm-layout`, `rsm-media`,
`rsm-strings`, `rsm-text`, `rsm-url`, `rsm-webapi-host`, `rsm-webapi-media`. No engine, network or IPC.

## Public interface
`media` (`Medias`, `Media`, `Order`, `MediaUpdate`), `webaudio` (`Outputs`, `Capture`), `mediaui`
(controls), `cues` (subtitles), the `Canvas` trait that the engine's painter implements, and the host
types `MediaCors`, `MediaPanel` and `PictureInPictureAsk` (re-exported by `rsm_engine::host`).

## Security invariants
- At most 256 elements with state per document and 64 audio outputs; a page cannot grow them.
- A URL is only given to the player if the engine's rule accepts it (`Medias::new`); without a rule,
  none is. `blob:` is left for the engine to resolve.
- Frames are treated as cross-origin until the browser says the response is not opaque.

## How to test
`cargo test -p rsm-engine-media`; behaviour with a page in `rsm-engine` (`tests/media.rs`).

## Key files
`src/media.rs`, `src/media/step.rs`, `src/webaudio.rs`, `src/mediaui.rs`, `src/cues.rs`.
