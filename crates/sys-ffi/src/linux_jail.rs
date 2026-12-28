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
    pub const SYS_READ: c_long = 0;
    pub const SYS_WRITE: c_long = 1;
    pub const SYS_CLOSE: c_long = 3;
    pub const SYS_RT_SIGACTION: c_long = 13;
    pub const SYS_RT_SIGPROCMASK: c_long = 14;
    pub const SYS_IOCTL: c_long = 16;
    pub const SYS_CLONE: c_long = 56;
    pub const SYS_EXECVE: c_long = 59;
    pub const SYS_FCNTL: c_long = 72;
    pub const SYS_CHDIR: c_long = 80;
    pub const SYS_CAPGET: c_long = 125;
    pub const SYS_CAPSET: c_long = 126;
    pub const SYS_PIVOT_ROOT: c_long = 155;
    pub const SYS_PRCTL: c_long = 157;
    pub const SYS_MOUNT: c_long = 165;
    pub const SYS_UMOUNT2: c_long = 166;
    pub const SYS_EXIT_GROUP: c_long = 231;
    pub const SYS_OPENAT: c_long = 257;
    pub const SYS_UNSHARE: c_long = 272;
    pub const SYS_DUP3: c_long = 292;
    pub const SYS_PRLIMIT64: c_long = 302;
    pub const SYS_SECCOMP: c_long = 317;
}

#[cfg(target_arch = "aarch64")]
mod numbers {
    use std::ffi::c_long;
    pub const SYS_DUP3: c_long = 24;
    pub const SYS_FCNTL: c_long = 25;
    pub const SYS_IOCTL: c_long = 29;
    pub const SYS_UMOUNT2: c_long = 39;
    pub const SYS_MOUNT: c_long = 40;
    pub const SYS_PIVOT_ROOT: c_long = 41;
    pub const SYS_CHDIR: c_long = 49;
    pub const SYS_OPENAT: c_long = 56;
    pub const SYS_CLOSE: c_long = 57;
    pub const SYS_READ: c_long = 63;
    pub const SYS_WRITE: c_long = 64;
    pub const SYS_EXIT_GROUP: c_long = 94;
    pub const SYS_CAPGET: c_long = 90;
    pub const SYS_CAPSET: c_long = 91;
    pub const SYS_UNSHARE: c_long = 97;
    pub const SYS_RT_SIGACTION: c_long = 134;
    pub const SYS_RT_SIGPROCMASK: c_long = 135;
    pub const SYS_PRCTL: c_long = 167;
    pub const SYS_CLONE: c_long = 220;
    pub const SYS_EXECVE: c_long = 221;
    pub const SYS_PRLIMIT64: c_long = 261;
    pub const SYS_SECCOMP: c_long = 277;
}

pub use numbers::*;

pub const SYS_LANDLOCK_CREATE_RULESET: c_long = 444;
pub const SYS_LANDLOCK_RESTRICT_SELF: c_long = 446;
pub const SYS_CLOSE_RANGE: c_long = 436;
pub const SYS_WAITID: c_long = if cfg!(target_arch = "aarch64") { 95 } else { 247 };

/// Espacios de nombres de `clone`, y `CLONE_PIDFD`: el `pidfd` sale por el tercer argumento.
pub const CLONE_PIDFD: u64 = 0x0000_1000;
pub const CLONE_NEWNS: u64 = 0x0002_0000;
pub const CLONE_NEWCGROUP: u64 = 0x0200_0000;
pub const CLONE_NEWUTS: u64 = 0x0400_0000;
pub const CLONE_NEWIPC: u64 = 0x0800_0000;
pub const CLONE_NEWUSER: u64 = 0x1000_0000;
pub const CLONE_NEWPID: u64 = 0x2000_0000;
pub const CLONE_NEWNET: u64 = 0x4000_0000;
pub const SIGCHLD: u64 = 17;

pub const MS_RDONLY: u64 = 1;
pub const MS_NOSUID: u64 = 2;
pub const MS_NODEV: u64 = 4;
pub const MS_NOEXEC: u64 = 8;
pub const MS_REMOUNT: u64 = 32;
pub const MS_BIND: u64 = 4096;
pub const MS_REC: u64 = 16384;
pub const MS_PRIVATE: u64 = 1 << 18;
pub const MNT_DETACH: u64 = 2;

pub const AT_FDCWD: u64 = -100i64 as u64;
pub const O_RDONLY: u64 = 0;
pub const O_WRONLY: u64 = 1;
pub const O_CLOEXEC: u64 = 0o2000000;
pub const F_SETFD: u64 = 2;
pub const F_DUPFD_CLOEXEC: u64 = 1030;
pub const FD_CLOEXEC: u64 = 1;
pub const SIG_SETMASK: u64 = 2;
pub const SIGBUS: u64 = 7;
pub const SIGSEGV: u64 = 11;
pub const SIG_DFL: usize = 0;
pub const SIG_IGN: usize = 1;
pub const SA_NOCLDWAIT: u64 = 2;

pub const PR_SET_PDEATHSIG: u64 = 1;
pub const PR_GET_PDEATHSIG: u64 = 2;
pub const PR_CAP_AMBIENT_RAISE: u64 = 2;
pub const CAP_SETPCAP: u64 = 8;
pub const CAP_SYS_ADMIN: u64 = 21;

/// `waitid` sobre un `pidfd`.
pub const P_PIDFD: u64 = 3;
pub const WNOHANG: u64 = 1;
pub const WEXITED: u64 = 4;
pub const CLD_EXITED: i32 = 1;
pub const ECHILD: i32 = 10;

/// De `siginfo_t` (128 bytes) se leen `si_code` y, de un hijo, `si_status`.
#[repr(C, align(8))]
pub struct siginfo {
    pub si_signo: c_int,
    pub si_errno: c_int,
    pub si_code: c_int,
    pub pad: c_int,
    pub si_pid: c_int,
    pub si_uid: c_uint,
    pub si_status: c_int,
    pub rest: [c_int; 25],
}

/// Solo con `pruebas`: pone un manejador de `SIGSYS` que escribe en la salida de errores el numero
/// de la llamada que el filtro ha parado y acaba el proceso con el codigo 159. Error: `errno`.
#[cfg(feature = "pruebas")]
pub fn report_trapped_calls() -> Result<(), i32> {
    trace::install()
}

#[cfg(feature = "pruebas")]
mod trace {
    use std::ffi::{c_int, c_void};

    /// `siginfo_t` de una senal de `seccomp`, hasta el numero de la llamada.
    #[repr(C)]
    struct SigsysInfo {
        head: [c_int; 4],
        call_addr: *const c_void,
        syscall: c_int,
    }

    /// `struct sigaction` de glibc.
    #[repr(C)]
    struct SigAction {
        handler: usize,
        mask: [u64; 16],
        flags: c_int,
        restorer: usize,
    }

    const SIGSYS: c_int = 31;
    const SA_SIGINFO: c_int = 4;

    unsafe extern "C" {
        fn sigaction(signal: c_int, new: *const SigAction, old: *mut SigAction) -> c_int;
        fn write(fd: c_int, buf: *const c_void, len: usize) -> isize;
    }

    extern "C" fn trapped(_: c_int, info: *const SigsysInfo, _: *const c_void) {
        // SAFETY: con `SA_SIGINFO` el nucleo pasa un `siginfo_t` valido.
        let mut n = unsafe { (*info).syscall } as u32;
        let mut text = *b"seccomp: llamada fuera de la lista: 0000\n";
        for digit in text.iter_mut().rev().skip(1).take(4) {
            *digit = b'0' + (n % 10) as u8;
            n /= 10;
        }
        // SAFETY: `text` vive durante la llamada; no se reserva memoria.
        unsafe { write(2, text.as_ptr().cast(), text.len()) };
        super::_exit(159)
    }

    pub(super) fn install() -> Result<(), i32> {
        let action = SigAction { handler: trapped as *const () as usize, mask: [0; 16], flags: SA_SIGINFO, restorer: 0 };
        // SAFETY: `action` es legible y el manejador tiene la forma que pide `SA_SIGINFO`.
        if unsafe { sigaction(SIGSYS, &action, std::ptr::null_mut()) } != 0 {
            return Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
        }
        Ok(())
    }
}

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
pub const RLIMIT_NPROC: u64 = 6;
pub const RLIMIT_NOFILE: u64 = 7;
pub const RLIMIT_MEMLOCK: u64 = 8;
pub const RLIMIT_MSGQUEUE: u64 = 12;

pub const LANDLOCK_CREATE_RULESET_VERSION: u64 = 1;

pub const EPERM: i32 = 1;
pub const EBADF: i32 = 9;
pub const EACCES: i32 = 13;
pub const EINVAL: i32 = 22;
pub const ENOTTY: i32 = 25;

/// `struct sigaction` del nucleo (no la de la biblioteca de C): x86-64 y AArch64 la tienen igual. La
/// mascara que la sigue son 8 bytes.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct kernel_sigaction {
    pub handler: usize,
    pub flags: u64,
    pub restorer: usize,
    pub mask: u64,
}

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
    pub safe fn getuid() -> u32;
    pub safe fn getgid() -> u32;
    pub fn getenv(name: *const std::ffi::c_char) -> *const std::ffi::c_char;
    /// El hijo de un proceso con varios hilos solo tiene el que llama.
    pub fn fork() -> c_int;
    pub fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
    pub safe fn _exit(status: c_int) -> !;
    pub safe fn alarm(seconds: c_uint) -> c_uint;
}
