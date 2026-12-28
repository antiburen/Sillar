use std::fs::Permissions;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::PathBuf;

use super::*;
use crate::prim::hkdf_expand;

/// Una carpeta de perfil recien creada, que se borra al soltarla.
struct Dir(PathBuf);

impl Dir {
    fn new() -> Dir {
        let dir = std::env::temp_dir().join(format!("sillar-llave-{:016x}", sillar_sys::random::u64().unwrap()));
        std::fs::create_dir(&dir).unwrap();
        Dir(dir)
    }

    fn key(&self) -> PathBuf {
        self.0.join(DIR).join(FILE)
    }

    fn mark(&self) -> PathBuf {
        self.0.join(MARK)
    }

    fn open(&self) -> Result<ProfileKey, Unusable> {
        ProfileKey::open(&self.0)
    }

    /// Todo lo que hay, con sus permisos y su contenido.
    fn snapshot(&self) -> Vec<(PathBuf, u32, Vec<u8>)> {
        let mut out = Vec::new();
        let mut todo = vec![self.0.clone()];
        while let Some(dir) = todo.pop() {
            for e in std::fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                let meta = std::fs::symlink_metadata(&path).unwrap();
                if meta.is_dir() {
                    todo.push(path.clone());
                }
                let data = if meta.is_file() { std::fs::read(&path).unwrap_or_default() } else { Vec::new() };
                out.push((path, meta.permissions().mode(), data));
            }
        }
        out.sort();
        out
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn mode(path: &std::path::Path) -> u32 {
    std::fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

fn chmod(path: &std::path::Path, mode: u32) {
    std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

/// No se puede usar y en el perfil no ha cambiado nada.
fn refused(dir: &Dir) -> Unusable {
    let before = dir.snapshot();
    let why = dir.open().err().expect("se ha abierto");
    assert_eq!(dir.snapshot(), before, "{why}");
    why
}

fn denied(why: &Unusable) -> bool {
    matches!(why, Unusable::Io(e) if e.kind() == io::ErrorKind::PermissionDenied)
}

#[test]
fn created_private_once_and_read_again() {
    let dir = Dir::new();
    let first = dir.open().unwrap();
    assert_eq!((mode(&dir.0.join(DIR)), mode(&dir.key()), mode(&dir.mark())), (0o700, 0o600, 0o600));
    let key = std::fs::read(dir.key()).unwrap();
    assert!(key.len() == 32 && key != [0; 32] && first.key.bytes()[..] == key[..]);
    assert_eq!(dir.snapshot().len(), 3, "queda un temporal");
    let sealed = first.seal(b"secreto del perfil", b"tipo").unwrap();
    drop(first);
    assert_eq!(dir.open().unwrap().unseal(&sealed, b"tipo").unwrap(), b"secreto del perfil");
    assert_eq!(std::fs::read(dir.key()).unwrap(), key);
    // Otro perfil, otra clave.
    let other = Dir::new();
    let other_key = other.open().unwrap();
    assert!(other_key.unseal(&sealed, b"tipo").is_err());
    assert_ne!(std::fs::read(other.key()).unwrap(), key);
}

#[test]
fn many_starts_at_once_end_with_the_same_key() {
    for _ in 0..8 {
        let dir = Dir::new();
        let barrier = std::sync::Barrier::new(8);
        let ids: Vec<[u8; ID]> = std::thread::scope(|s| {
            let started: Vec<_> = (0..8)
                .map(|_| {
                    s.spawn(|| {
                        barrier.wait();
                        dir.open().unwrap().id
                    })
                })
                .collect();
            started.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
        assert_eq!(dir.snapshot().len(), 3);
    }
}

#[test]
fn sealed_data_is_authenticated_and_never_repeats() {
    let dir = Dir::new();
    let key = dir.open().unwrap();
    for plain in [&b""[..], b"x", &[7; 100_000]] {
        let (a, b) = (key.seal(plain, b"e").unwrap(), key.seal(plain, b"e").unwrap());
        assert_eq!(a.len(), HEADER + plain.len() + TAG);
        assert_eq!((&a[..4], a[4], a[5], &a[6..14]), (&MAGIC[..], 1, 1, &key.id[..]));
        assert_ne!(a[14..HEADER], b[14..HEADER], "misma sal");
        assert_ne!(a[HEADER..], b[HEADER..]);
        assert_eq!(key.unseal(&a, b"e").unwrap(), plain);
        assert_eq!(key.unseal(&b, b"e").unwrap(), plain);
    }
    let sealed = key.seal(b"abcdef", b"e").unwrap();
    for at in 0..sealed.len() {
        let mut bad = sealed.clone();
        bad[at] ^= 1;
        assert!(key.unseal(&bad, b"e").is_err(), "byte {at}");
    }
    for n in 0..sealed.len() {
        assert!(key.unseal(&sealed[..n], b"e").is_err(), "cortado en {n}");
    }
    assert!(key.unseal(&[&sealed[..], b"\0"].concat(), b"e").is_err());
    assert!(key.unseal(&sealed, b"").is_err() && key.unseal(&sealed, b"f").is_err());
}

#[test]
fn derivation_is_hkdf_expand() {
    let (key, mut out) = ([9u8; 32], [0u8; 32]);
    derive(&key, b"etiqueta ", b"contexto", &mut out);
    assert_eq!(out[..], hkdf_expand(HashKind::Sha256, &key, b"etiqueta contexto", 32).unwrap()[..]);
}

#[test]
fn a_missing_key_is_not_replaced() {
    let dir = Dir::new();
    drop(dir.open().unwrap());
    std::fs::remove_file(dir.key()).unwrap();
    assert!(matches!(refused(&dir), Unusable::Lost));
    std::fs::remove_dir(dir.0.join(DIR)).unwrap();
    assert!(matches!(refused(&dir), Unusable::Lost));
}

#[test]
fn sealed_data_without_key_or_mark_gets_no_new_key() {
    // Como lo guarda el perfil (`SILP`), como lo guarda la red (`SILN`, en `red/`).
    for (name, head) in [("historial.bin", &b"SILP\x01\0\x01"[..]), ("red/cookies.bin", b"SILN\x01")] {
        let dir = Dir::new();
        let sealed = dir.open().unwrap().seal(b"de antes", b"").unwrap();
        std::fs::create_dir_all(dir.0.join("red")).unwrap();
        std::fs::write(dir.0.join(name), [head, &sealed].concat()).unwrap();
        let aside = Dir::new();
        std::fs::rename(dir.0.join(DIR), aside.0.join(DIR)).unwrap();
        std::fs::rename(dir.mark(), aside.0.join(MARK)).unwrap();
        assert!(matches!(refused(&dir), Unusable::Lost), "{name}");
        // Al volver la clave, lo de antes.
        std::fs::rename(aside.0.join(DIR), dir.0.join(DIR)).unwrap();
        assert_eq!(dir.open().unwrap().unseal(&sealed, b"").unwrap(), b"de antes");
    }
    // Lo que no esta sellado con una clave no impide tener una.
    let dir = Dir::new();
    std::fs::write(dir.0.join("ajustes.bin"), b"SILP\x01\0\0SLL").unwrap();
    symlink("/dev/zero", dir.0.join("enlace")).unwrap();
    assert!(dir.open().is_ok());
}

#[test]
fn another_key_in_its_place_is_not_used() {
    let dir = Dir::new();
    drop(dir.open().unwrap());
    std::fs::write(dir.key(), [1u8; 32]).unwrap();
    assert!(matches!(refused(&dir), Unusable::Changed));
}

#[test]
fn a_damaged_key_or_mark_is_left_as_it_is() {
    for len in [0, 31, 33, 4096] {
        let dir = Dir::new();
        drop(dir.open().unwrap());
        std::fs::write(dir.key(), vec![1u8; len]).unwrap();
        assert!(matches!(refused(&dir), Unusable::Io(e) if e.kind() == io::ErrorKind::InvalidData), "{len}");
        // Tampoco sin marca.
        std::fs::remove_file(dir.mark()).unwrap();
        assert!(matches!(refused(&dir), Unusable::Io(_)), "{len}");
    }
    let dir = Dir::new();
    drop(dir.open().unwrap());
    std::fs::write(dir.mark(), b"corta").unwrap();
    assert!(matches!(refused(&dir), Unusable::Io(_)));
}

#[test]
fn a_key_without_its_mark_gets_it_back() {
    let dir = Dir::new();
    let id = dir.open().unwrap().id;
    let mark = std::fs::read(dir.mark()).unwrap();
    std::fs::remove_file(dir.mark()).unwrap();
    assert_eq!(dir.open().unwrap().id, id);
    assert_eq!(std::fs::read(dir.mark()).unwrap(), mark);
}

#[test]
fn loose_permissions_are_refused_and_not_fixed() {
    for bits in [0o640, 0o620, 0o604, 0o602, 0o601, 0o660, 0o666] {
        let dir = Dir::new();
        drop(dir.open().unwrap());
        chmod(&dir.key(), bits);
        assert!(denied(&refused(&dir)), "{bits:o}");
        assert_eq!(mode(&dir.key()), bits);
    }
    for bits in [0o750, 0o705, 0o770, 0o777] {
        let dir = Dir::new();
        drop(dir.open().unwrap());
        chmod(&dir.0.join(DIR), bits);
        assert!(denied(&refused(&dir)), "{bits:o}");
        assert_eq!(mode(&dir.0.join(DIR)), bits);
    }
}

#[test]
fn links_and_other_kinds_of_file_are_refused() {
    // La clave como enlace a una copia buena.
    let dir = Dir::new();
    drop(dir.open().unwrap());
    let elsewhere = dir.0.join("copia");
    std::fs::rename(dir.key(), &elsewhere).unwrap();
    symlink(&elsewhere, dir.key()).unwrap();
    assert!(matches!(refused(&dir), Unusable::Io(_)));
    // Un enlace a ninguna parte no hace que se cree una al otro lado.
    std::fs::remove_file(&elsewhere).unwrap();
    std::fs::remove_file(dir.mark()).unwrap();
    assert!(matches!(refused(&dir), Unusable::Io(_)));
    // Una carpeta en su sitio.
    std::fs::remove_file(dir.key()).unwrap();
    std::fs::create_dir(dir.key()).unwrap();
    assert!(denied(&refused(&dir)));
    // La carpeta de la clave como enlace a una buena.
    let dir = Dir::new();
    drop(dir.open().unwrap());
    let moved = dir.0.join("otra");
    std::fs::rename(dir.0.join(DIR), &moved).unwrap();
    symlink(&moved, dir.0.join(DIR)).unwrap();
    assert!(denied(&refused(&dir)));
    // La marca como enlace.
    let dir = Dir::new();
    drop(dir.open().unwrap());
    let moved = dir.0.join("marca");
    std::fs::rename(dir.mark(), &moved).unwrap();
    symlink(&moved, dir.mark()).unwrap();
    assert!(matches!(refused(&dir), Unusable::Io(_)));
}

#[test]
fn a_pipe_in_place_of_the_key_does_not_hang() {
    let dir = Dir::new();
    std::fs::create_dir(dir.0.join(DIR)).unwrap();
    chmod(&dir.0.join(DIR), 0o700);
    #[allow(clippy::disallowed_methods)] // no es un renderer
    let made = std::process::Command::new("mkfifo").args(["-m", "600"]).arg(dir.key()).status().unwrap();
    assert!(made.success());
    assert!(denied(&refused(&dir)));
}

#[test]
fn a_profile_that_cannot_be_written_gets_no_key() {
    let dir = Dir::new();
    chmod(&dir.0, 0o500);
    assert!(denied(&refused(&dir)));
    assert!(dir.snapshot().is_empty());
}

#[test]
fn an_existing_key_is_read_from_a_profile_that_cannot_be_written() {
    let dir = Dir::new();
    let sealed = dir.open().unwrap().seal(b"de antes", b"").unwrap();
    chmod(&dir.0, 0o500);
    assert_eq!(dir.open().unwrap().unseal(&sealed, b"").unwrap(), b"de antes");
}
