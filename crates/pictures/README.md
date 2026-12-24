# rsm-pictures

The images of a page: the bytes received for each URL, their pixels decoded in other threads at the size they are
drawn, animations, and what is kept within budgets once nothing shows them. Split out of `rsm-engine`
(`src/images.rs`, `src/handoff.rs`, docs/CRATE-SPLIT.md), moving code only.

## Allowed dependencies
`rsm-gfx`, `rsm-image`, `rsm-svg`, `rsm-text`. It knows nothing about the DOM, JavaScript or the network: the
engine fetches the bytes, says which keys are still in use and lends its decoding threads (`Spawn`, `Waker`).

## Public interface
`Images` (the store of one document), `Status`, `News` (what `Images::poll` found), `image_key` and
`key_request` (a URL and its CORS mode as one key), `MAX_IMAGES`, `Spawn` and `Waker`.

## Security invariants
- Everything received is hostile: at most `MAX_IMAGES` images per document, bounded bytes per image and per
  document, bounded pixels, and a bounded number of animations at once.
- A response asked without CORS is not handed to whoever asks with it, nor the other way around (`image_key`),
  and the pixels of an opaque one do not count as readable (`origin_clean`).
- A response that asks not to be stored is not kept once nothing uses it.

## How to test
`cargo test -p rsm-pictures`; end to end through `rsm-engine` (`--test images`, `canvas`).

## Key files
`src/lib.rs` (the store), `src/handoff.rs` (a decode the page takes back from another thread).
