# sillar-opus

Our own Opus decoder (RFC 6716, with the corrections of RFC 8251): SILK in the specification's exact fixed point with
its resampling to 48 kHz, CELT in floating point, the hybrid modes, redundancy, mode transitions, packet loss
concealment, `OpusHead` and multistream (family 1, up to 8 channels). Used by the media process and, inside the
renderer's sandbox, by `decodeAudioData` and the WebCodecs `AudioDecoder`. There is no encoder yet.

## Allowed dependencies
`sillar-arch`, only for the safe SIMD layer (`sillar_arch::simd`). In tests, `sillar-sys` (the counting allocator).

## Public interface
`OpusDecoder`, `MultiDecoder`, `Head`, `Error`, `parse_packet_ext`, `range` and the size limits
(`MAX_PACKET_SAMPLES`, `MAX_CHANNELS`).

## Security invariants
- `#![forbid(unsafe_code)]`.
- Every packet is hostile: no panics, bounded sizes and no non-finite samples.
- Tables (`src/silk_tables.rs`, `src/celt_tables.rs`): generated from RFC 6716 and its reference implementation,
  with its BSD notice in their header (third-party data, `docs/RULES.md`). All the code is our own.

## How to test
`cargo test -p sillar-opus --release`. Conformance with the 12 official RFC 8251 vectors if their folder is given in
`SILLAR_OPUS_VECTORES`; it prints `SUITE codec-opus vectores N` for `pruebas/minimos.txt`. Performance:
`cargo run --release -p sillar-codecs --example medir_codecs -- <webm> audio`.

## Key files
`src/lib.rs` (packets, modes, multistream), `src/silk.rs`, `src/celt.rs`, `src/range.rs`, `src/fixed.rs`,
`src/simd.rs` (the AVX2 butterflies of the FFT and the comb filter; same samples, bit by bit, with and without AVX2),
`src/tests.rs`, `tests/opus_memoria.rs`.
