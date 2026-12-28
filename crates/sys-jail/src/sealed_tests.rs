//! Con el nucleo de verdad: cada prueba se bifurca y el hijo, ya con un solo hilo, se encierra.
//!
//! Las que empiezan por `userns_` entran antes en un espacio de usuarios propio: donde el sistema no
//! deja (Ubuntu 23.10 en adelante, sin un perfil de AppArmor para el binario) fallan.

use crate::seal::{ARCH, apply, check, install_filter, layer};
use crate::seccomp::{Arch, Insn};
use crate::sys::{self, prctl};
use crate::{Error, Limits, Sealed, Speculation, Step, landlock_abi, seal, verify};
use sillar_sys_ffi::{linux, linux_jail as k};
use std::alloc::{GlobalAlloc, System};
use std::cell::Cell;
use std::io::{Read, Seek, Write};
use std::net::{TcpListener, UdpSocket};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Cuenta las reservas de cada hilo, para comprobar que encerrarse no hace ninguna.
struct Counting;

thread_local!(static ALLOCATIONS: Cell<u64> = const { Cell::new(0) });

// SAFETY: todo lo hace `System`; contar no reserva ni falla (la variable es constante y sin `Drop`).
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        ALLOCATIONS.with(|a| a.set(a.get() + 1));
        // SAFETY: el contrato es el de `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: el contrato es el de `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const GIB: u64 = 1 << 30;
const LIMITS: Limits = Limits { data_bytes: 2 * GIB, data_ceiling: 4 * GIB };
/// Todo menos vaciar las capacidades, que pide `CAP_SETPCAP`.
const UNPRIVILEGED: u8 = layer::ALL & !layer::CAPABILITIES;

const SIGABRT: i32 = 6;
const SIGSEGV: i32 = 11;
const SIGXFSZ: i32 = 25;
const SIGSYS: i32 = 31;

#[derive(Debug, PartialEq, Eq)]
enum Exit {
    Code(i32),
    Signal(i32),
}

/// Las pruebas se bifurcan desde un proceso en el que no corre ninguna otra: si no, el hijo heredaria
/// cogido un cerrojo de la biblioteca estandar que otro hilo tuviera (al crear un hilo se toma uno
/// global) y se quedaria esperandolo. Vuelve a ejecutar la prueba que llama en un proceso para ella
/// sola y dice `false`; dentro de ese proceso dice `true`.
pub(crate) fn alone() -> bool {
    rerun(false)
}

/// Como [`alone`], para quien crea hilos ya encerrado: el proceso arranca, como los hijos aislados,
/// con `SIGSEGV` y `SIGBUS` ignoradas, y su biblioteca estandar no usa `mprotect` en cada hilo.
fn alone_for_threads() -> bool {
    rerun(true)
}

fn rerun(without_fault_handlers: bool) -> bool {
    const INSIDE: &str = "SILLAR_JAIL_ALONE";
    if std::env::var_os(INSIDE).is_some() {
        return true;
    }
    let test = std::thread::current().name().unwrap().to_string();
    #[allow(clippy::disallowed_methods)] // en pruebas no hay renderers en creacion
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", &test, "--test-threads=1"]).env(INSIDE, "1");
    if without_fault_handlers {
        // SAFETY: entre `fork` y `exec` solo hace llamadas al sistema, sin reservar memoria.
        unsafe { command.pre_exec(|| sys::no_fault_handlers().map_err(std::io::Error::from_raw_os_error)) };
    }
    let run = command.output().unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    assert!(run.status.success() && said.contains("test result: ok. 1 passed"), "{}\n{said}{}", run.status, String::from_utf8_lossy(&run.stderr));
    false
}

/// Ejecuta `body` en un proceso hijo y devuelve como acabo y lo que dijo al fallar.
fn child(body: impl FnOnce() -> Result<(), String>) -> (Exit, String) {
    let (mut reader, mut writer) = std::io::pipe().unwrap();
    // SAFETY: el hijo solo ejecuta `body` y sale con `_exit`; la biblioteca de C deja su reserva de
    // memoria utilizable en el.
    let pid = unsafe { k::fork() };
    assert!(pid >= 0, "fork: {}", std::io::Error::last_os_error());
    if pid == 0 {
        drop(reader);
        // Un hijo atascado muere solo.
        k::alarm(120);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(body));
        let code = match result {
            Ok(Ok(())) => 0,
            Ok(Err(e)) => {
                let _ = writer.write_all(e.as_bytes());
                1
            }
            Err(p) => {
                let what = p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()));
                let _ = writer.write_all(what.unwrap_or_default().as_bytes());
                101
            }
        };
        k::_exit(code);
    }
    drop(writer);
    let mut said = String::new();
    reader.read_to_string(&mut said).unwrap();
    let mut status = 0;
    // SAFETY: `status` es escribible.
    assert_eq!(unsafe { k::waitpid(pid, &mut status, 0) }, pid);
    let exit = if status & 0x7f == 0 { Exit::Code(status >> 8 & 0xff) } else { Exit::Signal(status & 0x7f) };
    (exit, said)
}

#[track_caller]
pub(crate) fn passes(body: impl FnOnce() -> Result<(), String>) {
    let (exit, said) = child(body);
    assert_eq!(exit, Exit::Code(0), "{said}");
}

fn text(e: Error) -> String {
    e.to_string()
}

fn expect<T: PartialEq + std::fmt::Debug>(what: &str, got: T, expected: T) -> Result<(), String> {
    if got == expected { Ok(()) } else { Err(format!("{what}: {got:?} en vez de {expected:?}")) }
}

/// (nombre, x86-64, AArch64) de las llamadas que se prueban; -1 donde no existe.
const NUMBERS: &[(&str, i64, i64)] = &[
    ("open", 2, -1),
    ("openat", 257, 56),
    ("openat2", 437, 437),
    ("stat", 4, -1),
    ("lstat", 6, -1),
    ("statx", 332, 291),
    ("newfstatat", 262, 79),
    ("access", 21, -1),
    ("faccessat", 269, 48),
    ("faccessat2", 439, 439),
    ("readlink", 89, -1),
    ("readlinkat", 267, 78),
    ("ioctl", 16, 29),
    ("clone3", 435, 435),
    ("socket", 41, 198),
    ("socketpair", 53, 199),
    ("connect", 42, 203),
    ("bind", 49, 200),
    ("listen", 50, 201),
    ("accept4", 288, 242),
    ("sendto", 44, 206),
    ("recvfrom", 45, 207),
    ("recvmsg", 47, 212),
    ("sendmsg", 46, 211),
    ("mmap", 9, 222),
    ("shutdown", 48, 210),
    ("read", 0, 63),
    ("write", 1, 64),
    ("lseek", 8, 62),
    ("close", 3, 57),
    ("fork", 57, -1),
    ("clone", 56, 220),
    ("execve", 59, 221),
    ("execveat", 322, 281),
    ("ptrace", 101, 117),
    ("process_vm_readv", 310, 270),
    ("process_vm_writev", 311, 271),
    ("unshare", 272, 97),
    ("setns", 308, 268),
    ("mount", 165, 40),
    ("umount2", 166, 39),
    ("pivot_root", 155, 41),
    ("chroot", 161, 51),
    ("fchmod", 91, 52),
    ("ftruncate", 77, 46),
    ("memfd_create", 319, 279),
    ("mkdirat", 258, 34),
    ("unlinkat", 263, 35),
    ("prctl", 157, 167),
    ("seccomp", 317, 277),
    ("prlimit64", 302, 261),
    ("setrlimit", 160, 164),
    ("capset", 126, 91),
    ("kill", 62, 129),
    ("tkill", 200, 130),
    ("tgkill", 234, 131),
    ("io_uring_setup", 425, 425),
    ("bpf", 321, 280),
    ("userfaultfd", 323, 282),
    ("keyctl", 250, 219),
    ("perf_event_open", 298, 241),
    ("pidfd_open", 434, 434),
    ("pidfd_getfd", 438, 438),
    ("fcntl", 72, 25),
    ("futex", 202, 98),
    ("madvise", 28, 233),
    ("getpriority", 140, 141),
    ("setpriority", 141, 140),
    ("sched_getscheduler", 145, 120),
    ("landlock_create_ruleset", 444, 444),
    ("landlock_restrict_self", 446, 446),
    ("sethostname", 170, 161),
    ("geteuid", 107, 175),
    ("getegid", 108, 177),
    ("getcwd", 79, 17),
    ("dup3", 292, 24),
];

fn number(name: &str) -> Option<i64> {
    let row = NUMBERS.iter().find(|r| r.0 == name).unwrap_or_else(|| panic!("sin numero: {name}"));
    let n = if ARCH == Arch::X86_64 { row.1 } else { row.2 };
    (n >= 0).then_some(n)
}

fn call(name: &str, args: [u64; 5]) -> Result<i64, i32> {
    // SAFETY: cada prueba pasa punteros a datos suyos que viven durante la llamada (o nulos).
    unsafe { sys::raw(number(name).unwrap(), args) }
}

fn page(prot: i32) -> Result<*mut std::ffi::c_void, i32> {
    // SAFETY: sin direccion fija no toca nada de lo que ya hay.
    let p = unsafe { linux::mmap(std::ptr::null_mut(), 4096, prot, linux::MAP_PRIVATE | linux::MAP_ANONYMOUS, -1, 0) };
    if p == linux::MAP_FAILED { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) } else { Ok(p) }
}

fn protect(p: *mut std::ffi::c_void, prot: i32) -> Result<i32, i32> {
    // SAFETY: `p` es una pagina propia que nadie usa.
    let r = unsafe { linux::mprotect(p, 4096, prot) };
    if r == -1 { Err(std::io::Error::last_os_error().raw_os_error().unwrap_or(0)) } else { Ok(r) }
}

const EXEC: i32 = 4;
const RW: i32 = linux::PROT_READ | linux::PROT_WRITE;

fn ptr(s: &std::ffi::CStr) -> u64 {
    s.as_ptr() as u64
}

const CWD: u64 = -100i64 as u64;
/// Ningun descriptor.
const NONE: u64 = u64::MAX;

#[derive(Clone, Copy, Debug)]
enum Then {
    Dies,
    Fails(i32),
    Works,
}

/// Una salida que se prueba ya encerrado, cada una en su proceso.
fn probe(layers: u8, name: &str, expected: Then, escape: impl FnOnce() -> Result<i64, i32>) {
    let (exit, said) = child(|| {
        let sealed = apply(layers, LIMITS).map_err(text)?;
        check(layers, &sealed).map_err(text)?;
        let got = escape();
        match expected {
            Then::Dies => Err(format!("sigue vivo: {got:?}")),
            Then::Fails(e) => expect(name, got.err(), Some(e)),
            Then::Works => got.map(drop).map_err(|e| format!("{name}: error {e}")),
        }
    });
    let wanted = if matches!(expected, Then::Dies) { Exit::Signal(SIGSYS) } else { Exit::Code(0) };
    assert_eq!(exit, wanted, "{name} ({expected:?}): {said}");
}

/// La tabla del filtro en el nucleo: que mata, que da error y que sigue.
fn escapes(layers: u8) {
    use Then::{Dies, Fails, Works};
    let die = |name: &str, args: [u64; 5]| {
        if number(name).is_some() {
            probe(layers, name, Dies, || call(name, args));
        }
    };
    let fail = |name: &str, args: [u64; 5], e: i32| {
        if number(name).is_some() {
            probe(layers, name, Fails(e), || call(name, args));
        }
    };
    let works = |name: &str, args: [u64; 5]| probe(layers, name, Works, || call(name, args));

    // Archivos.
    let passwd = ptr(c"/etc/passwd");
    let mut buffer = [0u8; 256];
    let out = buffer.as_mut_ptr() as u64;
    let how = [0u64; 3];
    fail("open", [passwd, 0, 0, 0, 0], k::EACCES);
    fail("openat", [CWD, passwd, 0, 0, 0], k::EACCES);
    fail("openat2", [CWD, passwd, how.as_ptr() as u64, 24, 0], k::EACCES);
    fail("stat", [passwd, out, 0, 0, 0], k::EACCES);
    fail("lstat", [passwd, out, 0, 0, 0], k::EACCES);
    fail("statx", [CWD, passwd, 0, 0x7ff, out], k::EACCES);
    fail("newfstatat", [CWD, passwd, out, 0, 0], k::EACCES);
    fail("access", [passwd, 4, 0, 0, 0], k::EACCES);
    fail("faccessat", [CWD, passwd, 4, 0, 0], k::EACCES);
    fail("faccessat2", [CWD, passwd, 4, 0, 0], k::EACCES);
    fail("readlink", [ptr(c"/proc/self/exe"), out, 256, 0, 0], k::EACCES);
    fail("readlinkat", [CWD, ptr(c"/proc/self/exe"), out, 256, 0], k::EACCES);
    fail("getcwd", [out, 256, 0, 0, 0], k::EACCES);
    // Sobre el descriptor -1: si el filtro faltara, no tocarian nada.
    die("mkdirat", [NONE, ptr(c"sillar-no"), 0o700, 0, 0]);
    die("unlinkat", [NONE, ptr(c"sillar-no"), 0, 0, 0]);
    die("fchmod", [NONE, 0o600, 0, 0, 0]);
    die("ftruncate", [NONE, 0, 0, 0, 0]);
    die("memfd_create", [ptr(c"x"), 0, 0, 0, 0]);

    // Red: ni crear sockets ni usar uno que ya estuviera.
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut to = [0u8; 16];
    to[..2].copy_from_slice(&2u16.to_ne_bytes());
    to[2..4].copy_from_slice(&tcp.local_addr().unwrap().port().to_be_bytes());
    to[4..8].copy_from_slice(&[127, 0, 0, 1]);
    let to = to.as_ptr() as u64;
    for family in [1, 2, 10, 16] {
        die("socket", [family, 1, 0, 0, 0]);
    }
    die("socketpair", [1, 1, 0, out, 0]);
    let premade = |name: &str, kind: u64, then: &dyn Fn(u64) -> [u64; 5]| {
        let (exit, said) = child(|| {
            let fd = call("socket", [2, kind, 0, 0, 0]).map_err(|e| format!("socket: {e}"))? as u64;
            let _ = apply(layers, LIMITS).map_err(text)?;
            Err(format!("sigue vivo: {:?}", call(name, then(fd))))
        });
        assert_eq!(exit, Exit::Signal(SIGSYS), "{name}: {said}");
    };
    premade("connect", 1, &|fd| [fd, to, 16, 0, 0]);
    premade("bind", 1, &|fd| [fd, to, 16, 0, 0]);
    premade("listen", 1, &|fd| [fd, 1, 0, 0, 0]);
    premade("accept4", 1, &|fd| [fd, 0, 0, 0, 0]);
    premade("sendto", 2, &|fd| [fd, passwd, 4, 0, to]);
    premade("recvfrom", 2, &|fd| [fd, out, 4, 0x40, 0]);
    let unix = UnixListener::bind_addr(&SocketAddr::from_abstract_name(format!("sillar-{}-{layers}", std::process::id())).unwrap()).unwrap();
    let (exit, said) = child(|| {
        // El socket de Unix se crea antes; conectarlo, ya no.
        let fd = call("socket", [1, 1, 0, 0, 0]).map_err(|e| format!("socket: {e}"))? as u64;
        let _ = apply(layers, LIMITS).map_err(text)?;
        let mut address = [0u8; 110];
        address[..2].copy_from_slice(&1u16.to_ne_bytes());
        Err(format!("sigue vivo: {:?}", call("connect", [fd, address.as_ptr() as u64, 20, 0, 0])))
    });
    assert_eq!(exit, Exit::Signal(SIGSYS), "connect unix: {said}");
    drop((unix, udp));

    // Procesos.
    die("fork", [0; 5]);
    die("clone", [17, 0, 0, 0, 0]);
    die("clone", [0x003d_0f00 | 0x1000_0000, 0, 0, 0, 0]);
    fail("clone3", [0, 0, 0, 0, 0], 38);
    die("execve", [ptr(c"/bin/true"), 0, 0, 0, 0]);
    die("execveat", [CWD, ptr(c"/bin/true"), 0, 0, 0]);
    die("ptrace", [0; 5]);
    die("process_vm_readv", [1, 0, 0, 0, 0]);
    die("process_vm_writev", [1, 0, 0, 0, 0]);
    let parent = u64::from(std::process::id());
    die("kill", [parent, 0, 0, 0, 0]);
    die("tkill", [parent, 0, 0, 0, 0]);
    die("tgkill", [parent, parent, 0, 0, 0]);
    probe(layers, "tgkill propio", Works, || {
        let own = k::getpid() as u64;
        call("tgkill", [own, own, 0, 0, 0])
    });
    die("pidfd_open", [parent, 0, 0, 0, 0]);
    die("pidfd_getfd", [0, 0, 0, 0, 0]);

    // `futex`: esperar y despertar si; herencia de prioridad y reencolar no.
    let word = 0u32;
    let word = (&raw const word) as u64;
    probe(layers, "futex despertar", Works, || call("futex", [word, 129, 1, 0, 0]));
    for op in [3, 4, 6, 7, 8, 11, 12, 13] {
        for flags in [0, 128] {
            die("futex", [word, op | flags, 0, 0, 0]);
        }
    }
    // `madvise`: soltar si; juntar paginas iguales, paginas grandes o agujerear lo compartido no.
    probe(layers, "madvise soltar", Works, || call("madvise", [page(RW)? as u64, 4096, 4, 0, 0]));
    for advice in [8, 9, 12, 14] {
        probe(layers, "madvise otro", Fails(k::EINVAL), || call("madvise", [page(RW)? as u64, 4096, advice, 0, 0]));
    }

    // Memoria ejecutable.
    for prot in [linux::PROT_READ | EXEC, RW | EXEC, EXEC] {
        probe(layers, "mmap ejecutable", Dies, || page(prot).map(|p| p as i64));
    }
    probe(layers, "mprotect ejecutable", Dies, || protect(page(RW)?, linux::PROT_READ | EXEC).map(i64::from));
    probe(layers, "mprotect corriente", Works, || protect(page(0)?, RW).map(i64::from));
    for prot in [0, linux::PROT_READ] {
        probe(layers, "mprotect que quita la escritura", Fails(k::EPERM), || protect(page(RW)?, prot).map(i64::from));
    }

    // Ganar permisos o tocar el nucleo.
    die("unshare", [0x1000_0000, 0, 0, 0, 0]);
    die("setns", [0, 0, 0, 0, 0]);
    die("mount", [ptr(c"none"), ptr(c"/tmp"), ptr(c"tmpfs"), 0, 0]);
    die("umount2", [ptr(c"/tmp"), 0, 0, 0, 0]);
    die("pivot_root", [ptr(c"."), ptr(c"."), 0, 0, 0]);
    die("chroot", [ptr(c"/tmp"), 0, 0, 0, 0]);
    die("prctl", [k::PR_SET_DUMPABLE, 1, 0, 0, 0]);
    die("prctl", [22, 2, 0, 0, 0]);
    die("prctl", [k::PR_CAP_AMBIENT, 2, 0, 0, 0]);
    die("seccomp", [1, 0, 0, 0, 0]);
    die("capset", [0; 5]);
    let limit = [0u64; 2];
    die("prlimit64", [0, k::RLIMIT_NOFILE, limit.as_ptr() as u64, 0, 0]);
    die("prlimit64", [parent, k::RLIMIT_NOFILE, 0, out, 0]);
    die("setrlimit", [k::RLIMIT_NOFILE, limit.as_ptr() as u64, 0, 0, 0]);
    die("io_uring_setup", [1, out, 0, 0, 0]);
    die("bpf", [0, 0, 0, 0, 0]);
    die("userfaultfd", [0; 5]);
    die("keyctl", [0; 5]);
    die("perf_event_open", [0; 5]);
    // `TIOCSTI` y cualquier otra peticion.
    fail("ioctl", [NONE, 0x5412, passwd, 0, 0], k::ENOTTY);
    die("fcntl", [NONE, 4, 0, 0, 0]);
    works("fcntl", [0, 1, 0, 0, 0]);
    fail("setpriority", [0, parent, 19, 0, 0], k::EPERM);
    fail("getpriority", [0, parent, 0, 0, 0], k::EPERM);
    fail("sched_getscheduler", [parent, 0, 0, 0, 0], k::EPERM);
    works("setpriority", [0, 0, 19, 0, 0]);
    works("getpriority", [0, 0, 0, 0, 0]);
    works("sched_getscheduler", [0; 5]);
    for n in [472, 1000] {
        // SAFETY: un numero que no existe no lee nada.
        probe(layers, "numero sin revisar", Fails(38), || unsafe { sys::raw(n, [0; 5]) });
    }
}

/// Ya encerrado, memoria que no contaria en su tope: compartida y anonima, o que crece hacia abajo.
/// Con `MADV_DONTNEED` la compartida ni siquiera se ve en lo residente.
#[test]
fn memory_outside_the_limit_cannot_be_mapped() {
    if !alone() {
        return;
    }
    const SHARED_ANONYMOUS: u64 = 0x21;
    const GROWS_DOWN: u64 = 0x122;
    for flags in [SHARED_ANONYMOUS, GROWS_DOWN] {
        // 8 GiB con un tope de 2: solo se reservan direcciones.
        probe(UNPRIVILEGED, "mmap fuera del tope", Then::Dies, || call("mmap", [0, 8 * GIB, 3, flags, NONE]));
    }
}

/// Sin `sendmsg` un hijo no deja descriptores en vuelo, que el nucleo cuenta por usuario.
#[test]
fn a_sealed_process_cannot_send_descriptors() {
    if !alone() {
        return;
    }
    let (mine, _theirs) = UnixStream::pair().unwrap();
    let fd = mine.as_raw_fd() as u64;
    probe(UNPRIVILEGED, "sendmsg", Then::Dies, || call("sendmsg", [fd, 0, 0, 0, 0]));
}

#[test]
fn out_of_band_data_is_out_of_reach() {
    if !alone() {
        return;
    }
    const MSG_OOB: u64 = 1;
    let (mine, _theirs) = UnixStream::pair().unwrap();
    let fd = mine.as_raw_fd() as u64;
    let byte = [0u8; 1];
    probe(UNPRIVILEGED, "sendto", Then::Dies, || call("sendto", [fd, byte.as_ptr() as u64, 1, MSG_OOB | 0x4000, 0]));
    probe(UNPRIVILEGED, "recvmsg", Then::Dies, || call("recvmsg", [fd, 0, MSG_OOB, 0, 0]));
}

#[test]
fn a_sealed_process_cannot_get_out() {
    if !alone() {
        return;
    }
    escapes(UNPRIVILEGED);
}

#[test]
fn seccomp_holds_alone() {
    if !alone() {
        return;
    }
    escapes(layer::NO_NEW_PRIVS | layer::SECCOMP);
}

#[test]
fn landlock_holds_alone() {
    if !alone() {
        return;
    }
    let abi = landlock_abi().unwrap();
    let dir = std::env::temp_dir().join(format!("sillar-jail-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("file"), "x").unwrap();
    let path = |name: &str| std::ffi::CString::new(dir.join(name).into_os_string().into_encoded_bytes()).unwrap();
    let (file, new, sub) = (path("file"), path("new"), path("sub"));
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let name = format!("sillar-ll-{}", std::process::id());
    let address = SocketAddr::from_abstract_name(&name).unwrap();
    let _unix = UnixListener::bind_addr(&address).unwrap();
    let parent = u64::from(std::process::id());
    passes(|| {
        let sealed = apply(layer::NO_NEW_PRIVS | layer::LANDLOCK, LIMITS).map_err(text)?;
        expect("abi", sealed.landlock_abi, abi)?;
        expect("leer", call("openat", [CWD, ptr(&file), 0, 0, 0]).err(), Some(k::EACCES))?;
        expect("escribir", call("openat", [CWD, ptr(&file), 1, 0, 0]).err(), Some(k::EACCES))?;
        expect("crear", call("openat", [CWD, ptr(&new), 0o101, 0o600, 0]).err(), Some(k::EACCES))?;
        expect("listar", call("openat", [CWD, ptr(c"/"), 0, 0, 0]).err(), Some(k::EACCES))?;
        expect("carpeta", call("mkdirat", [CWD, ptr(&new), 0o700, 0, 0]).err(), Some(k::EACCES))?;
        expect("borrar", call("unlinkat", [CWD, ptr(&file), 0, 0, 0]).err(), Some(k::EACCES))?;
        expect("borrar carpeta", call("unlinkat", [CWD, ptr(&sub), 0x200, 0, 0]).err(), Some(k::EACCES))?;
        expect("ejecutar", call("execve", [ptr(c"/bin/true"), 0, 0, 0, 0]).err(), Some(k::EACCES))?;
        if abi >= 4 {
            let e = std::net::TcpStream::connect(tcp.local_addr().unwrap()).err().and_then(|e| e.raw_os_error());
            expect("conectar", e, Some(k::EACCES))?;
            expect("escuchar", TcpListener::bind("127.0.0.1:0").err().and_then(|e| e.raw_os_error()), Some(k::EACCES))?;
        }
        if abi >= 6 {
            expect("socket abstracto", UnixStream::connect_addr(&address).err().and_then(|e| e.raw_os_error()), Some(k::EPERM))?;
            expect("senal ajena", call("kill", [parent, 0, 0, 0, 0]).err(), Some(k::EPERM))?;
        }
        Ok(())
    });
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn mdwe_holds_alone() {
    if !alone() {
        return;
    }
    passes(|| {
        // Antes de 6.3 no hay MDWE (solo queda el filtro) y la consulta da `EINVAL`.
        let known = prctl(k::PR_GET_MDWE, 0, 0).is_ok();
        let sealed = apply(layer::MDWE, LIMITS).map_err(text)?;
        expect("si hay MDWE", sealed.mdwe, known)?;
        if !known {
            return Ok(());
        }
        expect("mmap W+X", page(RW | EXEC).err(), Some(k::EACCES))?;
        let p = page(RW).map_err(|e| format!("mmap: {e}"))?;
        expect("a ejecutable", protect(p, linux::PROT_READ | EXEC).err(), Some(k::EACCES))?;
        verify_only(layer::MDWE, &sealed)
    });
}

fn verify_only(layers: u8, sealed: &Sealed) -> Result<(), String> {
    check(layers, sealed).map_err(text)
}

#[test]
fn limits_hold_alone() {
    if !alone() {
        return;
    }
    let path = std::env::temp_dir().join(format!("sillar-jail-limit-{}", std::process::id()));
    let mut file = std::fs::File::create(&path).unwrap();
    passes(|| {
        let sealed = apply(layer::LIMITS, LIMITS).map_err(text)?;
        verify_only(layer::LIMITS, &sealed)?;
        // Los valores, escritos aqui aparte: (recurso, blando, duro).
        let expected = [(2, 2 * GIB, 4 * GIB), (4, 0, 0), (1, 0, 0), (8, 0, 0), (12, 0, 0), (7, 1088, 1088)];
        for (resource, soft, hard) in expected {
            let mut now = k::rlimit64::default();
            call("prlimit64", [0, resource, 0, (&raw mut now) as u64, 0]).map_err(|e| e.to_string())?;
            expect(&format!("limite {resource}"), (now.cur, now.max), (soft, hard))?;
        }
        // SAFETY: sin direccion fija; 3 GiB escribibles pasan del tope de 2.
        let big = unsafe { linux::mmap(std::ptr::null_mut(), 3 << 30, RW, linux::MAP_PRIVATE | linux::MAP_ANONYMOUS, -1, 0) };
        expect("memoria de mas", big == linux::MAP_FAILED, true)?;
        let mut open = Vec::new();
        let last = loop {
            match std::io::stdin().as_fd().try_clone_to_owned() {
                Ok(f) => open.push(f),
                Err(e) => break e,
            }
            if open.len() > 2000 {
                return Err("no hay tope de descriptores".into());
            }
        };
        expect("descriptores", last.raw_os_error(), Some(24))?;
        expect("descriptores abiertos", open.iter().map(AsRawFd::as_raw_fd).max(), Some(1087))
    });
    let (exit, said) = child(|| {
        let _ = apply(layer::LIMITS, LIMITS).map_err(text)?;
        Err(format!("escribio: {:?}", file.write_all(b"x")))
    });
    assert_eq!(exit, Exit::Signal(SIGXFSZ), "{said}");
    std::fs::remove_file(path).unwrap();
}

/// Las pilas de los hilos cuentan enteras en `RLIMIT_DATA` aunque no se usen.
#[test]
fn thread_stacks_count_against_the_memory_limit() {
    if !alone_for_threads() {
        return;
    }
    let limits = Limits { data_bytes: GIB / 4, data_ceiling: GIB };
    passes(move || {
        let _ = apply(UNPRIVILEGED, limits).map_err(text)?;
        let (stop, waiting) = mpsc::channel::<()>();
        let waiting = Arc::new(Mutex::new(waiting));
        let mut threads = Vec::new();
        for _ in 0..8 {
            let waiting = waiting.clone();
            match std::thread::Builder::new().stack_size(64 << 20).spawn(move || waiting.lock().unwrap().recv().is_ok()) {
                Ok(t) => threads.push(t),
                Err(_) => break,
            }
        }
        let n = threads.len();
        drop(stop);
        for t in threads {
            t.join().unwrap();
        }
        expect("hilos de 64 MiB con 256 MiB de tope", (1..4).contains(&n), true)
    });
}

/// Lo que un hijo de verdad hace despues de encerrarse.
fn ordinary_work(mut meminfo: std::fs::File, channel: UnixStream, region: std::fs::File) -> Result<(), String> {
    let shared = Arc::new((Mutex::new(0u64), Condvar::new()));
    let (send, receive) = mpsc::channel();
    let threads: Vec<_> = (0..8u64)
        .map(|n| {
            let (shared, send) = (shared.clone(), send.clone());
            std::thread::Builder::new()
                .name(format!("trabajo-{n}"))
                .stack_size(64 << 20)
                .spawn(move || {
                    fn deep(level: u32) -> u64 {
                        let block = std::hint::black_box([level as u8; 16 * 1024]);
                        if level == 0 { u64::from(block[0]) } else { deep(level - 1) + u64::from(block[1] & 1) }
                    }
                    let many: Vec<Vec<u8>> = (0..2000).map(|i| vec![n as u8; 64 + i % 4000]).collect();
                    send.send((deep(1500), many.len())).unwrap();
                    *shared.0.lock().unwrap() += 1;
                    shared.1.notify_all();
                })
                .unwrap()
        })
        .collect();
    for _ in 0..8 {
        let (_, made) = receive.recv_timeout(Duration::from_secs(60)).map_err(|e| e.to_string())?;
        expect("reservas en hilos", made, 2000)?;
    }
    let mut done = shared.0.lock().unwrap();
    while *done < 8 {
        done = shared.1.wait_timeout(done, Duration::from_secs(60)).unwrap().0;
    }
    drop(done);
    threads.into_iter().for_each(|t| t.join().unwrap());
    let nothing = shared.1.wait_timeout(shared.0.lock().unwrap(), Duration::from_millis(5)).unwrap().1;
    expect("plazo", nothing.timed_out(), true)?;

    let caught = std::panic::catch_unwind(|| panic!("a proposito: {}", std::hint::black_box(7)));
    expect("panico capturado", caught.is_err(), true)?;
    // Lo que haria el panico con `RUST_BACKTRACE` puesto.
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    expect("traza", trace.is_empty(), false)?;

    let start = Instant::now();
    std::thread::sleep(Duration::from_millis(5));
    expect("reloj", start.elapsed() >= Duration::from_millis(5), true)?;
    expect("hora", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).is_ok(), true)?;
    linux::clock(linux::CLOCK_THREAD_CPUTIME_ID).map_err(|e| e.to_string())?;

    let mut random = [0u8; 32];
    linux::random_bytes(&mut random).map_err(|e| e.to_string())?;
    let map: std::collections::HashMap<u32, u32> = (0..1000).map(|i| (i, i)).collect();
    expect("tabla", map.len(), 1000)?;
    expect("nucleos", std::thread::available_parallelism().is_ok(), true)?;

    let mut big = vec![1u8; 100 << 20];
    big.resize(300 << 20, 2);
    big.truncate(1 << 20);
    big.shrink_to_fit();

    // Un archivo abierto antes se sigue leyendo (la memoria libre).
    let mut info = String::new();
    meminfo.seek(std::io::SeekFrom::Start(0)).and_then(|_| meminfo.read_to_string(&mut info)).map_err(|e| format!("meminfo: {e}"))?;
    expect("meminfo", info.contains("MemAvailable"), true)?;

    // El canal: enviar, esperar, recibir y cerrar sobre el socket heredado.
    let fd = channel.as_raw_fd() as u64;
    expect("send", call("sendto", [fd, random.as_ptr() as u64, 32, 0x4000, 0]), Ok(32))?;
    let mut fds = linux::pollfd { fd: channel.as_raw_fd(), events: linux::POLLIN, revents: 0 };
    // SAFETY: un elemento escribible.
    expect("poll", unsafe { linux::poll(&mut fds, 1, 0) }, 0)?;
    expect("write", call("write", [fd, random.as_ptr() as u64, 4, 0, 0]), Ok(4))?;
    let mut got = [0u8; 8];
    let iov = [got.as_mut_ptr() as u64, 8];
    let mut message = [0u64; 7];
    message[2] = iov.as_ptr() as u64;
    message[3] = 1;
    expect("recvmsg", call("recvmsg", [fd, message.as_mut_ptr() as u64, 0x40, 0, 0]).err(), Some(11))?;
    let copy = channel.try_clone().map_err(|e| format!("duplicar: {e}"))?;
    expect("shutdown", call("shutdown", [fd, 2, 0, 0, 0]), Ok(0))?;
    drop((copy, channel));

    // Adoptar una region: tamano, sellos y vista.
    let mut region = region;
    expect("tamano", region.seek(std::io::SeekFrom::End(0)).map_err(|e| e.to_string())?, 4096)?;
    expect("sellos", call("fcntl", [region.as_raw_fd() as u64, 1034, 0, 0, 0]), Ok(6))?;
    // SAFETY: sin direccion fija; la region tiene 4096 bytes y esta sellada contra acortarse.
    let view = unsafe { linux::mmap(std::ptr::null_mut(), 4096, RW, 1, region.as_raw_fd(), 0) };
    expect("vista", view != linux::MAP_FAILED, true)?;
    // SAFETY: la vista recien hecha.
    expect("soltar", unsafe { linux::munmap(view, 4096) }, 0)
}

/// Lo que se abre antes de encerrarse.
fn belongings() -> (std::fs::File, UnixStream, UnixStream, std::fs::File) {
    let meminfo = std::fs::File::open("/proc/meminfo").unwrap();
    let (mine, theirs) = UnixStream::pair().unwrap();
    // `MFD_ALLOW_SEALING` y `F_ADD_SEALS` con `F_SEAL_SHRINK | F_SEAL_GROW`.
    let fd = call("memfd_create", [ptr(c"region"), 3, 0, 0, 0]).unwrap();
    // SAFETY: descriptor recien creado y sin otro dueno.
    let region = unsafe { std::fs::File::from_raw_fd(fd as i32) };
    region.set_len(4096).unwrap();
    call("fcntl", [fd as u64, 1033, 6, 0, 0]).unwrap();
    (meminfo, mine, theirs, region)
}

#[test]
fn a_sealed_process_still_works() {
    if !alone_for_threads() {
        return;
    }
    let (meminfo, mine, _theirs, region) = belongings();
    passes(move || {
        let sealed = apply(UNPRIVILEGED, LIMITS).map_err(text)?;
        ordinary_work(meminfo, mine, region)?;
        verify_only(UNPRIVILEGED, &sealed)
    });
}

/// `abort` y el desbordamiento de pila acaban como siempre, no en el filtro.
#[test]
fn a_sealed_process_crashes_as_usual() {
    if !alone() {
        return;
    }
    let (exit, said) = child(|| {
        let _ = apply(UNPRIVILEGED, LIMITS).map_err(text)?;
        std::process::abort()
    });
    assert_eq!(exit, Exit::Signal(SIGABRT), "{said}");
    let (exit, said) = child(|| {
        // El aviso de la biblioteca estandar no se quiere en la salida de las pruebas.
        let null = std::fs::File::options().write(true).open("/dev/null").map_err(|e| e.to_string())?;
        call("dup3", [null.as_raw_fd() as u64, 2, 0, 0, 0]).map_err(|e| format!("dup3: {e}"))?;
        let _ = apply(UNPRIVILEGED, LIMITS).map_err(text)?;
        Err(format!("no se desbordo: {}", forever(0)))
    });
    assert_eq!(exit, Exit::Signal(SIGABRT), "{said}");
}

fn forever(n: u64) -> u64 {
    let block = std::hint::black_box([n as u8; 4096]);
    if n == u64::MAX { 0 } else { forever(n + 1) + u64::from(block[0]) }
}

/// En un hilo creado ya encerrado no hay aviso de la biblioteca: el fallo mata, no el filtro.
#[test]
fn an_overflow_in_a_sealed_thread_is_a_memory_fault() {
    if !alone_for_threads() {
        return;
    }
    let (exit, said) = child(|| {
        let _ = apply(UNPRIVILEGED, LIMITS).map_err(text)?;
        let n = std::thread::Builder::new().stack_size(1 << 20).spawn(|| forever(0)).unwrap().join().unwrap();
        Err(format!("no se desbordo: {n}"))
    });
    assert_eq!(exit, Exit::Signal(SIGSEGV), "{said}");
}

/// Ni reservas ni, por tanto, el cerrojo del reservador, tanto si sale bien como si no.
#[test]
fn sealing_allocates_nothing() {
    if !alone() {
        return;
    }
    for layers in [UNPRIVILEGED, layer::ALL, layer::LANDLOCK] {
        passes(|| {
            let before = ALLOCATIONS.with(Cell::get);
            let result = apply(layers, LIMITS);
            let after = ALLOCATIONS.with(Cell::get);
            expect("salio bien", result.is_ok(), layers == UNPRIVILEGED)?;
            expect("reservas", after - before, 0)
        });
    }
}

fn refused(layers: u8, limits: Limits, step: Step, errno: i32) {
    passes(|| expect("rechazo", apply(layers, limits).err().map(|e| (e.step, e.errno)), Some((step, errno))));
}

#[test]
fn what_cannot_be_done_is_an_error() {
    if !alone() {
        return;
    }
    // Sin `CAP_SETPCAP` no se vacia el conjunto limite: `seal` entero se niega.
    refused(layer::CAPABILITIES, LIMITS, Step::Capabilities, k::EPERM);
    passes(|| expect("seal", seal(LIMITS).err().map(|e| e.step), Some(Step::Capabilities)));
    refused(layer::LANDLOCK, LIMITS, Step::Landlock, k::EPERM);
    refused(layer::SECCOMP, LIMITS, Step::Seccomp, k::EACCES);
    refused(UNPRIVILEGED, Limits { data_bytes: 2, data_ceiling: 1 }, Step::Limits, 0);
    passes(|| {
        let (stop, waiting) = mpsc::channel::<()>();
        let other = std::thread::spawn(move || waiting.recv().is_ok());
        let error = apply(UNPRIVILEGED, LIMITS).err().map(|e| (e.step, e.errno));
        drop(stop);
        expect("el otro hilo", other.join().ok(), Some(false))?;
        expect("con dos hilos", error, Some((Step::SingleThread, k::EINVAL)))
    });
}

/// `verify` nota cada capa que falte.
#[test]
fn verify_notices_a_missing_layer() {
    if !alone() {
        return;
    }
    let without_nnp = UNPRIVILEGED & !(layer::NO_NEW_PRIVS | layer::LANDLOCK | layer::SECCOMP);
    let cases = [
        (UNPRIVILEGED & !layer::LIMITS, layer::LIMITS, Step::Limits),
        (UNPRIVILEGED, layer::CAPABILITIES, Step::Capabilities),
        (UNPRIVILEGED & !layer::DUMPABLE, layer::DUMPABLE, Step::Dumpable),
        (without_nnp, layer::NO_NEW_PRIVS, Step::NoNewPrivs),
        (UNPRIVILEGED & !layer::SECCOMP, layer::SECCOMP, Step::Seccomp),
    ];
    for (applied, asked, step) in cases {
        passes(|| {
            let sealed = apply(applied, LIMITS).map_err(text)?;
            expect("falta", check(asked, &sealed).err().map(|e| e.step), Some(step))?;
            if applied == UNPRIVILEGED {
                return Ok(());
            }
            expect("verify", verify(&sealed).is_err(), true)
        });
    }
    passes(|| {
        let mut sealed = apply(0, LIMITS).map_err(text)?;
        sealed.mdwe = true;
        expect("sin MDWE", check(layer::MDWE, &sealed).err().map(|e| e.step), Some(Step::Mdwe))?;
        if sealed.store_bypass != speculation_now()? {
            expect("sin especulacion", check(layer::SPECULATION, &sealed).err().map(|e| e.step), Some(Step::Speculation))?;
        }
        Ok(())
    });
}

fn speculation_now() -> Result<Speculation, String> {
    match prctl(k::PR_GET_SPECULATION_CTRL, k::PR_SPEC_STORE_BYPASS, 0) {
        Ok(0) => Ok(Speculation::NotAffected),
        Ok(_) => Ok(Speculation::Off),
        Err(_) => Ok(Speculation::Unknown),
    }
}

/// Los dos ultimos pasos se comprueban desde fuera del crate: el estado que ve el nucleo.
#[test]
fn the_kernel_shows_every_layer() {
    if !alone() {
        return;
    }
    passes(|| {
        // Abierto antes de encerrarse: despues ya no se puede.
        let mut status = std::fs::File::open("/proc/self/status").map_err(|e| e.to_string())?;
        let sealed = apply(UNPRIVILEGED, LIMITS).map_err(text)?;
        let mut all = String::new();
        status.read_to_string(&mut all).map_err(|e| format!("status: {e}"))?;
        let field = |name: &str| all.lines().find_map(|l| l.strip_prefix(name)).map(str::trim).unwrap_or("").to_string();
        expect("NoNewPrivs", field("NoNewPrivs:"), "1".into())?;
        expect("Seccomp", field("Seccomp:"), "2".into())?;
        expect("filtros", field("Seccomp_filters:"), "1".into())?;
        expect("CapEff", field("CapEff:"), "0000000000000000".into())?;
        // Lo que el equipo permita apagar queda apagado sin vuelta atras.
        for (name, state) in [("Speculation_Store_Bypass:", sealed.store_bypass), ("SpeculationIndirectBranch:", sealed.indirect_branch)] {
            if state == Speculation::Forced {
                expect(name, field(name).contains("force"), true)?;
            }
        }
        Ok(())
    });
}

/// El filtro llega tambien a los hilos que ya hubiera (`TSYNC`).
#[test]
fn the_filter_reaches_threads_that_already_exist() {
    if !alone() {
        return;
    }
    passes(|| {
        let (go, wait) = mpsc::channel::<()>();
        let (started, ready) = mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            started.send(()).unwrap();
            wait.recv().unwrap();
            call("ioctl", [u64::MAX, 0, 0, 0, 0]).err()
        });
        // Un hilo a medio arrancar aun reserva su pila de avisos, que el filtro no deja.
        ready.recv().unwrap();
        prctl(k::PR_SET_NO_NEW_PRIVS, 1, 0).map_err(|e| e.to_string())?;
        install_filter().map_err(text)?;
        go.send(()).unwrap();
        expect("el otro hilo", other.join().unwrap(), Some(k::ENOTTY))
    });
}

/// Un filtro ajeno no pasa por el nuestro.
#[test]
fn another_filter_is_not_ours() {
    if !alone() {
        return;
    }
    passes(|| {
        let sealed = apply(layer::NO_NEW_PRIVS, LIMITS).map_err(text)?;
        let allow = [Insn { code: 0x06, jt: 0, jf: 0, k: crate::seccomp::ALLOW }];
        let program = k::sock_fprog { len: 1, filter: allow.as_ptr().cast() };
        // SAFETY: una instruccion que vive durante la llamada.
        unsafe { sys::raw(k::SYS_SECCOMP, [k::SECCOMP_SET_MODE_FILTER, 0, (&raw const program) as u64, 0, 0]) }.map_err(|e| e.to_string())?;
        expect("ajeno", check(layer::SECCOMP, &sealed).err().map(|e| e.what), Some("el filtro que hay no es este"))
    });
}

/// Entra en un espacio de usuarios propio (y de nombre de equipo), donde se tienen todas las
/// capacidades.
fn new_user_namespace() -> Result<(), String> {
    let uid = call("geteuid", [0; 5]).unwrap();
    let gid = call("getegid", [0; 5]).unwrap();
    call("unshare", [0x1000_0000 | 0x0400_0000, 0, 0, 0, 0]).map_err(|e| format!("unshare: error {e}"))?;
    for (file, content) in [("setgroups", "deny".to_string()), ("uid_map", format!("{uid} {uid} 1")), ("gid_map", format!("{gid} {gid} 1"))] {
        std::fs::write(format!("/proc/self/{file}"), content)
            .map_err(|e| format!("este sistema no deja usar espacios de usuario a este binario ({file}: {e})"))?;
    }
    Ok(())
}

#[test]
fn userns_seal_takes_everything() {
    if !alone_for_threads() {
        return;
    }
    let (meminfo, mine, _theirs, region) = belongings();
    passes(move || {
        new_user_namespace()?;
        let sealed = seal(LIMITS).map_err(text)?;
        verify(&sealed).map_err(text)?;
        ordinary_work(meminfo, mine, region)?;
        expect("abrir", call("openat", [CWD, ptr(c"/etc/passwd"), 0, 0, 0]).err(), Some(k::EACCES))?;
        verify(&sealed).map_err(text)
    });
}

/// El tope de hilos lo cuenta el nucleo en el espacio de usuarios propio: llegado, crear otro es un
/// error y el proceso sigue.
#[test]
fn userns_the_number_of_threads_is_capped() {
    if !alone_for_threads() {
        return;
    }
    passes(|| {
        new_user_namespace()?;
        crate::seal::limit_tasks().map_err(text)?;
        let _ = apply(UNPRIVILEGED, LIMITS).map_err(text)?;
        crate::seal::check_tasks().map_err(text)?;
        for round in 0..2 {
            let gate = Arc::new((Mutex::new(false), Condvar::new()));
            let mut threads = Vec::new();
            let mut refused = false;
            while !refused && threads.len() < 2 * crate::MAX_TASKS as usize {
                let gate = gate.clone();
                let wait = move || drop(gate.1.wait_while(gate.0.lock().unwrap(), |open| !*open).unwrap());
                match std::thread::Builder::new().stack_size(64 << 10).spawn(wait) {
                    Ok(t) => threads.push(t),
                    Err(_) => refused = true,
                }
            }
            // Todos menos el que los crea.
            expect("hilos", (refused, threads.len() as u64), (true, crate::MAX_TASKS - 1))?;
            *gate.0.lock().unwrap() = true;
            gate.1.notify_all();
            threads.into_iter().for_each(|t| t.join().unwrap());
            expect("vuelta", round < 2, true)?;
        }
        Ok(())
    });
}

#[test]
fn userns_capabilities_hold_alone() {
    if !alone() {
        return;
    }
    passes(|| {
        new_user_namespace()?;
        let name = c"jaula";
        expect("antes", call("sethostname", [ptr(name), 5, 0, 0, 0]), Ok(0))?;
        let before = apply(0, LIMITS).map_err(text)?;
        expect("sin vaciar", check(layer::CAPABILITIES, &before).err().map(|e| e.what), Some("quedan capacidades"))?;
        let sealed = apply(layer::CAPABILITIES, LIMITS).map_err(text)?;
        expect("despues", call("sethostname", [ptr(name), 5, 0, 0, 0]).err(), Some(k::EPERM))?;
        for cap in 0..41 {
            expect("limite", prctl(k::PR_CAPBSET_READ, cap, 0), Ok(0))?;
        }
        verify_only(layer::CAPABILITIES, &sealed)
    });
}

/// Un tope heredado mas bajo que el que se pide se queda.
#[test]
fn a_lower_inherited_limit_stays() {
    if !alone() {
        return;
    }
    passes(|| {
        let low = k::rlimit64 { cur: 256, max: 256 };
        call("prlimit64", [0, k::RLIMIT_NOFILE, (&raw const low) as u64, 0, 0]).map_err(|e| e.to_string())?;
        let sealed = apply(layer::LIMITS, LIMITS).map_err(text)?;
        let mut now = k::rlimit64::default();
        call("prlimit64", [0, k::RLIMIT_NOFILE, 0, (&raw mut now) as u64, 0]).map_err(|e| e.to_string())?;
        expect("descriptores", (now.cur, now.max), (256, 256))?;
        verify_only(layer::LIMITS, &sealed)
    });
}

/// Pone un filtro ajeno que contesta a la llamada `name` sin hacerla: `errno` 0 es decir que si.
/// Con `only = (argumento, valor, igual)`, solo cuando el argumento es (o no es) `valor`.
fn lie(name: &str, only: Option<(u32, u64, bool)>, errno: i32) -> Result<(), String> {
    let insn = |code, jt, jf, k| Insn { code, jt, jf, k };
    let number = number(name).unwrap() as u32;
    let mut filter = vec![insn(0x20, 0, 0, 0)];
    match only {
        None => filter.push(insn(0x15, 0, 1, number)),
        Some((arg, value, equal)) => {
            filter.push(insn(0x15, 0, 3, number));
            filter.push(insn(0x20, 0, 0, 16 + 8 * arg));
            filter.push(insn(0x15, u8::from(!equal), u8::from(equal), value as u32));
        }
    }
    filter.push(insn(0x06, 0, 0, crate::seccomp::ERRNO | errno as u32));
    filter.push(insn(0x06, 0, 0, crate::seccomp::ALLOW));
    prctl(k::PR_SET_NO_NEW_PRIVS, 1, 0).map_err(|e| e.to_string())?;
    let program = k::sock_fprog { len: filter.len() as u16, filter: filter.as_ptr().cast() };
    // SAFETY: `program` describe `filter`, que vive durante la llamada.
    unsafe { sys::raw(k::SYS_SECCOMP, [k::SECCOMP_SET_MODE_FILTER, 0, (&raw const program) as u64, 0, 0]) }.map(drop).map_err(|e| e.to_string())
}

/// Una llamada a la que un filtro ajeno contesta sin hacerla, con lo que la prueba dice de ella.
type Lie<'a> = (&'a str, Option<(u32, u64, bool)>, i32);

/// Con el nucleo contestando en falso, `apply` falla diciendo que no ha quedado puesto.
fn noticed(layers: u8, lies: &[Lie], what: &str) -> Result<(), String> {
    for &(name, only, errno) in lies {
        lie(name, only, errno)?;
    }
    expect(lies[0].0, apply(layers, LIMITS).err().map(|e| e.what), Some(what))
}

/// Que una llamada acabe bien no demuestra nada.
#[test]
fn a_kernel_that_lies_is_noticed() {
    if !alone() {
        return;
    }
    let landlock = layer::NO_NEW_PRIVS | layer::LANDLOCK;
    let restrict = ("landlock_restrict_self", None, 0);
    passes(|| noticed(layer::NO_NEW_PRIVS | layer::SECCOMP, &[("seccomp", None, 0)], "el filtro que hay no es este"));
    // Solo al poner un limite (con uno nuevo), no al leerlo.
    passes(|| noticed(layer::LIMITS, &[("prlimit64", Some((2, 0, false)), 0)], "un limite no ha quedado como se puso"));
    passes(|| noticed(layer::DUMPABLE, &[("prctl", Some((0, k::PR_SET_DUMPABLE, true)), 0)], "sigue siendo volcable"));
    passes(|| noticed(landlock, &[restrict], "`/` sigue abriendose tras aplicarlo"));
    // Si `/` ya no se abria antes, que no se abra despues no prueba nada.
    passes(|| noticed(landlock, &[restrict, ("openat", None, k::EACCES)], "no se puede abrir `/` antes: no habria como comprobarlo"));
    // La consulta de la version (sin estructura) contesta 0.
    let version = ("landlock_create_ruleset", Some((0, 0, true)), 0);
    passes(|| noticed(landlock, &[version, restrict], "la ABI de Landlock es anterior a la minima"));
}

/// Una mitigacion que cada proceso decide y que no se ha puesto es un error.
#[test]
fn an_unset_mitigation_is_noticed() {
    if !alone() {
        return;
    }
    passes(|| {
        let per_process = [k::PR_SPEC_STORE_BYPASS, k::PR_SPEC_INDIRECT_BRANCH]
            .iter()
            .any(|&which| matches!(prctl(k::PR_GET_SPECULATION_CTRL, which, 0), Ok(s) if s as u64 & k::PR_SPEC_PRCTL != 0 && s as u64 & k::PR_SPEC_FORCE_DISABLE == 0));
        lie("prctl", Some((0, k::PR_SET_SPECULATION_CTRL, true)), 0)?;
        let error = apply(layer::SPECULATION, LIMITS).err().map(|e| e.step);
        expect("especulacion", error, per_process.then_some(Step::Speculation))
    });
}

/// `TSYNC` no puede con un hilo que ya tiene otro filtro: lo dice y no cambia nada.
#[test]
fn a_thread_that_cannot_be_synchronised_is_noticed() {
    if !alone() {
        return;
    }
    passes(|| {
        let (ready, is_ready) = mpsc::channel();
        let (stop, waiting) = mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            ready.send(lie("sethostname", None, k::EPERM)).unwrap();
            waiting.recv().is_ok()
        });
        is_ready.recv().unwrap()?;
        prctl(k::PR_SET_NO_NEW_PRIVS, 1, 0).map_err(|e| e.to_string())?;
        let error = install_filter().err().map(|e| e.what);
        drop(stop);
        expect("el otro hilo", other.join().ok(), Some(false))?;
        expect("sincronizar", error, Some("un hilo se ha quedado sin filtro"))
    });
}

#[test]
fn userns_lies_about_capabilities_are_noticed() {
    if !alone() {
        return;
    }
    let drops = [("capset", None, "quedan capacidades"), ("prctl", Some((0, k::PR_CAPBSET_DROP, true)), "queda algo en el conjunto limite")];
    for (name, only, what) in drops {
        passes(move || {
            new_user_namespace()?;
            noticed(layer::CAPABILITIES, &[(name, only, 0)], what)
        });
    }
}
