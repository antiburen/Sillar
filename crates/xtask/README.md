# sillar-xtask

The project's tooling, in Rust and without third-party code: `cargo x <orden>` (alias in `.cargo/config.toml`;
`cargo x ayuda` (help) lists the commands). It is not part of the browser.

## Allowed dependencies
`sillar-update`, `sillar-rehearsal`, `sillar-crypto` and `sillar-sys` for signing updates; `sillar-codec` (and `sillar-crypto`) for the
`.deb` package. `#![forbid(unsafe_code)]`.

## Commands
- `cargo x clave nueva|recuperar|autorizar` (key: new, recover, authorize): the signing keys of the updates. The private key is written encrypted
  (PBKDF2-HMAC-SHA-512 and AES-256-GCM) to a folder outside any git repository; the passphrase is only typed, without echo,
  so it needs a real console (PowerShell, cmd or Windows Terminal; not Git Bash). Creating a root prints its seed for
  the paper copy and refuses to do it if the output is redirected. `recuperar` turns that paper copy back into the
  encrypted file, pointing at the line that was miscopied and checking the public key.
- `cargo x publicacion preparar|firmar|comprobar|renovar|detener` (release: prepare, sign, check, renew, halt): the
  signed manifest, checked with the browser's own `sillar-update`. Nothing is uploaded. See
  `docs/estado/actualizaciones.md`.
- `cargo x ensayo-actualizacion` (update rehearsal): builds the browser with its `ensayo` feature, installs
  version A in a temporary folder, serves B on 127.0.0.1 and walks the whole update and its failure paths.
  Throwaway keys, a fake registry and no visible windows. Windows only.
- `cargo x perfil --salida f`: the profile the published executable is compiled with (`-Cprofile-use`). It runs the
  JavaScript and WebAssembly interpreters, instrumented, on training programs (`pruebas/perfil/pagina.js` and the
  `banco` example of `sillar-wasm`). Needs the `llvm-tools` component of rustup.
- `cargo x deb [--exe f] [--salida d] [--exigir]`: the Debian and Ubuntu package, built from an existing release
  executable with the files of `packaging/linux/` (`ar`, `tar` and PNG written here, gzip from `sillar-codec`). The
  `Depends` line comes from the executable itself; an unknown library or symbol version is an error. Dates come from
  `SOURCE_DATE_EPOCH` (fixed without it), so the same executable gives the same bytes. It refuses an executable that
  carries the home or repository path (build with `--remap-path-prefix`) or the test hooks; `--exigir` also refuses
  one that needs a glibc newer than 2.35.
- `cargo x compositor [--jaula <dir>] [--] <command>`: Linux only. Runs the command with the headless Wayland
  compositor of `sillar-compositor` and its own private folders, so the tests that open a window need no desktop.
  `--jaula` runs it from a copy in that folder, whose AppArmor profile (with `userns,`) everything launched inherits.
- `cargo x comprobar [--sin-formato] [--sin-clippy]` (check; the flags skip formatting and clippy):
  - formatting (the `pruebas/formato-pendiente.txt` list, files still pending formatting, only shrinks) and clippy with `-D warnings`;
  - `unsafe` only in the crates listed in `CRATES_UNSAFE` (`src/confinamiento.rs`: `crates/sys`, `crates/arch`; the workspace lints
    must say `unsafe_code = "forbid"` and every other crate must inherit them, with `#![forbid(unsafe_code)]` in every
    target root and the doc-test attribute in every `lib.rs`; edition 2024 everywhere; FFI only in `sillar-sys`;
    per-crate banned constructs; no proc-macros; no `unsafe` in documentation examples; manifests the TOML reader does
    not fully understand are errors; no versioned linkable binaries, `.rs` hidden by `.gitignore` or symlinks in
    `crates/`; `build.rs` found on disk like Cargo does, only in the crates of `SCRIPTS_DE_COMPILACION` and equal to
    the approved copy; `.cargo/config.toml` exactly the `x` alias; CI workflows without `--cap-lints` or `-A` in
    `RUSTFLAGS`, no `RUSTC`/`RUSTDOC`/wrappers in CI, no `rust-toolchain` file, no `edition` per target; `#[path]` and
    `include*!` only inside their own package; everything the walk skips is walked too; every package Cargo can build is a reviewed member, also according to
    `Cargo.lock`); dependencies only by path (manifests and `Cargo.lock`);
  - layers and allowed dependencies, forbidden edges including indirect ones (`prohibido`), and line budgets
    per crate and per module (`pruebas/capas.txt`),
    with the largest crates and their growth since the previous measurement;
  - public interfaces identical to `api/<crate>.txt`;
  - every third-party data file named in the exceptions of rule 1 appears in `THIRD-PARTY-NOTICES.txt`;
  - private data, protocol tags, licenses, crate sheets and files over 2,000 lines.
- `cargo x arm`: `cargo check --all-targets --target aarch64-unknown-linux-gnu` of the pure crates (those that neither
  are `sillar-sys*` nor depend on one, from the manifests), so that x86-only code does not creep back in. It checks
  compilation only: nothing is linked or run. Needs `rustup target add aarch64-unknown-linux-gnu`.
- `cargo x api`: regenerates `api/<crate>.txt` (an in-house, tolerant parser: `pub` items reachable from
  the root, fields, variants, trait items, `impl`s of exported types, re-exports and exported
  macros, in a normalized format so that reformatting does not change the interface). The listing is the
  Windows one wherever it is generated: what `cfg` leaves out of Windows is not listed. Module aliases
  (`use windows as os`) are resolved; chains of `pub use`, nested globs and `pub mod`s carried by a glob are
  followed when they go through a module split by system (one with a child declared for one system).
- `cargo x probar humo | afectado | completo | estres | nocturno` (test: smoke | affected | full | stress | nightly):
  - `afectado` reads paths or a diff (arguments or standard input) and tests the touched crates and their
    dependents according to the `Cargo.toml` files; `--mostrar` (show) only lists them.
  - `afectado` and `completo` use the in-house runner: test binaries in parallel (`--paralelo N`,
    `SILLAR_PRUEBAS_PARALELO`; by default a quarter of the cores, up to 4), first whatever failed recently,
    then the touched crates and the rest from longest to shortest according to the history; tests that launch
    processes go afterwards, one at a time and alone. `--cargo` uses plain `cargo test`.
  - On Linux, the tests named in `pruebas/linux.txt` are not run (a piece is missing in the port, or the machine
    has no Wayland compositor or unprivileged user namespaces): each one is printed as `OMITIDA`. The runner and
    `humo` apply the list; `--cargo` runs everything. Skips that are only accepted on Linux are listed in
    `pruebas/omitidas-linux.txt`.
  - Whatever fails is rerun alone twice: `FALLA SIEMPRE` (always fails) or `INESTABLE` (flaky) (exit code 1 or 3; a flaky
    test is still a failure). `--repetir N` (repeat) runs everything N times.
  - `--procesos N` (processes): tests that launch processes (detected by `CARGO_BIN_EXE_`, `sandbox::launch`,
    `Command::new` or `.spawn(` in their `tests/`) use N threads and first take a machine slot
    (a locked file in the temporary folder, shared by all working copies; `--ranuras N` (slots), 1 by
    default). Via environment: `SILLAR_PRUEBAS_REPETIR`, `SILLAR_PRUEBAS_PROCESOS`, `SILLAR_PRUEBAS_RANURAS`.
  - `estres`: the `sillar-js` tests, the `sillar-webapi` collector and WebAssembly tests and the random class queries with
    the collector running at every safepoint (`SILLAR_JS_ESTRES=1`); slow (several minutes).
  - `nocturno [--exigir] [--sin-presupuestos] [--sin-estres]` (`--exigir`: enforce; `--sin-presupuestos`: skip budgets;
    `--sin-estres`: skip the stress run, which CI runs as a parallel job): full run, suites, budgets and stress.
- `cargo x historial` (history): trends in the test history (`<CARGO_TARGET_DIR>/sillar-xtask/historial.jsonl`,
  in-house JSON Lines, outside the repository): the slowest tests and those that fail or are flaky. The output of
  each `FALLA SIEMPRE` or `INESTABLE` (last 200 lines of each failed attempt) is kept in `sillar-xtask/fallos/`,
  with the 100 most recent files; the warning line says which one.
- `cargo x tabla [--rapida] [--paralelo N] [--salida f]` (table; `--rapida`: quick subset): the whole table of
  `pruebas/minimos.txt` split into parts that run at once (4 by default), after building everything; a part that
  drops is run again on its own, and only what is below its minimum, flaky or left out is printed. `--rapida` is
  the subset under ten minutes (CSSOM, observers, media, wasm and pdf). Run it before merging a batch.
- `cargo x suites [--solo s] [--salida f] [--exigir]` (`--solo`: only; `--salida`: output file): external suites compared with `pruebas/minimos.txt`.
  Folders: `SILLAR_TEST262_DIR`, `SILLAR_WPT_DIR`, `SILLAR_HTML5LIB_DIR`, `WEBGL_CTS_DIR` (Khronos `sdk/tests`),
  `SILLAR_WASM_SPEC_DIR` (root of `WebAssembly/spec`). `cargo x minimos comparar <resultados>` (minimums: compare results).
- `cargo x presupuestos [--solo binario|ram] [--salida f]` (budgets): builds `sillar` in release with the linker
  map (`/MAP`, only the executable is relinked) and measures its size and what each crate contributes; opens the
  browser in test mode on each page in `pruebas/paginas/` (served on 127.0.0.1) and measures the private
  memory of the browser and its renderers. It compares with `pruebas/presupuestos.txt`: it fails if anything exceeds its budget and
  suggests lowering the budget if there is more than 15 % to spare.
- `cargo x vigilar-pruebas [diff]` (watch tests): whatever weakens tests (RULES, rule 8), including lowering minimums or
  raising budgets. Exits with 1 if it finds anything.
- `cargo x vigilar-alcance [diff] [--declarados lista] [--maximo N]` (watch scope; `--declarados`: the declared file list): whatever goes beyond the scope (rule 10):
  formatting in files listed in `formato-pendiente.txt`, undeclared files, files deleted, emptied, shrunk or
  rewritten, more than N files (60), and changes to `api/` and `pruebas/capas.txt` for review.
- `cargo x formato-pendiente` (pending formatting): removes from the list whatever is already formatted.
- `cargo x codificaciones <carpeta> [--comprobar]` (encodings): generates the `sillar-encoding` data (`src/tables.rs` and
  `data/indices.bin`) from the Encoding Standard's `encodings.json` and `index-*.txt` downloaded into the
  folder; with `--comprobar` it writes nothing and fails if the files in the repository do not match.

## Invariants
- It does not use git: whatever needs a diff receives it on standard input or from a file. Network only on 127.0.0.1.
- It reads the repository once and in parallel; no hand-maintained lists that grow with the code.
- Checks are not relaxed to let the code pass: the code is fixed.

## How to test
`cargo test -p sillar-xtask` (fabricated diffs, maps, reports and JSON, and the repository itself). Smoke: `-p sillar-xtask`.

## Key files
`src/comprobar.rs`, `src/confinamiento.rs`, `src/capas.rs`, `src/api.rs`, `src/vigilar.rs`, `src/alcance.rs`, `src/probar.rs`,
`src/corredor.rs`, `src/historial.rs`, `src/ejecucion.rs`, `src/presupuestos.rs`, `src/suites.rs`,
`src/tabla.rs`, `src/deb.rs`, `src/deb_formatos.rs`, `src/elf.rs`, `src/minimos.rs`, `src/perfil.rs`, `src/grafo.rs`, `src/protocolo.rs`, `src/archivos.rs`, `src/diff.rs`, `src/json.rs`,
`src/toml.rs`.
