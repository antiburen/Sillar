//! Lo que dicen los ficheros de autoridades de la distribucion y del administrador: certificados en
//! DER o PEM, `TRUSTED CERTIFICATE` de OpenSSL (con sus usos) y los objetos de p11-kit. Lo que no se
//! entiende no da confianza. El tamano de los ficheros lo acota quien los lee; aqui no se corta
//! ninguno a medias, que podria dejar fuera una marca de no fiable.

use super::{MAX_CERT, OID_ANY_EKU, OID_KP_SERVER_AUTH};
use crate::der::{self, Reader};

/// Lo que un fichero dice de algo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trust {
    /// Nada: depende de la carpeta en la que esta.
    Unmarked,
    /// Ancla para servidores.
    Server,
    /// Expresamente no es un ancla para servidores.
    NotForServers,
    Distrusted,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Item {
    Cert(Vec<u8>, Trust),
    /// `SubjectPublicKeyInfo` sin certificado.
    Key(Vec<u8>, Trust),
    /// Emisor (`Name` DER) y numero de serie (contenido del entero) sin certificado.
    Serial(Vec<u8>, Vec<u8>, Trust),
    /// Clave cuyos usos se restringen y no incluyen servidores.
    NotForServers(Vec<u8>),
}

/// Un objeto de p11-kit mientras se lee.
#[derive(Default)]
struct Object {
    class: Vec<u8>,
    trusted: Option<bool>,
    distrusted: bool,
    issuer: Option<Vec<u8>>,
    serial: Option<Vec<u8>>,
    public_key: Option<Vec<u8>>,
    object_id: Vec<u8>,
    value: Vec<u8>,
    certs: Vec<Vec<u8>>,
    keys: Vec<Vec<u8>>,
}

impl Object {
    fn finish(self, out: &mut Vec<Item>) {
        let trust = match self.trusted {
            _ if self.distrusted => Trust::Distrusted,
            Some(true) => Trust::Server,
            Some(false) => Trust::NotForServers,
            None => Trust::Unmarked,
        };
        // La clave va en un atributo o en un bloque `PUBLIC KEY`.
        if self.class == b"x-certificate-extension" {
            // Usos (2.5.29.37) sin `serverAuth`: el certificado de esa clave no es para servidores.
            if self.object_id == b"2.5.29.37"
                && !allows_servers(&self.value)
                && let Some(key) = self.public_key.or_else(|| self.keys.into_iter().next())
            {
                out.push(Item::NotForServers(key));
            }
            return;
        }
        // Lo no fiable vale tambien por los atributos, por si el certificado no se lee.
        if self.certs.is_empty() || trust == Trust::Distrusted {
            if let (Some(issuer), Some(serial)) = (self.issuer, &self.serial)
                && let Some(number) = der::single(serial, der::INTEGER)
            {
                out.push(Item::Serial(issuer, number.to_vec(), trust));
            }
            if let Some(key) = self.public_key {
                out.push(Item::Key(key, trust));
            }
        }
        out.extend(self.certs.into_iter().map(|c| Item::Cert(c, trust)));
        out.extend(self.keys.into_iter().map(|k| Item::Key(k, trust)));
    }
}

/// `Extension` DER cuyo valor es la lista de usos: si incluye `serverAuth` o cualquiera.
fn allows_servers(extension: &[u8]) -> bool {
    let read = || {
        let mut e = Reader::new(der::single(extension, der::SEQUENCE)?);
        e.expect(der::OID)?;
        e.optional(0x01)?;
        let mut list = Reader::new(der::single(e.expect(der::OCTET_STRING)?, der::SEQUENCE)?);
        Some(has_server_purpose(&mut list))
    };
    read().unwrap_or(false)
}

fn has_server_purpose(list: &mut Reader<'_>) -> bool {
    while let Some(oid) = list.expect(der::OID) {
        if oid == OID_KP_SERVER_AUTH || oid == OID_ANY_EKU {
            return true;
        }
    }
    false
}

/// Un `TRUSTED CERTIFICATE`: el certificado y detras sus usos (`X509_CERT_AUX` de OpenSSL): la lista
/// de confianza, si la hay, y `[0]` la de rechazo.
fn trusted_certificate(data: &[u8]) -> Option<(Vec<u8>, Trust)> {
    let mut r = Reader::new(data);
    r.expect(der::SEQUENCE)?;
    let (cert, aux) = data.split_at(data.len() - r.remaining().len());
    if aux.is_empty() {
        return Some((cert.to_vec(), Trust::Unmarked));
    }
    let mut aux = Reader::new(der::single(aux, der::SEQUENCE)?);
    let trusted = aux.optional(der::SEQUENCE)?;
    let rejected = aux.optional(der::CTX0)?;
    let serves = |list: &[u8]| has_server_purpose(&mut Reader::new(list));
    let trust = match (trusted, rejected) {
        (_, Some(list)) if serves(list) => Trust::Distrusted,
        (Some(list), _) if serves(list) => Trust::Server,
        (Some(_), _) => Trust::NotForServers,
        (None, _) => Trust::Unmarked,
    };
    Some((cert.to_vec(), trust))
}

/// Un valor de p11-kit: entre comillas o no, con los bytes como `%xx`.
fn percent_decode(value: &[u8]) -> Option<Vec<u8>> {
    let value = value.strip_prefix(b"\"").and_then(|v| v.strip_suffix(b"\"")).unwrap_or(value);
    let mut out = Vec::with_capacity(value.len());
    let mut rest = value;
    while let Some((&b, tail)) = rest.split_first() {
        if b != b'%' {
            out.push(b);
            rest = tail;
            continue;
        }
        let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
        out.push(u8::from_str_radix(hex, 16).ok()?);
        rest = &tail[2..];
    }
    Some(out)
}

/// Lo que hay en un fichero.
pub(super) fn read(data: &[u8]) -> Vec<Item> {
    let mut out = Vec::new();
    // Un certificado en DER solo.
    if der::single(data, der::SEQUENCE).is_some() {
        out.push(Item::Cert(data.to_vec(), Trust::Unmarked));
        return out;
    }
    let mut object: Option<Object> = None;
    // Etiqueta y base64 del bloque PEM abierto.
    let mut block: Option<(&[u8], Vec<u8>)> = None;
    for line in data.split(|&b| b == b'\n') {
        let line = line.trim_ascii();
        if let Some(label) = line.strip_prefix(b"-----BEGIN ").and_then(|l| l.strip_suffix(b"-----")) {
            block = Some((label, Vec::new()));
        } else if line.starts_with(b"-----END ") {
            let Some((label, text)) = block.take() else { continue };
            if line.strip_prefix(b"-----END ").and_then(|l| l.strip_suffix(b"-----")) != Some(label) {
                continue;
            }
            let Some(bytes) = sillar_url::data::base64(&text) else { continue };
            match (label, &mut object) {
                (b"CERTIFICATE", Some(o)) => o.certs.push(bytes),
                (b"PUBLIC KEY", Some(o)) => o.keys.push(bytes),
                (b"CERTIFICATE", None) => out.push(Item::Cert(bytes, Trust::Unmarked)),
                (b"PUBLIC KEY", None) => out.push(Item::Key(bytes, Trust::Unmarked)),
                (b"TRUSTED CERTIFICATE", None) => out.extend(trusted_certificate(&bytes).map(|(c, t)| Item::Cert(c, t))),
                _ => {}
            }
        } else if let Some((_, text)) = &mut block {
            text.extend_from_slice(line);
            if text.len() > 2 * MAX_CERT {
                block = None;
            }
        } else if line == b"[p11-kit-object-v1]" {
            if let Some(o) = object.replace(Object::default()) {
                o.finish(&mut out);
            }
        } else if let Some(o) = &mut object
            && let Some(colon) = line.iter().position(|&b| b == b':')
            && !line.starts_with(b"#")
        {
            let (key, value) = (line[..colon].trim_ascii(), line[colon + 1..].trim_ascii());
            let text = || percent_decode(value).unwrap_or_default();
            match key {
                b"class" => o.class = text(),
                b"trusted" => o.trusted = Some(value == b"true"),
                b"x-distrusted" => o.distrusted |= value == b"true",
                b"trust-server-auth" => o.distrusted |= text() == b"nss-not-trusted",
                b"issuer" => o.issuer = percent_decode(value),
                b"serial-number" => o.serial = percent_decode(value),
                b"x-public-key-info" => o.public_key = percent_decode(value),
                b"object-id" => o.object_id = text(),
                b"value" => o.value = text(),
                _ => {}
            }
        }
    }
    if let Some(o) = object {
        o.finish(&mut out);
    }
    out
}
