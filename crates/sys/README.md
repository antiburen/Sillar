# sillar-sys

Operating system calls, one of the few crates allowed to use `unsafe` (RULES, rule 3; CPU instructions live in
`sillar-arch`): in-house FFI to the operating system behind safe APIs. On Windows: windows, IPC and shared memory,
processes and sandbox, TLS (Schannel), CNG (hashes and randomness), DPAPI, Media Foundation and WASAPI.

## Windows and Linux
A module that has something of each system is split: `module.rs` holds the interface and what is common, without
`cfg` other than the choice of implementation, and `module/windows.rs` and `module/linux.rs` hold the rest (`memory`,
`wait`, `process`, `system`, `time`; `alloc` needs no system of its own). What Linux does not have yet returns an
"unsupported" error. `crypto` (only randomness) and `sandbox` (nothing passes as isolated) have a Linux substitute in
`crypto_linux.rs` and `sandbox_linux.rs`; `ipc`, `media`, `net`, `power`, `scratch`, `tls` and `window` only exist on
Windows for now.

## Allowed dependencies
`sillar-sys-ffi` (Win32 types, `kernel32`, COM and the loading of system libraries; the C library on Linux), and
nothing else.

## Public interface
- `window`: windows with a custom frame, events and system dialogs.
- `ipc`: channels with framed messages and shared-memory sections.
- `process` and `sandbox`: launching renderers and media processes with a restricted token, AppContainer and
  minimal capabilities. Every process is launched through `sandbox::launch` (clippy forbids `Command::new`).
- `tls`, `crypto`: TLS connections and CNG primitives (MD5 only for checking conformance vectors);
  certificate validation is never disabled.
- `media`: decoding through Media Foundation and audio output through WASAPI.
- `webauthn`: passkeys through the system's `webauthn.dll`, loaded on first use, behind the `Authenticator` trait
  (cancellable; absent DLL means no provider). The window that owns the dialog comes from `window`
  (`passkey_owner`).
- `system`, `time`: system information and clocks.
- `memory`: `Region`, bytes that can grow without moving (a reserved region of addresses committed as it
  grows). Unshared WebAssembly memories live in one, through `sillar-shmem`'s `LinearBytes`.
- `alloc`: an allocator that counts live memory and its peak, to measure in test binaries what something really

  takes.


## Security invariants
- Every `unsafe` block carries `// SAFETY:` and sits behind a safe function: no caller
  can cause undefined behavior with valid Rust arguments.
- No in-house cryptography (RULES, rule 2).
- Handles that cross into another process are duplicated with minimal access rights.

## How to test
`cargo test -p sillar-sys` (sandbox, media and audio on the real system; nothing is audible: audio goes to a
null sink). Not directly in the smoke level: it is covered by `sillar --test processes`.

## Key files
`src/sandbox.rs`, `src/process.rs` and `src/process/`, `src/ipc/`, `src/tls.rs`, `src/media/`, `src/window/`, `src/w32/`
(window declarations; the rest are in `sillar-sys-ffi`).
