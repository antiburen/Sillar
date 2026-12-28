# sillar-arch

CPU instructions behind safe APIs: cache prefetch hints, SIMD and cipher kernels. One of the few crates allowed to use `unsafe`
(RULES, rule 3), and only for CPU instructions: nothing from the operating system (that is `sillar-sys`), so it
works the same on Windows and Linux.

## Allowed dependencies
None, not even `std` (`#![no_std]`). Layer 0: any crate may depend on it.

## Public interface
- `prefetch_read(slice, index)`: asks the CPU to bring the cache line holding `slice[index]` into every cache
  level. A hint: it changes nothing observable, never panics and does nothing when `index` is out of range.
  `prefetcht0` on x86_64 (SSE is baseline, no detection). aarch64 (`prfm`) is pending: `core::arch::aarch64::_prefetch`
  is still unstable and the toolchain has no aarch64 target installed to build and test `asm!`; until then it is
  a no-op there, as on every other architecture. Measure before using it in a hot loop.
- `aes`, `ghash`, `sha` (x86_64): 128-bit cipher kernels for `sillar-crypto`, each behind its token. `aes`: `cifrar`,
  `descifrar`, `invertir` (decryption round keys) and `ctr32` (GCM counter mode, any length); the key schedule is the
  caller's. `ghash`: `preparar` (table of `H^1..H^8`) and `acumular` (8 blocks per reduction). `sha`: `sha256` and `sha1`
  compression over whole blocks. No secret-dependent branches or indices; nothing here wipes memory (keys and tables
  belong to the caller).
- `simd`: the only way to x86_64 intrinsics. `Ssse3`/`Sse41`/`Avx2`/`AesNi`/`Pclmulqdq`/`ShaNi` witness tokens that only exist after
  detecting the CPU (`src/cpu.rs`: `CPUID` and `XGETBV` from `core::arch`, with the same rules as
  `std::arch::is_x86_feature_detected!`, OS support for AVX state included; `tests/deteccion.rs` compares both), the
  `simd_fn!` macro (body in safe code) and loads and stores from references (`load128`, `store256`...,
  `chunk`/`chunk_mut` to take them from a slice without panicking).
  On other architectures the module only has `Ssse3`/`Sse41`/`Avx2` as types without values (`detect()` is `None`) and a
  `simd_fn!` that drops the body, so callers compile unchanged and take their portable path. No loads, stores or `chunk`
  there: code that uses them outside a `simd_fn!` body goes behind `cfg(target_arch = "x86_64")`.
  NEON is not written. Where it would pay off first, by what runs per pixel or per sample: VP9 motion compensation and
  inverse transforms (`sillar-codecs`, `dsp/mc.rs`, `dsp/txfm_x8.rs`), VP9 and VP8 loop filters (`dsp/lf16.rs`,
  `dsp/kernels.rs`, `vp8/filter_simd.rs`), VP8 prediction (`vp8/mc_simd.rs`), PNG and JPEG (`sillar-image`), then the
  audio transforms (`opus`, `vorbis`). It would be a `Neon` token in an `aarch64` `simd` module here.

## Security invariants
- `#![no_std]` with no `extern crate` at all: no file system, network, processes or environment. No FFI, no `#[path]`, no `include` of any kind (checked by `cargo x comprobar`).
- `#![deny(unsafe_op_in_unsafe_fn)]`, and clippy denies `undocumented_unsafe_blocks` and `missing_safety_doc`:
  every `unsafe` block carries `// SAFETY:` and sits behind a safe function, so no caller can cause undefined
  behavior with valid Rust arguments.
- `simd`: an accelerated function can only be called with the witness token for its feature; the `unsafe` of
  the call lives in the macro, inside this crate. A token cannot be built outside `detect()`. Each arm of
  `simd_fn!` fixes the token and its feature together; there are no exported helper macros that take a feature.
- Loads and stores only take references to arrays of exactly the register size (sealed traits).
- No operating system calls, no FFI, no exported or placed symbols, no executable memory (that will be
  `sillar-jit-mem`); `cargo x comprobar` bans those constructs here (`CRATES_UNSAFE`, `crates/xtask/src/confinamiento.rs`).
- Every change gets a security review.

## How to test
`cargo test -p sillar-arch` (prefetch never panics and changes nothing; SIMD kernels and tokens on this CPU; the cipher
kernels against each standard written out in the test; the SHA round scheduling also with a Rust model of each SHA
instruction, because it runs against the real ones only on a CPU that has them; doc
tests check that `unsafe` in a `simd_fn!` body, forging a token, an unknown token and the old helper macros with
any feature do not compile). Callers' tests (the VP9
kernels in `sillar-codecs`) compare every SIMD path against the scalar one.

## Key files
`src/prefetch.rs`, `src/simd.rs`, `src/cpu.rs`, `src/aes.rs`, `src/ghash.rs`, `src/sha.rs`.
