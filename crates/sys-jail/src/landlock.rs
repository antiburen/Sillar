//! Landlock sin ninguna regla: todo lo que la version del nucleo sabe negar queda negado.

use crate::seal::{Error, Step};
use crate::sys;
use sillar_sys_ffi::linux_jail as k;

/// La ABI de Linux 5.13 y 5.15: la minima admitida.
const MIN_ABI: u32 = 1;

fn fail(what: &'static str, errno: i32) -> Error {
    Error { step: Step::Landlock, what, errno }
}

/// La version de la ABI de Landlock de este nucleo. Error si no lo tiene o esta apagado.
pub fn landlock_abi() -> Result<u32, Error> {
    // SAFETY: con `LANDLOCK_CREATE_RULESET_VERSION` los punteros han de ser nulos y no se leen.
    let v = unsafe { sys::raw(k::SYS_LANDLOCK_CREATE_RULESET, [0, 0, k::LANDLOCK_CREATE_RULESET_VERSION, 0, 0]) };
    v.map(|v| v as u32).map_err(|e| fail("este nucleo no tiene Landlock o esta apagado", e))
}

/// Los derechos que la ABI `abi` sabe manejar, y cuantos bytes de la estructura conoce.
fn rights(abi: u32) -> (k::landlock_ruleset_attr, u64) {
    // Archivos: 13 derechos en la ABI 1; `REFER` en la 2, `TRUNCATE` en la 3, `IOCTL_DEV` en la 5.
    let fs = match abi {
        0 | 1 => 0x1fff,
        2 => 0x3fff,
        3 | 4 => 0x7fff,
        _ => 0xffff,
    };
    // TCP (`bind` y `connect`) desde la 4; sockets abstractos y senales ajenas desde la 6.
    let net = if abi >= 4 { 3 } else { 0 };
    let scoped = if abi >= 6 { 3 } else { 0 };
    let size = match abi {
        0..=3 => 8,
        4 | 5 => 16,
        _ => 24,
    };
    (k::landlock_ruleset_attr { handled_access_fs: fs, handled_access_net: net, scoped }, size)
}

/// Si se puede abrir `/` para listarlo: la prueba de que Landlock manda.
fn open_root() -> Result<(), i32> {
    const AT_FDCWD: u64 = -100i64 as u64;
    const O_CLOEXEC: u64 = 0o2000000;
    // SAFETY: la ruta es una cadena estatica acabada en cero.
    let fd = unsafe { sys::raw(k::SYS_OPENAT, [AT_FDCWD, c"/".as_ptr() as u64, O_CLOEXEC, 0, 0]) }?;
    // SAFETY: descriptor recien abierto y sin otro dueno.
    unsafe { sys::raw(k::SYS_CLOSE, [fd as u64, 0, 0, 0, 0]) }.map(drop)
}

/// Encierra el hilo que llama (y lo que cree) en un dominio sin reglas. Exige `no_new_privs`.
/// Devuelve la ABI con la que se ha hecho.
pub(crate) fn restrict() -> Result<u32, Error> {
    let abi = landlock_abi()?;
    if abi < MIN_ABI {
        return Err(fail("la ABI de Landlock es anterior a la minima", 0));
    }
    let (attr, size) = rights(abi);
    open_root().map_err(|e| fail("no se puede abrir `/` antes: no habria como comprobarlo", e))?;
    // SAFETY: `attr` es legible durante al menos `size` bytes (su tamano completo es 24).
    let ruleset = unsafe { sys::raw(k::SYS_LANDLOCK_CREATE_RULESET, [(&raw const attr) as u64, size, 0, 0, 0]) }
        .map_err(|e| fail("crear el conjunto de reglas", e))? as u64;
    // SAFETY: solo numeros.
    let applied = unsafe { sys::raw(k::SYS_LANDLOCK_RESTRICT_SELF, [ruleset, 0, 0, 0, 0]) };
    // SAFETY: descriptor recien creado y sin otro dueno.
    let closed = unsafe { sys::raw(k::SYS_CLOSE, [ruleset, 0, 0, 0, 0]) };
    applied.map_err(|e| fail("aplicar el dominio", e))?;
    closed.map_err(|e| fail("cerrar el conjunto de reglas", e))?;
    match open_root() {
        Err(k::EACCES) => Ok(abi),
        Err(e) => Err(fail("`/` falla por otra cosa tras aplicarlo", e)),
        Ok(()) => Err(fail("`/` sigue abriendose tras aplicarlo", 0)),
    }
}

#[cfg(test)]
mod tests {
    use super::rights;

    /// Lo que se pide a cada version, hasta una que aun no existe.
    #[test]
    fn each_abi_asks_for_what_it_knows() {
        let seen: Vec<_> = (1..=9).map(rights).map(|(a, size)| (a.handled_access_fs, a.handled_access_net, a.scoped, size)).collect();
        let expected = [
            (0x1fff, 0, 0, 8),
            (0x3fff, 0, 0, 8),
            (0x7fff, 0, 0, 8),
            (0x7fff, 3, 0, 16),
            (0xffff, 3, 0, 16),
            (0xffff, 3, 3, 24),
            (0xffff, 3, 3, 24),
            (0xffff, 3, 3, 24),
            (0xffff, 3, 3, 24),
        ];
        assert_eq!(seen, expected);
    }
}
