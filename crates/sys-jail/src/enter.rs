//! El lado del hijo: lo que un proceso marcado hace antes de `main`, con un solo hilo y sin haber
//! leido nada de fuera. Solo llamadas directas. Si algo no queda, el proceso acaba aqui.

use crate::launch::{CHANNEL_FD, STATUS_FD, ZONES_FD};
use crate::seal::{self, Error, Limits, Sealed, Step};
use crate::sys::{self, Failure, exit, prctl, write_file};
use sillar_sys_ffi::linux_jail as k;
use std::ffi::{CStr, c_int};
use std::fs::File;
use std::os::fd::FromRawFd;
use std::os::unix::fs::FileExt;
use std::sync::OnceLock;

/// La variable que marca a un proceso lanzado por [`crate::launch`]; su valor son los limites de
/// memoria, `datos,maximo`.
pub const MARK: &str = "SILLAR_SANDBOX";
const MARK_C: &CStr = c"SILLAR_SANDBOX";

/// Codigo de salida de un hijo que no ha podido aislarse.
const NOT_ISOLATED: u64 = 121;
/// Para que el nucleo, sin memoria, acabe antes con un proceso de paginas que con el navegador.
const OOM_SCORE_ADJ: &[u8] = b"300";

static SEALED: OnceLock<Sealed> = OnceLock::new();
static MEMINFO: OnceLock<File> = OnceLock::new();

/// Lo que se ve del aislamiento de este proceso.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// Es el primer proceso de su espacio de PID.
    pub pid_one: bool,
    pub no_new_privs: bool,
    /// Tiene un filtro `seccomp`.
    pub seccomp: bool,
    /// Lo puesto antes de `main`; `None` si este proceso no paso por [`enter_if_marked`].
    pub sealed: Option<Sealed>,
}

/// Se llama antes de `main`, desde `.init_array`. Sin la marca no hace nada; con ella vuelve solo
/// si el proceso ha quedado aislado y quien lo lanzo lo ha comprobado desde fuera.
pub fn enter_if_marked() {
    // SAFETY: cadena estatica acabada en cero; antes de `main` nadie cambia el entorno.
    let value = unsafe { k::getenv(MARK_C.as_ptr()) };
    if value.is_null() {
        return;
    }
    // Sin ser el primero de un espacio de PID no lo ha lanzado `launch`: no hay a quien contarlo.
    if k::getpid() != 1 {
        exit(NOT_ISOLATED);
    }
    // SAFETY: `getenv` da una cadena acabada en cero que sigue viva.
    let value = unsafe { CStr::from_ptr(value) }.to_bytes();
    if let Err(failure) = enter(value) {
        failure.report(STATUS_FD);
        exit(NOT_ISOLATED);
    }
}

fn parse_limits(value: &[u8]) -> Option<Limits> {
    let mut parts = value.split(|&b| b == b',').map(|p| std::str::from_utf8(p).ok()?.parse::<u64>().ok());
    let (data_bytes, data_ceiling) = (parts.next()??, parts.next()??);
    parts.next().is_none().then_some(Limits { data_bytes, data_ceiling })
}

fn enter(value: &[u8]) -> Result<(), Failure> {
    let limits = parse_limits(value).ok_or(Failure::new("la marca no dice los limites", 0))?;
    prctl(k::PR_SET_PDEATHSIG, 9, 0).map_err(Failure::at("morir con el navegador"))?;
    // Lo heredado no pasa a quien este proceso ejecutara (que ademas no puede).
    for (fd, what) in [(CHANNEL_FD, "el canal heredado"), (ZONES_FD, "las zonas heredadas")] {
        // SAFETY: solo numeros.
        unsafe { sys::raw(k::SYS_FCNTL, [fd, k::F_SETFD, k::FD_CLOEXEC, 0, 0]) }.map_err(Failure::at(what))?;
    }
    let meminfo = sys::open(c"/proc/meminfo", k::O_RDONLY).map_err(Failure::at("abrir /proc/meminfo"))?;
    // SAFETY: descriptor recien abierto y sin otro dueno.
    let _ = MEMINFO.set(unsafe { File::from_raw_fd(meminfo as c_int) });
    write_file(c"/proc/self/oom_score_adj", OOM_SCORE_ADJ).map_err(Failure::at("oom_score_adj"))?;
    empty_root()?;
    #[cfg(feature = "pruebas")]
    crate::trace::prepare().map_err(Failure::at("la traza de llamadas"))?;
    sys::no_fault_handlers().map_err(Failure::at("los avisos de fallo de memoria"))?;
    seal::limit_tasks().map_err(Failure::from)?;
    let sealed = seal::seal(limits).map_err(Failure::from)?;
    let _ = SEALED.set(sealed);
    wait_for_the_browser(STATUS_FD)
}

/// Cambia la raiz por un `tmpfs` vacio de solo lectura y suelta la anterior.
pub(crate) fn empty_root() -> Result<(), Failure> {
    const FLAGS: u64 = k::MS_NOSUID | k::MS_NODEV | k::MS_NOEXEC;
    let mount = |source: Option<&CStr>, target: &CStr, kind: Option<&CStr>, flags: u64, data: Option<&CStr>| {
        let ptr = |s: Option<&CStr>| s.map_or(0, |s| s.as_ptr() as u64);
        // SAFETY: cadenas acabadas en cero (o nulas, que `mount` admite en esos argumentos).
        unsafe { sys::raw(k::SYS_MOUNT, [ptr(source), target.as_ptr() as u64, ptr(kind), flags, ptr(data)]) }
    };
    let path = |number, a: &CStr, b: u64| {
        // SAFETY: cadena acabada en cero; `b` es otra igual o un numero, segun la llamada.
        unsafe { sys::raw(number, [a.as_ptr() as u64, b, 0, 0, 0]) }
    };
    mount(None, c"/", None, k::MS_REC | k::MS_PRIVATE, None).map_err(Failure::at("la raiz: hacer privados los montajes"))?;
    // Sobre `/proc`, que existe: ahi quedan la raiz nueva y, hasta soltarla, la vieja encima.
    mount(Some(c"tmpfs"), c"/proc", Some(c"tmpfs"), FLAGS, Some(c"size=4k,mode=0555")).map_err(Failure::at("la raiz: montar el tmpfs"))?;
    path(k::SYS_CHDIR, c"/proc", 0).map_err(Failure::at("la raiz: entrar en el tmpfs"))?;
    path(k::SYS_PIVOT_ROOT, c".", c".".as_ptr() as u64).map_err(Failure::at("la raiz: pivot_root"))?;
    path(k::SYS_UMOUNT2, c".", k::MNT_DETACH).map_err(Failure::at("la raiz: soltar la anterior"))?;
    path(k::SYS_CHDIR, c"/", 0).map_err(Failure::at("la raiz: entrar en ella"))?;
    mount(None, c"/", None, k::MS_REMOUNT | k::MS_BIND | k::MS_RDONLY | FLAGS, None).map_err(Failure::at("la raiz: dejarla de solo lectura"))?;
    Ok(())
}

/// Dice que esta listo y espera a que el navegador lo mire por fuera: hasta entonces no corre nada
/// mas. Si el navegador no contesta que si, el proceso acaba.
fn wait_for_the_browser(fd: u64) -> Result<(), Failure> {
    sys::write(fd, b"R").map_err(Failure::at("avisar al navegador"))?;
    let mut go = [0u8; 1];
    let n = sys::read(fd, &mut go).map_err(Failure::at("esperar al navegador"))?;
    if n != 1 || go != *b"G" {
        return Err(Failure::new("el navegador no ha dado paso", 0));
    }
    // SAFETY: solo numeros.
    unsafe { sys::raw(k::SYS_CLOSE, [fd, 0, 0, 0, 0]) }.map(drop).map_err(Failure::at("cerrar el aviso"))
}

/// El estado del proceso actual, aislado o no.
pub fn status() -> Status {
    Status {
        pid_one: k::getpid() == 1,
        no_new_privs: prctl(k::PR_GET_NO_NEW_PRIVS, 0, 0) == Ok(1),
        seccomp: prctl(k::PR_GET_SECCOMP, 0, 0) == Ok(k::SECCOMP_MODE_FILTER as i64),
        sealed: SEALED.get().copied(),
    }
}

/// Falla si este proceso no paso entero por la entrada o si algo de lo que se puede releer ya no
/// esta.
pub fn verify_entered() -> Result<Status, Error> {
    let fail = |what| Error { step: Step::Entry, what, errno: 0 };
    let now = status();
    let sealed = now.sealed.ok_or_else(|| fail("este proceso no se ha aislado antes de `main`"))?;
    if !now.pid_one {
        return Err(fail("no es el primero de su espacio de PID"));
    }
    seal::verify(&sealed)?;
    seal::check_tasks()?;
    Ok(now)
}

/// `/proc/meminfo`, por el descriptor abierto antes de aislarse. `None` si este proceso no se aislo.
pub fn read_meminfo() -> Option<std::io::Result<String>> {
    let file = MEMINFO.get()?;
    let mut buf = vec![0u8; 8192];
    Some(file.read_at(&mut buf, 0).map(|n| String::from_utf8_lossy(&buf[..n]).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;

    /// Sin el paso del navegador no se sigue: ni con otra respuesta ni si se va sin contestar.
    #[test]
    fn nothing_goes_on_until_the_browser_says_so() {
        for (answer, goes) in [(&b"G"[..], true), (b"X", false), (b"", false)] {
            let (mut browser, child) = UnixStream::pair().unwrap();
            browser.write_all(answer).unwrap();
            browser.shutdown(std::net::Shutdown::Write).unwrap();
            // El descriptor pasa a ser de `wait_for_the_browser`, que lo cierra si sigue.
            let fd = child.into_raw_fd();
            assert_eq!(wait_for_the_browser(fd as u64).is_ok(), goes, "{answer:?}");
            if !goes {
                // SAFETY: sigue abierto y sin otro dueno.
                drop(unsafe { UnixStream::from_raw_fd(fd) });
            }
            let mut said = Vec::new();
            browser.read_to_end(&mut said).unwrap();
            assert_eq!(said, b"R");
        }
    }

    #[test]
    fn the_mark_says_the_limits() {
        assert_eq!(parse_limits(b"10,20"), Some(Limits { data_bytes: 10, data_ceiling: 20 }));
        for bad in [&b""[..], b"10", b"10,", b",20", b"10,20,30", b"-1,2", b"a,b", b"1"] {
            assert_eq!(parse_limits(bad), None, "{bad:?}");
        }
    }
}
