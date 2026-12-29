//! Llamadas a la libc de Linux que ya enlaza `std`, con los tipos y constantes que usan. Solo
//! x86-64 y AArch64, que comparten los numeros y la disposicion de lo de aqui.

use std::ffi::{c_char, c_int, c_long, c_uint, c_void};
use std::io;
use std::time::Duration;

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("sin comprobar en esta arquitectura: las constantes y estructuras pueden ser otras");

pub const PROT_NONE: c_int = 0;
pub const PROT_READ: c_int = 1;
pub const PROT_WRITE: c_int = 2;
pub const MAP_PRIVATE: c_int = 0x02;
pub const MAP_ANONYMOUS: c_int = 0x20;
pub const MAP_FAILED: *mut c_void = usize::MAX as *mut c_void;
/// `madvise`: fuera de los volcados de memoria.
pub const MADV_DONTDUMP: c_int = 16;
/// `madvise`: un hijo de `fork` o `clone` la ve a cero.
pub const MADV_WIPEONFORK: c_int = 18;
/// `open`: un enlace simbolico al final de la ruta falla (no es el mismo numero en las dos arquitecturas).
#[cfg(target_arch = "x86_64")]
pub const O_NOFOLLOW: c_int = 0o400000;
#[cfg(target_arch = "aarch64")]
pub const O_NOFOLLOW: c_int = 0o100000;

pub const CLOCK_MONOTONIC: c_int = 1;
pub const CLOCK_PROCESS_CPUTIME_ID: c_int = 2;
pub const CLOCK_THREAD_CPUTIME_ID: c_int = 3;

pub const SYS_PIDFD_SEND_SIGNAL: c_long = 424;
pub const SYS_PIDFD_OPEN: c_long = 434;
pub const SIGKILL: c_int = 9;
pub const ESRCH: i32 = 3;
pub const EINTR: i32 = 4;
/// Para `fcntl`: los permisos sobre un archivo abierto y la senal con la que se avisa de que se rompen.
pub const F_SETSIG: c_int = 10;
pub const F_SETLEASE: c_int = 1024;
pub const F_WRLCK: c_int = 1;
pub const SIGURG: c_int = 23;
pub const POLLIN: i16 = 1;
pub const POLLOUT: i16 = 4;
pub const MSG_CTRUNC: c_int = 0x8;
pub const MSG_DONTWAIT: c_int = 0x40;
pub const MSG_NOSIGNAL: c_int = 0x4000;
pub const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
pub const SOL_SOCKET: c_int = 1;
pub const SCM_RIGHTS: c_int = 1;
pub const MAP_SHARED: c_int = 0x01;
pub const MFD_CLOEXEC: c_uint = 0x1;
pub const MFD_ALLOW_SEALING: c_uint = 0x2;
pub const MFD_NOEXEC_SEAL: c_uint = 0x8;
pub const F_GETFL: c_int = 3;
pub const F_SETFL: c_int = 4;
pub const F_ADD_SEALS: c_int = 1033;
pub const F_GET_SEALS: c_int = 1034;
pub const F_SEAL_SEAL: c_int = 0x1;
pub const F_SEAL_SHRINK: c_int = 0x2;
pub const F_SEAL_GROW: c_int = 0x4;
pub const F_SEAL_WRITE: c_int = 0x8;
pub const EINVAL: i32 = 22;
pub const PRIO_PROCESS: c_int = 0;
pub const ENOTSUP: i32 = 95;
/// Crear el atributo; si ya estaba, falla.
pub const XATTR_CREATE: c_int = 1;

pub const SO_KEEPALIVE: c_int = 9;
pub const IPPROTO_TCP: c_int = 6;
pub const TCP_KEEPIDLE: c_int = 4;
pub const TCP_KEEPINTVL: c_int = 5;
pub const TCP_KEEPCNT: c_int = 6;
pub const ETIMEDOUT: i32 = 110;

pub const SYS_OPENAT2: c_long = 437;
pub const AT_FDCWD: c_int = -100;
pub const O_RDONLY: u64 = 0;
pub const O_NONBLOCK: u64 = 0o4000;
pub const O_CLOEXEC: u64 = 0o2000000;
pub const O_PATH: u64 = 0o10000000;
pub const RESOLVE_NO_MAGICLINKS: u64 = 0x02;
pub const RESOLVE_NO_SYMLINKS: u64 = 0x04;

/// `struct open_how` de `openat2`.
#[repr(C)]
pub struct open_how {
    pub flags: u64,
    pub mode: u64,
    pub resolve: u64,
}
pub const SCHED_IDLE: c_int = 5;
pub const SCHED_RESET_ON_FORK: c_int = 0x4000_0000;
pub const SC_CLK_TCK: c_int = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct timespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

#[repr(C)]
pub struct pollfd {
    pub fd: c_int,
    pub events: i16,
    pub revents: i16,
}

#[repr(C)]
pub struct tm {
    pub tm_sec: c_int,
    pub tm_min: c_int,
    pub tm_hour: c_int,
    pub tm_mday: c_int,
    pub tm_mon: c_int,
    pub tm_year: c_int,
    pub tm_wday: c_int,
    pub tm_yday: c_int,
    pub tm_isdst: c_int,
    pub tm_gmtoff: c_long,
    pub tm_zone: *const c_char,
}

#[repr(C)]
#[derive(Default)]
pub struct statvfs {
    pub f_bsize: u64,
    pub f_frsize: u64,
    pub f_blocks: u64,
    pub f_bfree: u64,
    pub f_bavail: u64,
    pub f_files: u64,
    pub f_ffree: u64,
    pub f_favail: u64,
    pub f_fsid: u64,
    pub f_flag: u64,
    pub f_namemax: u64,
    pub reserved: [i32; 6],
}

/// `struct statfs` de la que solo se lee el tipo (su primer campo); ocupa 120 bytes.
#[repr(C)]
#[derive(Default)]
pub struct statfs {
    pub f_type: i64,
    pub rest: [u64; 15],
}

#[repr(C)]
pub struct iovec {
    pub iov_base: *mut c_void,
    pub iov_len: usize,
}

/// `struct msghdr` de 64 bits.
#[repr(C)]
pub struct msghdr {
    pub msg_name: *mut c_void,
    pub msg_namelen: u32,
    pub msg_iov: *mut iovec,
    pub msg_iovlen: usize,
    pub msg_control: *mut c_void,
    pub msg_controllen: usize,
    pub msg_flags: c_int,
}

impl Default for msghdr {
    fn default() -> Self {
        let null = std::ptr::null_mut();
        msghdr { msg_name: null, msg_namelen: 0, msg_iov: std::ptr::null_mut(), msg_iovlen: 0, msg_control: null, msg_controllen: 0, msg_flags: 0 }
    }
}

unsafe extern "C" {
    pub fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, offset: i64) -> *mut c_void;
    pub fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
    pub fn munmap(addr: *mut c_void, len: usize) -> c_int;
    pub fn madvise(addr: *mut c_void, len: usize, advice: c_int) -> c_int;
    pub fn syscall(number: c_long, ...) -> c_long;
    pub fn getrandom(buf: *mut c_void, len: usize, flags: c_uint) -> isize;
    pub fn clock_gettime(clock: c_int, out: *mut timespec) -> c_int;
    /// Devuelve el numero de error, no -1.
    pub fn clock_getcpuclockid(pid: c_int, clock: *mut c_int) -> c_int;
    pub safe fn gettid() -> c_int;
    pub safe fn dup2(from: c_int, to: c_int) -> c_int;
    pub safe fn sysconf(name: c_int) -> c_long;
    pub safe fn getpriority(which: c_int, who: c_uint) -> c_int;
    pub safe fn setpriority(which: c_int, who: c_uint, nice: c_int) -> c_int;
    pub safe fn sched_getscheduler(pid: c_int) -> c_int;
    pub safe fn __errno_location() -> *mut c_int;
    pub fn poll(fds: *mut pollfd, count: u64, timeout_ms: c_int) -> c_int;
    pub fn send(fd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
    pub fn sendmsg(fd: c_int, msg: *const msghdr, flags: c_int) -> isize;
    pub fn recvmsg(fd: c_int, msg: *mut msghdr, flags: c_int) -> isize;
    pub fn memfd_create(name: *const c_char, flags: c_uint) -> c_int;
    pub fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    pub safe fn geteuid() -> u32;
    pub fn localtime_r(time: *const i64, out: *mut tm) -> *mut tm;
    /// Vuelve a mirar la zona puesta (`TZ` y `/etc/localtime`); tiene su propio cerrojo.
    pub safe fn tzset();
    #[link_name = "statvfs"]
    pub fn get_statvfs(path: *const c_char, out: *mut statvfs) -> c_int;
    pub fn setsockopt(socket: c_int, level: c_int, name: c_int, value: *const c_void, len: c_uint) -> c_int;
    pub fn getsockopt(socket: c_int, level: c_int, name: c_int, value: *mut c_void, len: *mut c_uint) -> c_int;
    pub fn llistxattr(path: *const c_char, list: *mut c_char, size: usize) -> isize;
    pub fn lgetxattr(path: *const c_char, name: *const c_char, value: *mut c_void, size: usize) -> isize;
    pub fn fsetxattr(fd: c_int, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int;
    #[link_name = "fstatfs"]
    pub fn get_fstatfs(fd: c_int, out: *mut statfs) -> c_int;
}

/// El error de `errno` si `r` es -1.
pub fn check(r: c_int) -> io::Result<c_int> {
    if r == -1 { Err(io::Error::last_os_error()) } else { Ok(r) }
}

/// Lo que devuelve una llamada que se hace dos veces: con un bufer nulo dice cuanto ocupa. Si
/// entre las dos ha crecido, falla.
pub fn read_sized(call: impl Fn(*mut u8, usize) -> isize) -> io::Result<Vec<u8>> {
    let size = usize::try_from(call(std::ptr::null_mut(), 0)).map_err(|_| io::Error::last_os_error())?;
    let mut out = vec![0u8; size];
    if size > 0 {
        let read = usize::try_from(call(out.as_mut_ptr(), size)).map_err(|_| io::Error::last_os_error())?;
        out.truncate(read);
    }
    Ok(out)
}

/// Bytes aleatorios del generador del sistema (`getrandom`).
pub fn random_bytes(mut buf: &mut [u8]) -> io::Result<()> {
    while !buf.is_empty() {
        // SAFETY: `buf` es escribible durante su longitud.
        let n = unsafe { getrandom(buf.as_mut_ptr().cast(), buf.len(), 0) };
        match usize::try_from(n) {
            Ok(n) => buf = &mut buf[n..],
            Err(_) => {
                let e = io::Error::last_os_error();
                if e.raw_os_error() != Some(EINTR) {
                    return Err(e);
                }
            }
        }
    }
    Ok(())
}

pub fn random_u64() -> io::Result<u64> {
    let mut b = [0u8; 8];
    random_bytes(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

/// Lo que marca el reloj `clock`.
pub fn clock(clock: c_int) -> io::Result<Duration> {
    let mut t = timespec::default();
    // SAFETY: `t` es escribible.
    check(unsafe { clock_gettime(clock, &mut t) })?;
    Ok(Duration::new(t.tv_sec.max(0) as u64, t.tv_nsec.clamp(0, 999_999_999) as u32))
}
