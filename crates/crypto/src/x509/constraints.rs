//! Restricciones de nombre (RFC 5280, 4.2.1.10): `dNSName`, `iPAddress` y `directoryName`. De las
//! demas formas no se procesa ninguna: un certificado con un nombre de una forma restringida que no
//! se entiende se rechaza, como pide la norma. Ante una comparacion dudosa, lo permitido no casa y lo
//! excluido si.

use super::Certificate;
use crate::der::{self, Reader};

const RFC822: u8 = 0x81;
const DNS: u8 = 0x82;
const DIRECTORY: u8 = 0xA4;
const IP: u8 = 0x87;
/// `emailAddress` (PKCS #9) dentro de un `Name`.
const OID_EMAIL: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x09, 0x01];
/// Atributos que puede tener un `Name`: cada comparacion los cruza.
const MAX_ATTRIBUTES: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Violation {
    /// Un nombre fuera de lo permitido o dentro de lo excluido, o una restriccion mal formada.
    Names,
    /// Demasiadas comparaciones.
    TooComplex,
}

/// Subarboles de una extension `nameConstraints`: (forma del nombre, contenido).
pub(super) struct Constraints<'a> {
    permitted: Vec<(u8, &'a [u8])>,
    excluded: Vec<(u8, &'a [u8])>,
    /// Los `directoryName` de cada lista, ya leidos.
    permitted_names: Vec<Name<'a>>,
    excluded_names: Vec<Name<'a>>,
}

impl<'a> Constraints<'a> {
    /// Lee el valor de la extension. `None` si esta mal formada: vacia, con una lista vacia, con
    /// `minimum` o `maximum`, o con un nombre o una mascara que no son validos.
    pub(super) fn parse(value: &'a [u8]) -> Option<Constraints<'a>> {
        let mut r = Reader::new(der::single(value, der::SEQUENCE)?);
        let permitted = r.optional(der::CTX0)?;
        let excluded = r.optional(der::CTX1)?;
        if !r.is_empty() || (permitted.is_none() && excluded.is_none()) {
            return None;
        }
        let list = |body: Option<&'a [u8]>| -> Option<Vec<(u8, &'a [u8])>> {
            let Some(body) = body else { return Some(Vec::new()) };
            let mut l = Reader::new(body);
            let mut out = Vec::new();
            while !l.is_empty() {
                let mut subtree = Reader::new(l.expect(der::SEQUENCE)?);
                let (tag, base) = subtree.read()?;
                let valid = match tag {
                    DNS => base.is_empty() || dns_labels(base, false),
                    IP => matches!(base.len(), 8 | 32) && contiguous(&base[base.len() / 2..]),
                    DIRECTORY => parse_name(base).is_some(),
                    _ => true,
                };
                if !subtree.is_empty() || !valid {
                    return None;
                }
                out.push((tag, base));
            }
            (!out.is_empty()).then_some(out)
        };
        let (permitted, excluded) = (list(permitted)?, list(excluded)?);
        let names = |l: &[(u8, &'a [u8])]| l.iter().filter(|(t, _)| *t == DIRECTORY).filter_map(|(_, b)| parse_name(b)).collect();
        Some(Constraints { permitted_names: names(&permitted), excluded_names: names(&excluded), permitted, excluded })
    }

    /// Todos los nombres de `cert` (`subjectAltName`, sujeto y correos del sujeto) cumplen las
    /// restricciones. `budget` es lo que queda de comparaciones.
    pub(super) fn check(&self, cert: &Certificate<'_>, budget: &mut u32) -> Result<(), Violation> {
        if let Some((_, value)) = cert.extensions.san {
            let mut names = Reader::new(der::single(value, der::SEQUENCE).ok_or(Violation::Names)?);
            while !names.is_empty() {
                let (tag, name) = names.read().ok_or(Violation::Names)?;
                self.check_name(tag, name, budget)?;
            }
        }
        let subject = parse_name(cert.subject).ok_or(Violation::Names)?;
        if !subject.is_empty() {
            self.check_name(DIRECTORY, cert.subject, budget)?;
        }
        for a in subject.iter().flatten() {
            if a.oid == OID_EMAIL {
                self.check_name(RFC822, a.value, budget)?;
            }
        }
        Ok(())
    }

    fn check_name(&self, tag: u8, name: &[u8], budget: &mut u32) -> Result<(), Violation> {
        let cost = (self.permitted.len() + self.excluded.len()) as u32;
        *budget = budget.checked_sub(cost).ok_or(Violation::TooComplex)?;
        let of_form = |list: &[(u8, &'a [u8])]| -> Vec<&'a [u8]> { list.iter().filter(|(t, _)| *t == tag).map(|(_, b)| *b).collect() };
        let (permitted, excluded) = (of_form(&self.permitted), of_form(&self.excluded));
        if permitted.is_empty() && excluded.is_empty() {
            return Ok(());
        }
        let ok = match tag {
            DNS => {
                dns_labels(name, true)
                    && !excluded.iter().any(|c| dns_overlaps(name, c))
                    && (permitted.is_empty() || permitted.iter().any(|c| dns_within(name.strip_prefix(b"*.").unwrap_or(name), c)))
            }
            IP => !excluded.iter().any(|c| ip_within(name, c)) && (permitted.is_empty() || permitted.iter().any(|c| ip_within(name, c))),
            DIRECTORY => parse_name(name).is_some_and(|name| {
                !self.excluded_names.iter().any(|c| dn_within(&name, c, false))
                    && (permitted.is_empty() || self.permitted_names.iter().any(|c| dn_within(&name, c, true)))
            }),
            // Una forma que no se procesa.
            _ => false,
        };
        if ok { Ok(()) } else { Err(Violation::Names) }
    }
}

/// Etiquetas no vacias de letras, cifras, `-` y `_`; con `wildcard`, la primera puede ser `*`.
fn dns_labels(name: &[u8], wildcard: bool) -> bool {
    let name = if wildcard { name.strip_prefix(b"*.").unwrap_or(name) } else { name };
    name.split(|&b| b == b'.').all(|l| !l.is_empty() && l.iter().all(|&b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
}

/// `name` es `base` o un subdominio suyo. La base vacia lo abarca todo.
fn dns_within(name: &[u8], base: &[u8]) -> bool {
    if base.is_empty() {
        return true;
    }
    let Some(start) = name.len().checked_sub(base.len()) else { return false };
    name[start..].eq_ignore_ascii_case(base) && (start == 0 || name[start - 1] == b'.')
}

/// Algun nombre que `name` cubre cae dentro de `base`: con comodin, tambien el subdominio directo.
fn dns_overlaps(name: &[u8], base: &[u8]) -> bool {
    let Some(rest) = name.strip_prefix(b"*.") else { return dns_within(name, base) };
    let mut parts = base.splitn(2, |&b| b == b'.');
    parts.next();
    dns_within(rest, base) || parts.next().is_some_and(|parent| parent.eq_ignore_ascii_case(rest))
}

/// Mascara de prefijo: unos seguidos de ceros.
fn contiguous(mask: &[u8]) -> bool {
    let mut ended = false;
    mask.iter().all(|&m| {
        let ok = if ended { m == 0 } else { m.leading_ones() == m.count_ones() };
        ended |= m != 0xFF;
        ok
    })
}

/// `base` es direccion y mascara; las dos familias no se mezclan.
fn ip_within(ip: &[u8], base: &[u8]) -> bool {
    if base.len() != 2 * ip.len() {
        return false;
    }
    let (net, mask) = base.split_at(ip.len());
    ip.iter().zip(net.iter().zip(mask)).all(|(a, (n, m))| a & m == n & m)
}

struct Attribute<'a> {
    oid: &'a [u8],
    tag: u8,
    value: &'a [u8],
    /// El valor como se compara ([`comparable`]).
    text: Option<String>,
}

/// Un `Name`: sus RDN, cada uno con sus atributos.
type Name<'a> = Vec<Vec<Attribute<'a>>>;

/// Lee un `Name` de como mucho [`MAX_ATTRIBUTES`] atributos.
fn parse_name(name: &[u8]) -> Option<Name<'_>> {
    let mut r = Reader::new(der::single(name, der::SEQUENCE)?);
    let mut out = Vec::new();
    let mut left = MAX_ATTRIBUTES;
    while !r.is_empty() {
        let mut set = Reader::new(r.expect(0x31)?);
        let mut rdn = Vec::new();
        while !set.is_empty() {
            let mut atv = Reader::new(set.expect(der::SEQUENCE)?);
            let oid = atv.expect(der::OID)?;
            let (tag, value) = atv.read()?;
            if !atv.is_empty() {
                return None;
            }
            left = left.checked_sub(1)?;
            rdn.push(Attribute { oid, tag, value, text: comparable(tag, value) });
        }
        if rdn.is_empty() {
            return None;
        }
        out.push(rdn);
    }
    Some(out)
}

/// Texto comparable de un valor: cadenas ASCII (UTF8String, PrintableString e IA5String) sin
/// distinguir mayusculas y con los espacios reducidos. `None`: no se sabe comparar.
fn comparable(tag: u8, value: &[u8]) -> Option<String> {
    if !matches!(tag, 0x0C | 0x13 | 0x16) || !value.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return None;
    }
    let text = std::str::from_utf8(value).ok()?.to_ascii_lowercase();
    Some(text.split_ascii_whitespace().collect::<Vec<_>>().join(" "))
}

/// Los RDN de `base` son los primeros de `name`. Con `strict` (permitidos) lo que no se sabe comparar
/// no casa y el RDN tiene que tener los
/// mismos atributos; sin el (excluidos), lo dudoso casa y sobran los que haya de mas.
fn dn_within(name: &Name<'_>, base: &Name<'_>, strict: bool) -> bool {
    name.len() >= base.len()
        && base.iter().zip(name).all(|(b, n)| {
            (!strict || b.len() == n.len())
                && b.iter().all(|want| {
                    n.iter().any(|have| {
                        have.oid == want.oid
                            && ((have.tag, have.value) == (want.tag, want.value)
                                || match (&want.text, &have.text) {
                                    (Some(x), Some(y)) => x == y,
                                    _ => !strict,
                                })
                    })
                })
        })
}

/// Un `Name` para mostrarlo: `CN=..., O=..., C=..`, del ultimo atributo al primero. Sin caracteres de
/// control, de salto de linea ni de direccion de texto; un valor que podria pasar por mas atributos
/// va entre comillas, como hace Windows (`CERT_X500_NAME_STR`). Lo que no se lee queda vacio.
pub fn display_name(name: &[u8]) -> String {
    let Some(rdns) = parse_name(name) else { return String::new() };
    let mut parts = Vec::new();
    for &Attribute { oid, tag, value, .. } in rdns.iter().rev().flatten() {
        let label = match oid {
            [0x55, 0x04, 0x03] => "CN",
            [0x55, 0x04, 0x06] => "C",
            [0x55, 0x04, 0x07] => "L",
            [0x55, 0x04, 0x08] => "S",
            [0x55, 0x04, 0x0A] => "O",
            [0x55, 0x04, 0x0B] => "OU",
            _ if oid == OID_EMAIL => "E",
            _ => continue,
        };
        let text = match tag {
            // BMPString.
            0x1E => char::decode_utf16(value.as_chunks::<2>().0.iter().map(|&c| u16::from_be_bytes(c))).map(|c| c.unwrap_or('?')).collect(),
            _ => String::from_utf8_lossy(value).into_owned(),
        };
        let hidden = |c: char| matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}');
        let clean: String = text.chars().filter(|&c| !c.is_control() && !hidden(c)).collect();
        let quoted = clean.starts_with(' ') || clean.ends_with(' ') || clean.contains([',', '+', '=', '"', '<', '>', '#', ';']);
        parts.push(if quoted { format!("{label}=\"{}\"", clean.replace('"', "\"\"")) } else { format!("{label}={clean}") });
    }
    parts.join(", ")
}
