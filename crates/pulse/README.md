# sillar-pulse

The PulseAudio native protocol in safe Rust, **playback only**, and without I/O: the caller feeds it the bytes that
arrive from the server and sends what `Client::output` hands back. PulseAudio and `pipewire-pulse` speak it.

Written from the protocol's published notes (`PROTOCOL`) and its command numbers (`native-common.h`); no code of
either project.

## Allowed dependencies
None. Used by `sillar-mediahost` (Linux only), which owns the socket (from `sillar-sys`) and the threads.

## Public interface
- `Client`: authentication and client name, playback streams (`create`, `write`, `cork`, `flush`, `drain`,
  `delete`), timing requests. `Event`: what the server told.
- `Request`: every command this client can send. There is none for recording, uploading samples, loading modules
  or changing anything of the server or of other clients.

## Security invariants
- `#![forbid(unsafe_code)]`.
- **Never records**: the socket also allows recording the microphone, so the commands are a closed list and a test
  checks every byte sent against it. Sample data arriving from the server (only record streams receive it) is a
  protocol violation that ends the connection.
- The server is only half trusted: a packet over 64 KiB, a field that does not fit or a wrong tag is an error;
  half packets wait; no panic; what is kept per connection and per stream has a cap.

## How to test
`cargo test -p sillar-pulse`: a hand-written server side, limits, half and mutated packets. Against a real server:
`cargo test -p sillar-mediahost --test sonido` (Linux, its own private `pipewire`).

## Key files
`src/lib.rs` (client), `src/wire.rs` (packets and typed fields).
