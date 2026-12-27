//! En Linux todavia no hay peticiones de energia.

use super::Keep;
use std::io;

/// Sin valores: no se puede pedir ninguna.
#[derive(Debug)]
pub enum PowerRequest {}

impl PowerRequest {
    pub fn new(_keep: Keep, _reason: &str) -> io::Result<PowerRequest> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "sin peticiones de energia en Linux"))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn linux_grants_no_request() {
        let e = super::PowerRequest::new(super::Keep::System, "sillar-sys: prueba").unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::Unsupported);
    }
}
