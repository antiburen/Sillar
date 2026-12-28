//! Persistencia del perfil cifrada con DPAPI (usuario actual).
//!
//! Formato: `SILN` + version (1 byte) + blob DPAPI. La entropia adicional distingue cada tipo
//! de archivo, de modo que un blob no se puede descifrar haciendose pasar por otro.

use crate::error::NetError;
use sillar_sys::replace::{Bad, Stored};
use std::path::Path;

const MAGIC: &[u8; 4] = b"SILN";
const VERSION: u8 = 1;
/// Tamano maximo de un archivo de estado (cookies, HSTS).
pub(crate) const MAX_STATE_FILE: u64 = 64 * 1024 * 1024;

pub(crate) fn save(path: &Path, entropy: &[u8], plain: &[u8]) -> Result<(), NetError> {
    let blob = sillar_crypto::seal::protect(plain, entropy).map_err(|e| NetError::Config(format!("DPAPI: {e}")))?;
    let mut data = Vec::with_capacity(blob.len() + 5);
    data.extend_from_slice(MAGIC);
    data.push(VERSION);
    data.extend_from_slice(&blob);
    // Entero en disco, en su sitio o, si otro programa no deja sustituirlo, al lado.
    sillar_sys::replace::write_unless(path, &data, from_newer).map_err(|e| NetError::Io(e.kind()))
}

/// Si el principio de un archivo es de un formato posterior: ni se aparta ni se pisa.
fn from_newer(head: &[u8]) -> bool {
    head.strip_prefix(MAGIC).and_then(<[u8]>::first).is_some_and(|&v| v > VERSION)
}

/// Lo que hay en `path`; `patient`: esperando a quien lo tenga tomado.
pub(crate) fn load(path: &Path, entropy: &[u8], patient: bool) -> Stored<Vec<u8>> {
    let parse = |data: &[u8]| {
        if from_newer(data) {
            return Err(Bad::Newer);
        }
        let body = (data.len() >= 5 && &data[..4] == MAGIC && data[4] == VERSION).then(|| &data[5..]).ok_or(Bad::Damaged)?;
        sillar_crypto::seal::unprotect(body, entropy).map_err(|_| Bad::Unread)
    };
    let read = if patient { sillar_sys::replace::load } else { sillar_sys::replace::load_now };
    read(path, MAX_STATE_FILE, parse)
}

/// Escapa tabuladores, saltos de linea y barras para guardar campos en lineas.
pub(crate) fn escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '\t' => o.push_str("\\t"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c => o.push(c),
        }
    }
    o
}

pub(crate) fn unescape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => o.push('\t'),
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(c) => o.push(c),
                None => {}
            }
        } else {
            o.push(c);
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lo_de_una_version_posterior_no_se_toca() {
        let dir = std::env::temp_dir().join(format!("sillar-net-posterior-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.bin");
        let newer = [&MAGIC[..], &[VERSION + 1], b"lo que sea"].concat();
        std::fs::write(&p, &newer).unwrap();
        assert_eq!(load(&p, b"kind-a", true), Stored::Unread);
        assert!(save(&p, b"kind-a", b"lo viejo").is_err());
        assert_eq!(std::fs::read(&p).unwrap(), newer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn roundtrip_and_tamper() {
        let dir = std::env::temp_dir().join(format!("sillar-net-store-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // En Linux se sella con la clave de un perfil.
        sillar_crypto::seal::open(&dir).unwrap();
        let p = dir.join("x.bin");
        save(&p, b"kind-a", b"hola\tmundo").unwrap();
        assert_eq!(load(&p, b"kind-a", true), Stored::Value(b"hola\tmundo".to_vec()));
        assert_eq!(load(&p, b"kind-b", true), Stored::Unread);
        let mut raw = std::fs::read(&p).unwrap();
        let n = raw.len();
        raw[n - 3] ^= 0xff;
        std::fs::write(&p, raw).unwrap();
        assert_eq!(load(&p, b"kind-a", true), Stored::Unread);
        assert_eq!(load(&dir.join("nope"), b"kind-a", true), Stored::Missing);
        std::fs::write(&p, b"basura").unwrap();
        assert_eq!(load(&p, b"kind-a", true), Stored::Damaged);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(unescape(&escape("a\\b\tc\nd")), "a\\b\tc\nd");
    }
}
