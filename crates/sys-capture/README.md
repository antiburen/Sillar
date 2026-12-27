# sillar-sys-capture

The operating system side of camera and microphone capture: own FFI to Media Foundation and WASAPI behind a safe
API. Today it only lists devices and counts arrivals and removals; it does not open any device (no camera or
microphone turns on). Capture itself is not written.

## Allowed dependencies
`sillar-sys` (starting Media Foundation) and `sillar-sys-ffi` (COM and the loading of system libraries).

## Public interface
`enumerate` (`Device`, `Kind`) and `changes`.

## Security invariants
- One of the crates with `unsafe` (RULES, rule 3): every block has its `// SAFETY:` comment.
- Listing never activates a device source.
- What is read is bounded: 32 devices of each kind, 4096 UTF-16 units per string.
- Meant for the capture process and the browser; a renderer does not link it.

## How to test
No tests of its own: they would list the real devices of the machine, which tests do not do. `sillar-capture` and
`sillar-captureproc` are tested with a made-up source.
