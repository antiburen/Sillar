//! Lo que usa `sillar-sys-jail`: numeros de llamada, estructuras y constantes para aislar un proceso,
//! y lo que sus pruebas necesitan para bifurcarse. Las llamadas se hacen con `linux::syscall`.
//!
//! De las cabeceras del nucleo: `asm/unistd_64.h` (x86-64) y `asm-generic/unistd.h` (AArch64),
//! `linux/{seccomp,capability,prctl,sched}.h`, `asm-generic/resource.h` y `linux/landlock.h` (la de
//! Linux 7.0, que trae hasta los ambitos de la ABI 6).

use std::ffi::{c_int, c_long, c_uint};

#[cfg(target_arch = "x86_64")]
mod numbers {
    use std::ffi::c_long;
    pub const SYS_CLOSE: c_long = 3;
    pub const SYS_IOCTL: c_long = 16;
    pub const SYS_CAPGET: c_long = 125;
    pub const SYS_CAPSET: c_long = 126;
    pub const SYS_PRCTL: c_long = 157;
    pub const SYS_OPENAT: c_long = 257;
    pub const SYS_UNSHARE: c_long = 272;
    pub const SYS_PRLIMIT64: c_long = 302;
    pub const SYS_SECCOMP: c_long = 317;
}

#[cfg(target_arch = "aarch64")]
mod numbers {
    use std::ffi::c_long;
    pub const SYS_IOCTL: c_long = 29;
    pub const SYS_OPENAT: c_long = 56;
    pub const SYS_CLOSE: c_long = 57;
    pub const SYS_CAPGET: c_long = 90;
    pub const SYS_CAPSET: c_long = 91;
    pub const SYS_UNSHARE: c_long = 97;
    pub const SYS_PRCTL: c_long = 167;
    pub const SYS_PRLIMIT64: c_long = 261;
    pub const SYS_SECCOMP: c_long = 277;
}

pub use numbers::*;

pub const SYS_LANDLOCK_CREATE_RULESET: c_long = 444;
pub const SYS_LANDLOCK_RESTRICT_SELF: c_long = 446;

pub const PR_GET_DUMPABLE: u64 = 3;
pub const PR_SET_DUMPABLE: u64 = 4;
pub const PR_GET_SECCOMP: u64 = 21;
pub const PR_CAPBSET_READ: u64 = 23;
pub const PR_CAPBSET_DROP: u64 = 24;
pub const PR_SET_NO_NEW_PRIVS: u64 = 38;
pub const PR_GET_NO_NEW_PRIVS: u64 = 39;
pub const PR_CAP_AMBIENT: u64 = 47;
pub const PR_CAP_AMBIENT_IS_SET: u64 = 1;
pub const PR_CAP_AMBIENT_CLEAR_ALL: u64 = 4;
pub const PR_GET_SPECULATION_CTRL: u64 = 52;
pub const PR_SET_SPECULATION_CTRL: u64 = 53;
pub const PR_SPEC_STORE_BYPASS: u64 = 0;
pub const PR_SPEC_INDIRECT_BRANCH: u64 = 1;
pub const PR_SPEC_PRCTL: u64 = 1;
pub const PR_SPEC_DISABLE: u64 = 4;
pub const PR_SPEC_FORCE_DISABLE: u64 = 8;
pub const PR_SET_MDWE: u64 = 65;
pub const PR_GET_MDWE: u64 = 66;
pub const PR_MDWE_REFUSE_EXEC_GAIN: u64 = 1;

pub const SECCOMP_SET_MODE_FILTER: u64 = 1;
pub const SECCOMP_FILTER_FLAG_TSYNC: u64 = 1;
pub const SECCOMP_MODE_FILTER: u64 = 2;

pub const CLONE_THREAD: u64 = 0x0001_0000;

pub const LINUX_CAPABILITY_VERSION_3: u32 = 0x2008_0522;

pub const RLIMIT_FSIZE: u64 = 1;
pub const RLIMIT_DATA: u64 = 2;
pub const RLIMIT_CORE: u64 = 4;
pub const RLIMIT_NOFILE: u64 = 7;
pub const RLIMIT_MEMLOCK: u64 = 8;
pub const RLIMIT_MSGQUEUE: u64 = 12;

pub const LANDLOCK_CREATE_RULESET_VERSION: u64 = 1;

pub const EPERM: i32 = 1;
pub const EBADF: i32 = 9;
pub const EACCES: i32 = 13;
pub const EINVAL: i32 = 22;
pub const ENOTTY: i32 = 25;

/// `struct sock_fprog`: `filter` apunta a `len` instrucciones `struct sock_filter` de 8 bytes.
#[repr(C)]
pub struct sock_fprog {
    pub len: u16,
    pub filter: *const std::ffi::c_void,
}

/// `struct __user_cap_header_struct`; `pid` 0 es el hilo que llama.
#[repr(C)]
pub struct cap_header {
    pub version: u32,
    pub pid: c_int,
}

/// `struct __user_cap_data_struct`; la version 3 usa dos.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct cap_data {
    pub effective: u32,
    pub permitted: u32,
    pub inheritable: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct rlimit64 {
    pub cur: u64,
    pub max: u64,
}

/// `struct landlock_ruleset_attr`: el nucleo lee tantos bytes como se le diga (8 antes de la ABI 4
/// y 16 antes de la 6).
#[repr(C)]
pub struct landlock_ruleset_attr {
    pub handled_access_fs: u64,
    pub handled_access_net: u64,
    pub scoped: u64,
}

unsafe extern "C" {
    pub safe fn getpid() -> c_int;
    /// El hijo de un proceso con varios hilos solo tiene el que llama.
    pub fn fork() -> c_int;
    pub fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    pub safe fn _exit(status: c_int) -> !;
    pub safe fn alarm(seconds: c_uint) -> c_uint;
}
