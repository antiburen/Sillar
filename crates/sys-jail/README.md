# sillar-sys-jail

What a Linux process that handles web pages takes away from itself before it reads the first hostile input, one of the
few crates allowed to use `unsafe` (RULES, rule 3). It is separate from `sillar-sys` so that the isolation can be
audited on its own. On other systems it is empty. Nothing calls it yet: launching a child in its own namespaces with an
empty root is the next step.

## Allowed dependencies
`sillar-sys-ffi` (the raw calls) and nothing else (`pruebas/capas.txt`).

## Public interface
Linux only.
- `seal(Limits)`: resource limits, no capability in any of the five sets, not dumpable, `no_new_privs`, speculation
  mitigations, MDWE where the kernel has it, Landlock with no rules and the `seccomp` filter, in that order. It reads
  each one back from the kernel and returns `Sealed` (the Landlock ABI, whether there is MDWE, the state of each
  mitigation) or `Error` with the step that failed. After an error the process is half sealed and must end.
- `verify(&Sealed)`: reads back what can be read. Landlock cannot be queried and the filter hides the only probe, so it
  is checked while applying it.
- `landlock_abi()`: the version of the running kernel, before sealing.

## Security invariants
- Every `unsafe` block carries `// SAFETY:`. Nothing allocates or takes a lock while sealing.
- The caller must have a single thread (checked) and, to empty the bounding set, `CAP_SETPCAP`, which a process has
  right after creating its own user namespace.
- The filter is an allow list (`src/seccomp.rs`): what is not in it kills the process. Numbers newer than the last
  reviewed one answer `ENOSYS`. Architecture and the x32 bit are checked first; all 64 bits of each filtered argument
  are compared.
- Minimum kernel: 5.15 (Landlock ABI 1). Without Landlock or `seccomp` there is no sealed process.
- `RLIMIT_DATA` counts thread stacks in full, used or not. Only whoever launched the process can raise its soft limit
  (`prlimit`), and only up to `Limits::data_ceiling`.

## How to test
`cargo test -p sillar-sys-jail`. On any system, a BPF interpreter runs the generated filter against the expected list of
calls. On Linux each test forks and seals the child. The tests whose name starts with `userns_` also need to create
a user namespace: where the system restricts it (Ubuntu 23.10 and later) they fail unless the test binary runs from a
path with an AppArmor profile that allows `userns`.

## Key files
`src/seccomp.rs` (table and program), `src/seal.rs` (the layers and their read-back), `src/landlock.rs`,
`src/filter_tests.rs`, `src/sealed_tests.rs`.
