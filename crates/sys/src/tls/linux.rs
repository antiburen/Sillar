//! Linux: no hay TLS del sistema. Todo lo que pediria uno contesta que no esta; nunca se da por
//! buena una conexion ni una cadena. De aqui solo salen las raices de la distribucion.

use super::{CertificateInfo, ConnectionInfo, MAX_ROOT_BUNDLE, TlsError};
use std::convert::Infallible;
use std::fmt;
use std::io::{self, Read, Write};
use std::marker::PhantomData;
use std::path::Path;

const UNAVAILABLE: &str = "no hay TLS del sistema en Linux";

/// Donde dejan el fichero de raices Debian y derivadas, Fedora y derivadas y openSUSE.
const ROOT_BUNDLES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/ca-bundle.pem",
    "/var/lib/ca-certificates/ca-bundle.pem",
];

pub(super) fn root_bundle() -> io::Result<Vec<u8>> {
    first_bundle(ROOT_BUNDLES)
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
        let mut data = Vec::new();
        std::fs::File::open(path)?.take(MAX_ROOT_BUNDLE as u64 + 1).read_to_end(&mut data)?;
        if data.len() > MAX_ROOT_BUNDLE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "el fichero de raices es demasiado grande"));
        }
        return Ok(data);
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "no hay fichero de raices en las rutas conocidas"))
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
}
