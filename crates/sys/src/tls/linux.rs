//! Linux: no hay TLS del sistema. Todo lo que pediria uno contesta que no esta; nunca se da por
//! buena una conexion ni una cadena.

use super::{CertificateInfo, ConnectionInfo, TlsError};
use std::convert::Infallible;
use std::fmt;
use std::io::{self, Read, Write};
use std::marker::PhantomData;

const UNAVAILABLE: &str = "no hay TLS del sistema en Linux";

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
}
