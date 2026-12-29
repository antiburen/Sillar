# sillar-sys-jail

Isolation of a Linux process that handles web pages: launching a child in its own namespaces and what that child takes
away from itself before it reads the first hostile input. One of the few crates allowed to use `unsafe` (RULES,
rule 3), separate from `sillar-sys` so that the isolation can be audited on its own. On other systems it is empty.
`sillar-sys` (`sandbox`) is its only user.

## Allowed dependencies
`sillar-sys-ffi` (the raw calls) and nothing else (`pruebas/capas.txt`).

## Public interface
Linux only.
- `launch(Spawn) -> Child`: runs the current executable again in new user, PID, network, IPC, mount, UTS and cgroup
  namespaces, with only the given channel socket (descriptor `CHANNEL_FD`), `/dev/null` as standard streams and only
  the given environment. It returns after the child has isolated itself and the parent has checked it through
  `/proc/<pid>`; with any failure the child is killed and reaped and the error says which layer. All children are
  created by one launcher thread that lives as long as the process. It raises the soft `RLIMIT_NOFILE` of the caller
  to its hard limit.
- `Child`: `pid`, `pidfd`, `wait` (the exit code, or `SIGNALED` plus the signal), `kill`, `set_memory_limit`. Dropping
  it kills and reaps the child.
- `enter_if_marked()`: the child side, to be called from `.init_array`, before `main` and with a single thread. It does
  nothing without the `MARK` variable. With it: empty read-only `tmpfs` as root (`pivot_root`), then `seal`, then it
  waits for the parent to check it. It never returns on failure.
- `status()`, `verify_entered()`: what can be seen of the isolation of the current process.
- `read_meminfo()`: `/proc/meminfo`, through a descriptor opened before isolating.
- `seal(Limits)`: resource limits, no capability in any of the five sets, not dumpable, `no_new_privs`, the
  indirect branch mitigation (Spectre variant 2), MDWE where the kernel has it, Landlock with no rules and the `seccomp` filter, in that order. It reads
  each one back from the kernel and returns `Sealed` (the Landlock ABI, whether there is MDWE, the state of the
  mitigation) or `Error` with the step that failed. After an error the process is half sealed and must end.
- `verify(&Sealed)`: reads back what can be read. Landlock cannot be queried and the filter hides the only probe, so it
  is checked while applying it.
- `landlock_abi()`: the version of the running kernel, before sealing.
- `STACK_MARGIN`, `GROWTH`: what is added to the memory limit of a child, and how much more it can be raised later.
- Feature `pruebas` (tests only, never in a released build): with `SILLAR_SANDBOX_TRACE` set and a pipe or socket as
  standard error, a call outside the list writes its number there instead of killing with `SIGSYS`, and the child keeps
  the parent's standard error.

## Security invariants
- Every `unsafe` block carries `// SAFETY:`. Nothing allocates or takes a lock while sealing, nor between `clone` and
  `execve`.
- Fails closed: there is no reduced mode and no way to turn a layer off.
- Speculative store bypass (Spectre variant 4) is left as the kernel has it. It only lets code read the memory of its
  own process, and every site runs in its own; forcing the mitigation made the JavaScript interpreter 1.3 to 2 times
  slower. Chromium and Firefox leave it off for the same reason.
- `seal` needs a single thread (checked) and, to empty the bounding set, `CAP_SETPCAP`, which a process has right
  after creating its own user namespace.
- The filter is an allow list (`src/seccomp.rs`): what is not in it kills the process. Numbers newer than the last
  reviewed one answer `ENOSYS`. Architecture and the x32 bit are checked first; all 64 bits of each filtered argument
  are compared.
- No `sendmsg` (a child never sends descriptors), no `MSG_OOB` (`sendto` and `recvmsg` take only the flags the channel
  uses), and no `mmap` of shared anonymous memory or with `MAP_GROWSDOWN`: neither counts in `RLIMIT_DATA`.
- Minimum kernel: 5.15 (Landlock ABI 1). Without Landlock or `seccomp` there is no sealed process.
- `RLIMIT_DATA` counts thread stacks in full, used or not. Only whoever launched the process can raise its soft limit
  (`prlimit`), and only up to `Limits::data_ceiling`. It is not a hard cap against hostile code: memory made
  read-only with `mprotect` stops counting. Nothing caps the number of threads.
- An isolated process cannot open any file: what it needs has to be opened before isolating or sent by the parent.
  It cannot write to a regular file either (`RLIMIT_FSIZE` 0).
- The child is PID 1 of its namespace: `abort` ends it with `SIGSEGV`. `SIGSEGV`, `SIGABRT` and `SIGSYS` are crashes.

## How to test
`cargo test -p sillar-sys-jail`, and `cargo test -p sillar-sys` for complete children. On any system, a BPF
interpreter runs the generated filter against the expected list of calls. On Linux each test forks and seals the
child. The tests whose name starts with `userns_`, and those of `sillar-sys` that launch children, need to create a
user namespace: where the system restricts it (Ubuntu 23.10 and later) they fail unless the test binary runs from a
path with an AppArmor profile that allows `userns` (`CARGO_TARGET_<TRIPLE>_RUNNER` can copy it there).

## Key files
`src/launch.rs` (parent side and between `clone` and `execve`), `src/enter.rs` (child side before `main`),
`src/outside.rs` (the check through `/proc`), `src/child.rs`, `src/seccomp.rs` (table and program), `src/seal.rs` (the
layers and their read-back), `src/landlock.rs`, `src/launch_tests.rs`, `src/sealed_tests.rs`, `src/filter_tests.rs`.
