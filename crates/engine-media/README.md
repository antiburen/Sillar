# sillar-engine-media

`<audio>` and `<video>` without the engine's document: the state of each element and its player, audio
outputs, and the layout and drawing of the native controls and of the subtitles. Split out of
`sillar-engine` (`media.rs`, `mediaui.rs`, `cues.rs`, `webaudio.rs`); the engine keeps what needs the
page: scripts, host calls, layout and styles.

## Allowed dependencies
`sillar-compose`, `sillar-css`, `sillar-dom`, `sillar-editing`, `sillar-gfx`, `sillar-layout`, `sillar-media`,
`sillar-strings`, `sillar-text`, `sillar-url`, `sillar-webapi-host`, `sillar-webapi-media`. No engine, network or IPC.

## Public interface
`media` (`Medias`, `Media`, `Order`, `MediaUpdate`), `webaudio` (`Outputs`, `Capture`), `mediaui`
(controls), `cues` (subtitles), the `Canvas` trait that the engine's painter implements, and the host
types `MediaCors`, `MediaPanel` and `PictureInPictureAsk` (re-exported by `sillar_engine::host`).

## Security invariants
- At most 256 elements with state per document and 64 audio outputs; a page cannot grow them.
- A URL is only given to the player if the engine's rule accepts it (`Medias::new`); without a rule,
  none is. `blob:` is left for the engine to resolve.
- Frames are treated as cross-origin until the browser says the response is not opaque.

## How to test
`cargo test -p sillar-engine-media`; behaviour with a page in `sillar-engine` (`tests/media.rs`).

## Key files
`src/media.rs`, `src/media/step.rs`, `src/webaudio.rs`, `src/mediaui.rs`, `src/cues.rs`.
