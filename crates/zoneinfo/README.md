# sillar-zoneinfo

Civil time and time zone files (TZif, RFC 8536, and POSIX `TZ` rules), in safe Rust. The data is the one the
system has installed; none is carried here.

## Allowed dependencies
None. Used by `sillar-sys`: `CivilTime` on every system, the rest on Linux.

## Public interface
- `CivilTime` (`from_ms`, `to_ms`), `days_from_civil`, `MS_PER_DAY`.
- `parse` (a TZif file), `posix` (a `TZ` rule), `utc`; `Zone::at`, `Zone::transitions`.
- Only on Unix: `build` gathers the zone folder in one block, `Image` reads it from an inherited descriptor;
  `read_bounded`, `valid_name`.

## Security invariants
- `#![forbid(unsafe_code)]`. A block of at most 16 MiB with a header of 256 KiB, 2048 zones and 1 MiB a file;
  names cannot leave the folder. A broken file or block gives no zone; it never panics.
