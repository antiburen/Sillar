# sillar-sys-ffi

The raw FFI shared by the crates that talk to the operating system, one of the few crates allowed to use `unsafe`
(RULES, rule 3). On Windows: Win32 types and `kernel32` declarations, run-time loading of System32 libraries
(`dll_api!`, `SystemLibrary`) and the minimal COM base (`ComPtr`, `com_call!`, `GUID`). On Linux: the declarations of
what is used from the C library that `std` already links. It is separate so that raw pointers and handles are not part
of the public interface of `sillar-sys`: only crates of the `unsafe` list may depend on it, which `cargo x comprobar`
enforces.

## Allowed dependencies
None (only `std`).

## Public interface
- Windows: `w32`, `k32` (types, constants, `kernel32`/`advapi32`/`bcrypt`/`ntdll` declarations and small helpers),
  `SystemLibrary` and `dll_api!` (a DLL from System32 and its table of functions) and `com` (`ComPtr`, whose
  `from_raw` is `unsafe`, `com_call!`, `GUID`, `hr_check`, `Combase`, objects created from their DLL).
- Linux (`linux`, x86-64 and AArch64): `mmap`, clocks, `getrandom`, priorities, `pidfd`, local time and file system
  queries, with `check`, `random_bytes` and `clock` as small helpers.

- Linux (`linux_jail`): the call numbers, structures and constants that `sillar-sys-jail` uses, and what its tests need
  to fork. With the feature `pruebas` (tests only), `report_trapped_calls`: a `SIGSYS` handler that writes the number of
  the trapped call to standard error.

## Security invariants
- Every `unsafe` block carries `// SAFETY:`.
- No crate outside the list depends on it, and no crate of the list re-exports it.
- What takes ownership of a raw handle stays private to the crate that received it.

## How to test
It has no tests of its own: `cargo test -p sillar-sys`, `-p sillar-sys-capture` and `-p sillar-sys-devices` run it.

## Key files
`src/w32.rs`, `src/k32.rs`, `src/com.rs`, `src/library.rs`, `src/linux.rs`, `src/linux_jail.rs`.
