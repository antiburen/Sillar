# sillar-sys-devices

The devices of the machine that a page can ask for, one of the few crates allowed to use `unsafe` (RULES, rule 3):
speech synthesis, location, motion and orientation sensors, game pads and passkeys, with in-house FFI to the operating
system behind safe APIs. It is separate from `sillar-sys` so that the isolated processes, which link that crate, do not
carry any of this: only the browser side depends on it.

## Allowed dependencies
`sillar-sys` (audio output, and the window that owns the passkey dialog) and `sillar-sys-ffi` (COM and the loading of
system libraries), and nothing else (`pruebas/capas.txt`). The engine (outside its tests), the renderer and the media,
GPU and capture processes must not reach it, not even indirectly.

## Public interface
Each module has its provider behind a trait, so that tests put a fake one, and a `system()` that answers `None` where
the operating system has no provider (today, everywhere but Windows).
- `speech`: the installed voices (SAPI), synthesized into a stream of ours and played through the audio output of
  `sillar-sys`.
- `location`: the position of the machine (`Windows.Devices.Geolocation`), never from a third party service.
- `sensors`: accelerometer, gyroscope and orientation (`Windows.Devices.Sensors`).
- `gamepad`: the pads of XInput and their rumble.
- `webauthn`: passkeys through the system's `webauthn.dll`, loaded on first use, behind the `Authenticator` trait
  (cancellable; absent DLL means no provider). The window that owns the dialog is named with `Owner::of`.

## Security invariants
- Every `unsafe` block carries `// SAFETY:` and sits behind a safe function: no caller can cause undefined behavior
  with valid Rust arguments.
- Who may ask for a device is not decided here but by the caller (`sillar-devices` and the broker): the origin, the
  `rp.id` and the permission arrive already checked.
- Without an owner window the Windows passkey provider shows nothing and fails.

## How to test
`cargo test -p sillar-sys-devices`: the layouts against the headers of the Windows SDK, and speech with a made-up
voice into a silent output. No test asks for the location, reads a sensor or a pad, or uses an installed voice; the
passkey tests load `webauthn.dll` but never show its dialog.

## Key files
`src/speech/`, `src/webauthn/`, `src/location/`, `src/sensors/`, `src/gamepad/`, `src/winrt.rs` (what the WinRT calls
share: activation, asynchronous operations and events).
