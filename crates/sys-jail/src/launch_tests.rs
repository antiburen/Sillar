//! La comprobacion desde fuera contra hijos aislados a medias de verdad, y un binario sin entrada.
//!
//! Las que empiezan por `userns_` necesitan poder usar espacios de usuario (ver `sealed_tests`).

use crate::enter::empty_root;
use crate::launch::{NAMESPACES, Spawn, launch, map_identity, spawn_in};
use crate::seal::{Limits, apply, layer};
use crate::sys::{self, Failure, exit};
use crate::{child::Child, outside};
use sillar_sys_ffi::{linux, linux_jail as k};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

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
}

/// Este binario no lleva la entrada de antes de `main`: su hijo corre `main` sin aislarse y
/// `launch` no lo da por bueno.
#[test]
fn userns_a_child_that_never_isolates_is_not_launched() {
    let (channel, _other) = UnixStream::pair().unwrap();
    let spawn = Spawn { args: vec!["--exact".into(), "ninguna".into()], env: Vec::new(), memory_limit: 1 << 30, channel: channel.into() };
    let error = launch(spawn).unwrap_err().to_string();
    assert_eq!(error, "aislamiento: el hijo ha acabado antes de aislarse (codigo 0)");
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
