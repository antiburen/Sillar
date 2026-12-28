# sillar-sys

Operating system calls, one of the few crates allowed to use `unsafe` (RULES, rule 3; CPU instructions live in
`sillar-arch`): in-house FFI to the operating system behind safe APIs. On Windows: windows, IPC and shared memory,
processes and sandbox, TLS (Schannel), CNG (hashes and randomness), DPAPI, Media Foundation and WASAPI.

## Windows and Linux
A module that has something of each system is split: `module.rs` holds the interface and what is common, without
`cfg` other than the choice of implementation, and `module/windows.rs` and `module/linux.rs` hold the rest (`memory`,
`wait`, `process`, `system`, `time`, `net`, `scratch`, `links`, `tls`, `media`, `power`, `terminal`, `window`; `alloc` needs no
system of its own). What Linux
does not have yet returns an "unsupported" error (in `tls`, connecting and checking a chain fail: there is no system TLS
there). `random` works on both; `crypto` follows the split above (`system_crypto()` is `None` on Linux,
and `crypto/linux.rs` keeps the few calls other crates still make, which fail). `secret` exists only on Linux: the
files of a secret that only its user may read, and locked memory for it. `ipc` works on both (on Linux, a
`socketpair` and sealed `memfd` regions). `sandbox` on Linux is `sandbox_linux.rs` over `sillar-sys-jail`: `launch` runs
the same executable again in its own namespaces and the child isolates itself before `main` (an `.init_array` entry that
does nothing without the mark); there is no GPU process. `sound` (Linux only) finds the sound server's socket and cookie
and opens it, for the browser; the protocol is `sillar-pulse`. On Linux there is no system media, power request or window yet:
nothing opens and the types that would stand for them have no values, except `media::Packet`, which is only bytes and
times for our own decoders.

## Allowed dependencies
`sillar-sys-ffi` (Win32 types, `kernel32`, COM and the loading of system libraries; the C library on Linux) and, on
Linux, `sillar-sys-jail` (the isolation of a child), and nothing else.

## Public interface
- `window`: windows with a custom frame, events and system dialogs.
- `ipc`: channels with framed messages and shared-memory sections.
- `process` and `sandbox`: launching renderers and media processes with a restricted token, AppContainer and
  minimal capabilities. Every process is launched through `sandbox::launch` (clippy forbids `Command::new`).
- `tls`, `crypto`: TLS connections, and CNG behind the `SystemCrypto` trait (hashes, key derivation, ECDSA, ECDH, RSA;
  MD5 only for checking conformance vectors) plus DPAPI; callers go through `sillar-crypto`. Certificate validation is
  never disabled.
- `random`, `memory::wipe`: system randomness and wiping of secrets.
- `secret` (Linux): `private_dir`, `create_private` and `read_private` (0700/0600, no links, owner and permissions
  checked), and `Locked`, memory left out of core dumps, empty in forked children and wiped on drop.
- `terminal::read_secret`: a line typed at the console without echo (the passphrase of a signing key); it refuses
  redirected input.
- `system::write_atomic`, `system::replace_file`: files that are rewritten whole, on disk before they
  return. `system::private` and `create_private_dir_all` make what is created readable by its user only (0600, 0700;
  on Windows the folder's permissions are inherited).
- `links`: opening and changing a path that was checked without a link put there afterwards taking it elsewhere
  (`openat2` without links on Linux, kernel 5.6 or later; the plain calls on Windows).
- `net`: TCP keepalive and cutting a socket from another thread. `scratch`: temporary files that vanish when closed.
- `media`: decoding through Media Foundation and audio output through WASAPI.
- `system`, `time`: system information and clocks.
- `memory`: `Region`, bytes that can grow without moving (a reserved region of addresses committed as it
  grows). Unshared WebAssembly memories live in one, through `sillar-shmem`'s `LinearBytes`.
- `alloc`: an allocator that counts live memory and its peak, to measure in test binaries what something really

  takes.


In Linux, `ipc` also has the socket through which a second launch hands its address and activation token to the
running browser (`EventLoop::listen`, `send_to_loop`), and with the `pruebas` feature `ipc::stream`, the stream
sockets with descriptors that the test compositor (`sillar-compositor`) is served on.

## Security invariants
- Every `unsafe` block carries `// SAFETY:` and sits behind a safe function: no caller
  can cause undefined behavior with valid Rust arguments.
- No in-house cryptography (RULES, rule 2).
- Handles that cross into another process are duplicated with minimal access rights.
- On Linux, descriptors travel only from the browser to its children: the browser reads without a control buffer, so
  the kernel installs none that a child sends. What a message carries is a token, never a descriptor number. Every
  shared region is sealed against resizing; a read-only share is an `O_RDONLY` descriptor of a `0400` file (its owner
  can still change the mode, which the sandbox has to forbid) and a frozen one is also sealed against writing.

## How to test
`cargo test -p sillar-sys` (sandbox, media and audio on the real system; nothing is audible: audio goes to a
null sink). Not directly in the smoke level: it is covered by `sillar --test processes`. On Linux,
`tests/ipc_hostil.rs` runs the channel and the shared memory against a lying or dying peer (this same binary), and
`tests/sandbox_linux.rs` (x86-64) launches real children and probes them from inside and outside; where the system
restricts user namespaces (Ubuntu 23.10 and later) it needs a binary path with an AppArmor profile that allows
`userns` (see `crates/sys-jail/README.md`).

## Key files
`src/sandbox.rs`, `src/sandbox_linux.rs`, `src/process.rs` and `src/process/`, `src/ipc/`, `src/tls.rs`, `src/media/`, `src/window/`, `src/display.rs` (on Linux, the thin layer over `sillar_desktop::window`, which has the
window code), `src/w32/`
(window declarations; the rest are in `sillar-sys-ffi`).
