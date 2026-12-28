//! La comprobacion desde fuera contra hijos aislados a medias de verdad, y un binario sin entrada.
//!
//! Las que empiezan por `userns_` necesitan poder usar espacios de usuario (ver `sealed_tests`).

use crate::enter::empty_root;
use crate::launch::{NAMESPACES, Spawn, detached, launch, map_identity, spawn_in};
use crate::seal::{Limits, apply, layer, limit_tasks};
use crate::sealed_tests::{alone, passes};
use crate::sys::{self, Failure, exit};
use crate::{
    child::{Child, SIGNALED},
    outside,
};
use sillar_sys_ffi::{linux, linux_jail as k};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::sync::mpsc;

const LIMITS: Limits = Limits { data_bytes: 2 << 30, data_ceiling: 4 << 30 };

/// Estos hijos no hacen `execve`, asi que su memoria sigue siendo del espacio de usuarios de quien
/// los mira: si dejaran de ser volcables no se les podria mirar. Van sin esa capa, y que se vea
/// volcable (lo ultimo que se mira) quiere decir que lo demas ha pasado. Lo completo, con `execve`,
/// lo prueba `sillar-sys`.
const LAYERS: u8 = layer::ALL & !layer::DUMPABLE;
const PASSES: &str = "es volcable";

/// Como queda la raiz del hijo de prueba.
#[derive(Clone, Copy)]
enum Root {
    Kept,
    Empty,
    /// La nueva, pero con algo dentro.
    Littered,
}

/// Deja algo en la raiz nueva: la hace escribible, crea una carpeta y la vuelve a cerrar.
fn litter() -> Result<(), Failure> {
    let flags = k::MS_REMOUNT | k::MS_BIND | k::MS_NOSUID | k::MS_NODEV | k::MS_NOEXEC;
    let remount = |flags| {
        // SAFETY: cadena estatica; los demas punteros son nulos, que `mount` admite al remontar.
        unsafe { sys::raw(k::SYS_MOUNT, [0, c"/".as_ptr() as u64, 0, flags, 0]) }.map_err(Failure::at("remontar"))
    };
    remount(flags)?;
    std::fs::create_dir("/resto").map_err(|e| Failure::new("crear", e.raw_os_error().unwrap_or(0)))?;
    remount(flags | k::MS_RDONLY).map(drop)
}

/// Un hijo en los espacios `flags` que se aisla a medias (con la raiz `root` y las capas `layers`)
/// y espera. Da lo que la comprobacion desde fuera dice de el.
fn seen(flags: u64, root: Root, layers: u8) -> Result<(), String> {
    seen_with(flags, root, layers, true)
}

/// Como [`seen`], poniendo o no el tope de hilos.
fn seen_with(flags: u64, root: Root, layers: u8, tasks: bool) -> Result<(), String> {
    let uid = format!("{0} {0} 1", linux::geteuid());
    let gid = format!("{0} {0} 1", k::getgid());
    let (mine, theirs) = UnixStream::pair().unwrap();
    let fd = theirs.as_raw_fd() as u64;
    let body = || {
        let result = map_identity(uid.as_bytes(), gid.as_bytes())
            .and_then(|()| match root {
                Root::Kept => Ok(()),
                Root::Empty => empty_root(),
                Root::Littered => empty_root().and_then(|()| litter()),
            })
            .and_then(|()| if tasks { limit_tasks().map_err(Failure::from) } else { Ok(()) })
            .and_then(|()| apply(layers, LIMITS).map(drop).map_err(Failure::from));
        match result {
            Ok(()) => {
                let _ = sys::write(fd, b"R");
            }
            Err(f) => {
                let _ = sys::write(fd, f.text().as_bytes());
                exit(1);
            }
        }
        // Parado hasta que lo maten.
        let _ = sys::read(fd, &mut [0]);
        loop {
            std::hint::spin_loop();
        }
    };
    // SAFETY: `body` solo hace llamadas directas; los textos se hicieron antes.
    let (pid, pidfd) = unsafe { spawn_in(flags, body) }.map_err(|e| format!("clone: error {e}"))?;
    let child = Child::new(pid, pidfd, 0);
    drop(theirs);
    let mut said = [0u8; 256];
    let n = (&mine).read(&mut said).unwrap();
    assert_eq!(&said[..n], b"R", "el hijo no llega a aislarse: {}", String::from_utf8_lossy(&said[..n]));
    let result = outside::check(pid);
    drop(child);
    result
}

fn err(what: &str) -> Result<(), String> {
    Err(what.into())
}

#[test]
fn userns_the_whole_isolation_passes() {
    assert_eq!(seen(NAMESPACES, Root::Empty, LAYERS), err(PASSES));
}

#[test]
fn userns_a_missing_namespace_is_seen_from_outside() {
    for (flag, name) in [(k::CLONE_NEWNET, "net"), (k::CLONE_NEWIPC, "ipc"), (k::CLONE_NEWUTS, "uts"), (k::CLONE_NEWCGROUP, "cgroup")] {
        assert_eq!(seen(NAMESPACES & !flag, Root::Empty, LAYERS), Err(format!("comparte el espacio de nombres `{name}`")));
    }
    assert_eq!(seen(NAMESPACES & !k::CLONE_NEWPID, Root::Empty, LAYERS), err("no es el primero de su espacio de PID"));
    // Sin espacio de montajes propio no puede ni cambiar la raiz.
    assert_eq!(seen(NAMESPACES & !k::CLONE_NEWNS, Root::Kept, LAYERS), err("comparte el espacio de nombres `mnt`"));
}

#[test]
fn userns_a_missing_layer_is_seen_from_outside() {
    assert_eq!(seen(NAMESPACES, Root::Kept, LAYERS), err("no tiene un solo montaje"));
    assert_eq!(seen(NAMESPACES, Root::Littered, LAYERS), err("su raiz no esta vacia"));
    let without = |l| seen(NAMESPACES, Root::Empty, LAYERS & !l);
    assert_eq!(without(layer::CAPABILITIES), err("le quedan capacidades (CapPrm)"));
    assert_eq!(without(layer::SECCOMP), err("sin filtro seccomp"));
    assert_eq!(seen(NAMESPACES, Root::Empty, layer::CAPABILITIES), err("sin no_new_privs"));
    assert_eq!(seen_with(NAMESPACES, Root::Empty, LAYERS, false), err("sin tope de hilos"));
}

/// Este binario no lleva la entrada de antes de `main`: su hijo corre `main` sin aislarse y
/// `launch` no lo da por bueno.
#[test]
fn userns_a_child_that_never_isolates_is_not_launched() {
    let error = launch(spawn("ninguna")).unwrap_err().to_string();
    assert_eq!(error, NEVER_ISOLATED);
}

/// Lo que se dice de un hijo de este binario que acaba sin aislarse.
const NEVER_ISOLATED: &str = "aislamiento: el hijo ha acabado antes de aislarse (codigo 0)";
const SILENT: &str = "SILLAR_JAIL_SILENT";

/// Un hijo que corre la prueba `test` de este binario, que no lleva la entrada.
fn spawn(test: &str) -> Spawn {
    let (channel, _other) = UnixStream::pair().unwrap();
    Spawn {
        args: vec!["--exact".into(), test.into()],
        env: vec![(SILENT.into(), "1".into())],
        memory_limit: 1 << 30,
        channel: channel.into(),
        zones: std::fs::File::open("/dev/null").unwrap().into(),
    }
}

/// Solo como hijo: ni avisa ni acaba.
#[test]
fn silent_child() {
    if std::env::var_os(SILENT).is_some() {
        std::thread::sleep(std::time::Duration::from_secs(600));
    }
}

fn silent() -> Spawn {
    spawn("launch_tests::silent_child")
}

/// Si ya corre algun hijo callado de este proceso.
fn a_silent_child_runs() -> bool {
    let parent = format!("PPid:\t{}", std::process::id());
    std::fs::read_dir("/proc").unwrap().flatten().any(|d| {
        std::fs::read_to_string(d.path().join("status")).is_ok_and(|s| s.lines().any(|l| l == parent))
            && std::fs::read_to_string(d.path().join("cmdline")).is_ok_and(|c| c.contains("silent_child"))
    })
}

#[test]
fn userns_a_silent_child_delays_nobody() {
    if !alone() {
        return;
    }
    let (done, first) = mpsc::channel();
    std::thread::spawn(move || done.send(launch(silent()).map(drop).map_err(|e| e.to_string())));
    while !a_silent_child_runs() {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(launch(spawn("ninguna")).unwrap_err().to_string(), NEVER_ISOLATED);
    assert!(first.try_recv().is_err(), "el segundo ha esperado al primero");
}

#[test]
fn userns_a_detached_launch_does_not_wait_and_kills_a_silent_child() {
    if !alone() {
        return;
    }
    let child = detached(silent(), 4).unwrap();
    assert_eq!(child.wait(Some(std::time::Duration::ZERO)).unwrap(), None, "vuelve sin esperar");
    assert_eq!(child.wait(Some(std::time::Duration::from_secs(600))).unwrap(), Some(SIGNALED + 9));
}

/// Con `SIGCHLD` ignorada, heredada de quien arranco el navegador, el nucleo recogeria solo a los
/// hijos.
#[test]
fn userns_an_inherited_ignored_sigchld_is_undone() {
    if !alone() {
        return;
    }
    sys::set_disposition(k::SIGCHLD, true).unwrap();
    assert_eq!(launch(spawn("ninguna")).unwrap_err().to_string(), NEVER_ISOLATED);
    assert_eq!(sys::disposition(k::SIGCHLD).unwrap().handler, k::SIG_DFL);
}

/// Como administrador (aqui, el de un espacio de usuarios propio) no se lanza nada.
#[test]
fn userns_the_administrator_is_not_isolated() {
    if !alone() {
        return;
    }
    passes(|| {
        let (uid, gid) = (linux::geteuid(), k::getgid());
        // SAFETY: solo numeros; el proceso tiene un solo hilo.
        unsafe { sys::raw(k::SYS_UNSHARE, [k::CLONE_NEWUSER, 0, 0, 0, 0]) }.map_err(|e| format!("unshare: error {e}"))?;
        for (file, content) in [("setgroups", "deny".to_string()), ("uid_map", format!("0 {uid} 1")), ("gid_map", format!("0 {gid} 1"))] {
            std::fs::write(format!("/proc/self/{file}"), content).map_err(|e| format!("{file}: {e}"))?;
        }
        let error = launch(spawn("ninguna")).map(drop).map_err(|e| e.to_string()).err().unwrap_or_default();
        if error.contains("administrador") { Ok(()) } else { Err(format!("como administrador: {error:?}")) }
    });
}

/// Dentro no se puede crear otro espacio de usuarios, ni siquiera antes del filtro.
#[test]
fn userns_no_other_user_namespace_can_be_made_inside() {
    const ENOSPC: u32 = 28;
    let uid = format!("{0} {0} 1", linux::geteuid());
    let gid = format!("{0} {0} 1", k::getgid());
    let body = || {
        if map_identity(uid.as_bytes(), gid.as_bytes()).is_err() {
            exit(200);
        }
        // SAFETY: solo numeros.
        let made = unsafe { sys::raw(k::SYS_UNSHARE, [k::CLONE_NEWUSER, 0, 0, 0, 0]) };
        exit(made.err().unwrap_or(0) as u64);
    };
    // SAFETY: `body` solo hace llamadas directas; los textos se hicieron antes.
    let (pid, pidfd) = unsafe { spawn_in(NAMESPACES, body) }.unwrap();
    assert_eq!(Child::new(pid, pidfd, 0).wait(None).unwrap(), Some(ENOSPC));
}

/// Lo que el hijo escribe en el aviso lleva la capa.
#[test]
fn a_failed_step_names_its_layer() {
    let error = crate::Error { step: crate::Step::Landlock, what: "aplicar el dominio", errno: 1 };
    assert_eq!(Failure::from(error).text(), "Landlock: aplicar el dominio (1)");
    let (mut read, write) = UnixStream::pair().unwrap();
    Failure::from(error).report(write.as_raw_fd() as u64);
    drop(write);
    let mut said = Vec::new();
    read.read_to_end(&mut said).unwrap();
    assert_eq!(said, b"F\x01\0\0\0Landlock: aplicar el dominio");
    // Un texto que no cabe se corta.
    let long: &'static str = String::leak("x".repeat(1000));
    let (mut read, write) = UnixStream::pair().unwrap();
    Failure::new(long, 0).report(write.as_raw_fd() as u64);
    drop(write);
    let mut said = Vec::new();
    read.read_to_end(&mut said).unwrap();
    assert_eq!(said.len(), 256);
}

// ----------------------------------------------------------------- cada capa sola

#[cfg(target_arch = "x86_64")]
mod nr {
    pub(super) const SOCKET: i64 = 41;
    pub(super) const CONNECT: i64 = 42;
    pub(super) const KILL: i64 = 62;
    pub(super) const PTRACE: i64 = 101;
    pub(super) const GETDENTS64: i64 = 217;
    pub(super) const PROCESS_VM_READV: i64 = 310;
}
#[cfg(target_arch = "aarch64")]
mod nr {
    pub(super) const SOCKET: i64 = 198;
    pub(super) const CONNECT: i64 = 203;
    pub(super) const KILL: i64 = 129;
    pub(super) const PTRACE: i64 = 117;
    pub(super) const GETDENTS64: i64 = 61;
    pub(super) const PROCESS_VM_READV: i64 = 270;
}

fn raw(number: i64, args: [u64; 5]) -> Result<u64, i32> {
    // SAFETY: las sondas pasan numeros o punteros a datos suyos que viven durante la llamada.
    unsafe { sys::raw(number as _, args) }.map(|n| n as u64)
}

/// Un hijo en sus espacios, con su identidad y ninguna otra capa, que hace `probe` sin reservar
/// memoria. Da lo que diga que no ha aguantado, o `aguanta`.
fn held_by(probe: impl FnOnce() -> Result<(), &'static str>) -> String {
    let uid = format!("{0} {0} 1", linux::geteuid());
    let gid = format!("{0} {0} 1", k::getgid());
    let (mine, theirs) = UnixStream::pair().unwrap();
    let fd = theirs.as_raw_fd() as u64;
    let body = || {
        let result = map_identity(uid.as_bytes(), gid.as_bytes()).map_err(|_| "no hay espacio de usuarios").and_then(|()| probe());
        let _ = sys::write(fd, result.err().unwrap_or("aguanta").as_bytes());
        exit(0);
    };
    // SAFETY: `body` solo hace llamadas directas; los textos se hicieron antes.
    let (pid, pidfd) = unsafe { spawn_in(NAMESPACES, body) }.unwrap();
    let child = Child::new(pid, pidfd, 0);
    drop(theirs);
    let mut said = String::new();
    (&mine).read_to_string(&mut said).unwrap();
    assert_eq!(child.wait(None).unwrap(), Some(0), "{said}");
    said
}

fn open_at_root(path: &std::ffi::CStr, flags: u64) -> Result<u64, i32> {
    const CWD: u64 = -100i64 as u64;
    raw(k::SYS_OPENAT, [CWD, path.as_ptr() as u64, flags, 0o600, 0])
}

/// Si en `/` no hay mas que `.` y `..`.
fn root_is_empty() -> bool {
    let mut entries = [0u8; 512];
    let Ok(dir) = open_at_root(c"/", 0) else { return false };
    let Ok(len) = raw(nr::GETDENTS64, [dir, entries.as_mut_ptr() as u64, entries.len() as u64, 0, 0]) else { return false };
    // `struct linux_dirent64`: el largo de la entrada en el byte 16 y el nombre desde el 19.
    let mut at = 0;
    while at < len as usize {
        let step = usize::from(u16::from_ne_bytes([entries[at + 16], entries[at + 17]]));
        let name = &entries[at + 19..at + step.max(19)];
        if !name.starts_with(b".\0") && !name.starts_with(b"..\0") {
            return false;
        }
        at += step.max(19);
    }
    true
}

/// Solo la raiz vacia, sin Landlock ni filtro: no queda nada que abrir ni donde crear.
#[test]
fn userns_the_empty_root_holds_alone() {
    const ENOENT: i32 = 2;
    const EROFS: i32 = 30;
    let said = held_by(|| {
        empty_root().map_err(|_| "no se puede vaciar la raiz")?;
        if open_at_root(c"/etc/passwd", 0) != Err(ENOENT) {
            return Err("/etc/passwd");
        }
        // Si la raiz vieja siguiera montada encima de la nueva, subiendo desde `/` se entraria en ella.
        if open_at_root(c"/../etc/passwd", 0) != Err(ENOENT) {
            return Err("/../etc/passwd");
        }
        if open_at_root(c"/proc", 0) != Err(ENOENT) {
            return Err("/proc");
        }
        if !root_is_empty() {
            return Err("listar /");
        }
        // `O_WRONLY | O_CREAT`.
        if open_at_root(c"/nuevo", 0o101) != Err(EROFS) {
            return Err("crear un archivo");
        }
        Ok(())
    });
    assert_eq!(said, "aguanta");
}

/// Solo los espacios de nombres: ni la red del equipo, ni los sockets abstractos de quien lanza, ni
/// sus procesos.
#[test]
fn userns_the_namespaces_hold_alone() {
    const ESRCH: i32 = 3;
    const ENETUNREACH: i32 = 101;
    const ECONNREFUSED: i32 = 111;
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();
    let name = format!("sillar-espacios-{}", std::process::id());
    let _unix = std::os::unix::net::UnixListener::bind_addr(&SocketAddr::from_abstract_name(&name).unwrap()).unwrap();
    // `struct sockaddr_in` y `struct sockaddr_un` con nombre abstracto.
    let mut inet = [0u8; 16];
    inet[..2].copy_from_slice(&2u16.to_ne_bytes());
    inet[2..4].copy_from_slice(&port.to_be_bytes());
    inet[4..8].copy_from_slice(&[127, 0, 0, 1]);
    let mut unix = [&1u16.to_ne_bytes()[..], &[0], name.as_bytes()].concat();
    let unix_len = unix.len() as u64;
    unix.resize(110, 0);
    let canary = u64::from(std::process::id());
    let mut byte = 0u8;
    // `struct iovec`: lo que se pide leer del canario, y donde.
    let io = [(&raw mut byte) as u64, 1];
    let connect = |family: u64, address: &[u8], len: u64| {
        // `SOCK_STREAM`.
        let socket = raw(nr::SOCKET, [family, 1, 0, 0, 0])?;
        raw(nr::CONNECT, [socket, address.as_ptr() as u64, len, 0, 0])
    };
    let said = held_by(|| {
        if connect(2, &inet, 16) != Err(ENETUNREACH) {
            return Err("conectar a 127.0.0.1");
        }
        if connect(1, &unix, unix_len) != Err(ECONNREFUSED) {
            return Err("conectar al socket abstracto");
        }
        // La senal 0: solo pregunta si se podria.
        if raw(nr::KILL, [canary, 0, 0, 0, 0]) != Err(ESRCH) {
            return Err("senal 0 al canario");
        }
        // `PTRACE_ATTACH`.
        if raw(nr::PTRACE, [16, canary, 0, 0, 0]) != Err(ESRCH) {
            return Err("ptrace al canario");
        }
        // Con seis argumentos (el ultimo, `flags`, cero).
        // SAFETY: cada `iovec` apunta a `byte`, que vive durante la llamada.
        let read = unsafe { linux::syscall(nr::PROCESS_VM_READV as _, canary, io.as_ptr(), 1u64, io.as_ptr(), 1u64, 0u64) };
        if read != -1 || std::io::Error::last_os_error().raw_os_error() != Some(ESRCH) {
            return Err("leer la memoria del canario");
        }
        Ok(())
    });
    assert_eq!(said, "aguanta");
}
