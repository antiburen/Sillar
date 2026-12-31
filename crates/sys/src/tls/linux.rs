//! Linux: no hay TLS del sistema. Todo lo que pediria uno contesta que no esta; nunca se da por
//! buena una conexion ni una cadena. De aqui solo salen los ficheros de autoridades de la
//! distribucion y del administrador.

use super::{CertificateInfo, ConnectionInfo, MAX_ROOT_BUNDLE, MAX_TRUST_BYTES, MAX_TRUST_ENTRIES, TlsError, TrustFiles};
use std::convert::Infallible;
use std::fmt;
use std::io::{self, Read, Write};
use std::marker::PhantomData;
use std::path::Path;

const UNAVAILABLE: &str = "no hay TLS del sistema en Linux";

/// Donde dejan el fichero de raices Debian y derivadas, Fedora y derivadas y openSUSE.
const ROOT_BUNDLES: &[&str] = &[
    "etc/ssl/certs/ca-certificates.crt",
    "etc/pki/tls/certs/ca-bundle.crt",
    "etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "etc/ssl/ca-bundle.pem",
    "var/lib/ca-certificates/ca-bundle.pem",
];

/// Que se hace con lo de una carpeta.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Added,
    AddedMarked,
    Blocked,
    Marked,
}

/// Carpetas (relativas a la raiz), su uso, la terminacion que han de tener los ficheros y cuantos
/// niveles de subcarpetas se miran.
const TRUST_DIRS: &[(&str, Use, Option<&str>, usize)] = &[
    // Debian y derivadas: `update-ca-certificates` toma los `.crt`, tambien de subcarpetas.
    ("usr/local/share/ca-certificates", Use::Added, Some(".crt"), 4),
    // Fedora y derivadas, y Arch (p11-kit).
    ("etc/pki/ca-trust/source/anchors", Use::Added, None, 0),
    ("etc/ca-certificates/trust-source/anchors", Use::Added, None, 0),
    ("etc/pki/ca-trust/source", Use::AddedMarked, None, 0),
    ("etc/ca-certificates/trust-source", Use::AddedMarked, None, 0),
    ("etc/pki/ca-trust/source/blocklist", Use::Blocked, None, 0),
    ("etc/pki/ca-trust/source/blacklist", Use::Blocked, None, 0),
    ("usr/share/pki/ca-trust-source/blocklist", Use::Blocked, None, 0),
    ("usr/share/pki/ca-trust-source/blacklist", Use::Blocked, None, 0),
    ("etc/ca-certificates/trust-source/blocklist", Use::Blocked, None, 0),
    ("etc/ca-certificates/trust-source/blacklist", Use::Blocked, None, 0),
    ("usr/share/ca-certificates/trust-source/blocklist", Use::Blocked, None, 0),
    ("usr/share/ca-certificates/trust-source/blacklist", Use::Blocked, None, 0),
    ("usr/share/pki/ca-trust-source", Use::Marked, None, 0),
    ("usr/share/pki/ca-trust-source/anchors", Use::Marked, None, 0),
    ("usr/share/ca-certificates/trust-source", Use::Marked, None, 0),
    ("usr/share/ca-certificates/trust-source/anchors", Use::Marked, None, 0),
];

/// Los ficheros de autoridades bajo `root` (`/` salvo en las pruebas).
pub(super) fn trust_files(root: &Path) -> io::Result<TrustFiles> {
    let bundles: Vec<_> = ROOT_BUNDLES.iter().map(|p| root.join(p)).collect();
    let bundle = match first_bundle(&bundles) {
        Ok(data) => Some(data),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let mut files = TrustFiles { bundle, ..TrustFiles::default() };
    let mut budget = Budget { entries: MAX_TRUST_ENTRIES, bytes: MAX_TRUST_BYTES };
    for &(dir, usage, suffix, depth) in TRUST_DIRS {
        let list = match usage {
            Use::Added => &mut files.added,
            Use::AddedMarked => &mut files.added_marked,
            Use::Blocked => &mut files.blocked,
            Use::Marked => &mut files.marked,
        };
        // Saltarse algo que solo daria confianza es seguro; algo que pueda quitarla, no.
        let strict = usage != Use::Added;
        read_dir(&root.join(dir), suffix, depth, strict, &mut budget, list)?;
    }
    Ok(files)
}

struct Budget {
    entries: usize,
    bytes: usize,
}

fn too_much() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "las carpetas de autoridades tienen demasiado")
}

/// Los ficheros de `top` y de sus subcarpetas hasta `depth`, sin recursion. Solo ficheros normales
/// (o enlaces a uno): una tuberia no debe dejar colgada la lectura.
fn read_dir(top: &Path, suffix: Option<&str>, depth: usize, strict: bool, budget: &mut Budget, out: &mut Vec<Vec<u8>>) -> io::Result<()> {
    let skip = |e: io::Error| if strict && e.kind() != io::ErrorKind::NotFound { Err(e) } else { Ok(()) };
    let mut pending = vec![(top.to_path_buf(), depth)];
    while let Some((dir, depth)) = pending.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                skip(e)?;
                continue;
            }
        };
        let mut paths = Vec::new();
        for entry in entries {
            budget.entries = budget.entries.checked_sub(1).ok_or_else(too_much)?;
            match entry {
                Ok(e) => paths.push(e.path()),
                Err(e) => skip(e)?,
            }
        }
        paths.sort();
        for path in paths {
            let meta = match std::fs::metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    skip(e)?;
                    continue;
                }
            };
            if meta.is_dir() {
                if depth > 0 {
                    pending.push((path, depth - 1));
                }
                continue;
            }
            let wanted = suffix.is_none_or(|s| path.file_name().is_some_and(|n| n.as_encoded_bytes().ends_with(s.as_bytes())));
            if !meta.is_file() || !wanted {
                continue;
            }
            match read_limited(&path) {
                Ok(data) => {
                    budget.bytes = budget.bytes.checked_sub(data.len()).ok_or_else(too_much)?;
                    out.push(data);
                }
                Err(e) => skip(e)?,
            }
        }
    }
    Ok(())
}

/// Un fichero de como mucho [`MAX_ROOT_BUNDLE`] bytes.
fn read_limited(path: &Path) -> io::Result<Vec<u8>> {
    let mut data = Vec::new();
    std::fs::File::open(path)?.take(MAX_ROOT_BUNDLE as u64 + 1).read_to_end(&mut data)?;
    if data.len() > MAX_ROOT_BUNDLE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "el fichero de autoridades es demasiado grande"));
    }
    Ok(data)
}

/// El primero que existe manda, aunque este vacio: si no se puede leer no se busca otro.
fn first_bundle<P: AsRef<Path>>(paths: &[P]) -> io::Result<Vec<u8>> {
    for path in paths {
        // Antes de abrir: una tuberia con ese nombre no debe dejar colgada la lectura.
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if !meta.is_file() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "el fichero de raices no es un fichero"));
        }
        return read_limited(path.as_ref());
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "no hay fichero de raices en las rutas conocidas"))
}

/// Sin TLS del sistema no hay sesiones suyas que separar.
#[derive(Clone)]
pub(super) struct Sessions;

impl Sessions {
    pub(super) fn new() -> Result<Sessions, TlsError> {
        Ok(Sessions)
    }
}

/// No se puede crear ninguno.
pub(super) struct TlsStream<S> {
    never: Infallible,
    stream: PhantomData<S>,
}

impl<S: Read + Write> TlsStream<S> {
    pub(super) fn connect(_stream: S, _server_name: &str, _alpn: &[&[u8]]) -> Result<TlsStream<S>, TlsError> {
        Err(TlsError::Protocol(UNAVAILABLE))
    }

    pub(super) fn connect_in(stream: S, server_name: &str, alpn: &[&[u8]], _sessions: &Sessions) -> Result<TlsStream<S>, TlsError> {
        Self::connect(stream, server_name, alpn)
    }

    pub(super) fn info(&self) -> &ConnectionInfo {
        match self.never {}
    }

    pub(super) fn get_ref(&self) -> &S {
        match self.never {}
    }

    pub(super) fn get_mut(&mut self) -> &mut S {
        match self.never {}
    }

    pub(super) fn shutdown(&mut self) -> io::Result<()> {
        match self.never {}
    }
}

impl<S: Read + Write> Read for TlsStream<S> {
    fn read(&mut self, _out: &mut [u8]) -> io::Result<usize> {
        match self.never {}
    }
}

impl<S: Read + Write> Write for TlsStream<S> {
    fn write(&mut self, _data: &[u8]) -> io::Result<usize> {
        match self.never {}
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.never {}
    }
}

impl<S> fmt::Debug for TlsStream<S> {
    fn fmt(&self, _f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.never {}
    }
}

pub(super) fn verify_chain(_server_name: &str, _chain: &[Vec<u8>]) -> Result<(Vec<CertificateInfo>, bool), TlsError> {
    Err(TlsError::Protocol(UNAVAILABLE))
}

pub(super) fn prepare_verifier() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_accepted() {
        let stream = std::io::Cursor::new(Vec::new());
        assert!(matches!(TlsStream::connect(stream, "a.test", &[]), Err(TlsError::Protocol(UNAVAILABLE))));
        assert!(verify_chain("a.test", &[vec![0x30, 0]]).is_err());
    }

    #[test]
    fn fichero_de_raices() {
        let dir = std::env::temp_dir().join(format!("sillar-raices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let [missing, empty, small, big] = ["no", "vacio", "uno", "grande"].map(|n| dir.join(n));
        std::fs::write(&empty, b"").unwrap();
        std::fs::write(&small, b"raices").unwrap();
        std::fs::write(&big, vec![0; MAX_ROOT_BUNDLE + 1]).unwrap();
        assert_eq!(first_bundle(&[&missing, &small]).unwrap(), b"raices");
        assert_eq!(first_bundle(&[&empty, &small]).unwrap(), b"");
        assert_eq!(first_bundle(&[&missing]).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(first_bundle::<&Path>(&[]).unwrap_err().kind(), io::ErrorKind::NotFound);
        assert_eq!(first_bundle(&[&big, &small]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(first_bundle(&[&dir, &small]).unwrap_err().kind(), io::ErrorKind::InvalidData);
        // Un fallo que no es "no existe" no pasa a la siguiente ruta.
        assert_eq!(first_bundle(&[&small.join("x"), &small]).unwrap_err().kind(), io::ErrorKind::NotADirectory);
        std::fs::write(&big, vec![0; MAX_ROOT_BUNDLE]).unwrap();
        assert_eq!(first_bundle(&[&big]).unwrap().len(), MAX_ROOT_BUNDLE);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn put(root: &Path, path: &str, data: &[u8]) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }

    #[test]
    fn carpetas_de_autoridades() {
        let root = std::env::temp_dir().join(format!("sillar-carpetas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        // Sin nada: ni fichero de la distribucion ni carpetas, y no es un error.
        assert_eq!(trust_files(&root).unwrap(), TrustFiles::default());

        put(&root, "etc/ssl/certs/ca-certificates.crt", b"fichero");
        put(&root, "usr/local/share/ca-certificates/a.crt", b"a");
        put(&root, "usr/local/share/ca-certificates/empresa/b.crt", b"b");
        put(&root, "usr/local/share/ca-certificates/LEEME", b"no es .crt");
        put(&root, "usr/local/share/ca-certificates/1/2/3/4/5/hondo.crt", b"demasiado hondo");
        put(&root, "etc/pki/ca-trust/source/anchors/c.pem", b"c");
        put(&root, "etc/ca-certificates/trust-source/anchors/d.der", b"d");
        put(&root, "etc/pki/ca-trust/source/e.p11-kit", b"e");
        put(&root, "etc/pki/ca-trust/source/blocklist/f", b"f");
        put(&root, "usr/share/ca-certificates/trust-source/blocklist/g", b"g");
        put(&root, "usr/share/pki/ca-trust-source/h.p11-kit", b"h");
        let files = trust_files(&root).unwrap();
        let sorted = |list: &[Vec<u8>]| {
            let mut v: Vec<String> = list.iter().map(|d| String::from_utf8_lossy(d).into_owned()).collect();
            v.sort();
            v
        };
        assert_eq!(files.bundle.as_deref(), Some(&b"fichero"[..]));
        assert_eq!(sorted(&files.added), ["a", "b", "c", "d"]);
        assert_eq!(sorted(&files.added_marked), ["e"]);
        assert_eq!(sorted(&files.blocked), ["f", "g"]);
        assert_eq!(sorted(&files.marked), ["h"]);

        // Un fichero demasiado grande: fuera si solo daria confianza; error si podria quitarla.
        let big = vec![0; MAX_ROOT_BUNDLE + 1];
        put(&root, "etc/pki/ca-trust/source/anchors/c.pem", &big);
        assert_eq!(sorted(&trust_files(&root).unwrap().added), ["a", "b", "d"]);
        put(&root, "etc/pki/ca-trust/source/blocklist/f", &big);
        assert_eq!(trust_files(&root).unwrap_err().kind(), io::ErrorKind::InvalidData);
        put(&root, "etc/pki/ca-trust/source/blocklist/f", b"f");
        // Los ficheros con marcas tambien pueden quitarla.
        put(&root, "etc/pki/ca-trust/source/e.p11-kit", &big);
        assert_eq!(trust_files(&root).unwrap_err().kind(), io::ErrorKind::InvalidData);
        put(&root, "etc/pki/ca-trust/source/e.p11-kit", b"e");
        // Demasiadas entradas.
        for i in 0..MAX_TRUST_ENTRIES {
            put(&root, &format!("usr/local/share/ca-certificates/muchos/{i}.crt"), b"x");
        }
        assert_eq!(trust_files(&root).unwrap_err().kind(), io::ErrorKind::InvalidData);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
