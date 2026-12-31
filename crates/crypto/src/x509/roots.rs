//! La lista propia de autoridades (la de Mozilla, convertida por `cargo x autoridades`; procedencia y
//! licencia en `data/AVISO.txt`) y como se junta con lo que dicen la distribucion y el
//! administrador. Solo se usa donde no hay validador del sistema.
//!
//! Se acepta: cada autoridad de la lista que la distribucion no haya quitado de su fichero (sin
//! fichero, todas) y las que el administrador haya puesto en sus carpetas. Las de la lista son
//! publicas, las haya puesto quien las haya puesto; las otras del administrador, no. Lo marcado
//! como no fiable por la lista, la distribucion o el administrador no vale en ningun caso.
//!
//! Formato (enteros big-endian): [`MAGIC`]; `u16` y las autoridades (`i64` fecha de desconfianza o
//! 0, `u16` y el certificado DER); `u16` y los no fiables (`u8` 0 con `u16` y la clave, o `u8` 1 con
//! `u16` y el emisor y `u16` y el numero de serie).

use std::borrow::Cow;
use std::collections::HashSet;

use sillar_sys::tls::TrustFiles;

use super::Certificate;
use super::chain::TrustAnchors;
use super::local::{self, Item, Trust};
use crate::der::{self, Reader};
use crate::prim::Sha256;

/// Principio del formato.
pub const MAGIC: &[u8] = b"SLAUTOR1";

/// Los datos que lleva el ejecutable.
pub const BUILTIN: &[u8] = include_bytes!("../../data/autoridades.bin");

/// Limites que Mozilla pone a una autoridad en su codigo y no en la lista (`CERT_GetImposedNameConstraints`
/// de NSS): huella SHA-256 del certificado y `nameConstraints` que se le imponen. Hay que repasarlos al
/// regenerar la lista.
const IMPOSED_NAMES: &[([u8; 32], &[u8])] = &[
    // TUBITAK Kamu SM SSL Kok Sertifikasi - Surum 1: solo nombres bajo `.tr`.
    (
        [
            0x46, 0xed, 0xc3, 0x68, 0x90, 0x46, 0xd5, 0x3a, 0x45, 0x3f, 0xb3, 0x10, 0x4a, 0xb8, 0x0d, 0xca, 0xec, 0x65, 0x8b, 0x26, 0x60, 0xea, 0x16, 0x29,
            0xdd, 0x7e, 0x86, 0x79, 0x90, 0x64, 0x87, 0x16,
        ],
        &[0x30, 0x08, 0xA0, 0x06, 0x30, 0x04, 0x82, 0x02, b't', b'r'],
    ),
];

/// Una autoridad de la lista.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Authority<'a> {
    /// Certificado DER.
    pub der: &'a [u8],
    /// Segundos Unix: las hojas con `notBefore` posterior no valen por ella.
    pub distrust_after: Option<i64>,
}

/// Algo que la lista marca como no fiable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Distrusted<'a> {
    /// `SubjectPublicKeyInfo` DER.
    Key(&'a [u8]),
    /// Emisor (`Name` DER) y numero de serie (contenido del entero).
    Serial(&'a [u8], &'a [u8]),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List<'a> {
    pub trusted: Vec<Authority<'a>>,
    pub distrusted: Vec<Distrusted<'a>>,
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = data.split_at_checked(n)?;
    *data = tail;
    Some(head)
}

fn count(data: &mut &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(take(data, 2)?.try_into().ok()?))
}

fn field<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = count(data)?;
    take(data, n.into())
}

fn put(out: &mut Vec<u8>, data: &[u8]) -> Option<()> {
    out.extend_from_slice(&u16::try_from(data.len()).ok()?.to_be_bytes());
    out.extend_from_slice(data);
    Some(())
}

impl<'a> List<'a> {
    /// `None` si el formato esta mal.
    pub fn decode(mut data: &'a [u8]) -> Option<List<'a>> {
        let data = &mut data;
        if take(data, MAGIC.len())? != MAGIC {
            return None;
        }
        let mut list = List::default();
        for _ in 0..count(data)? {
            let after = i64::from_be_bytes(take(data, 8)?.try_into().ok()?);
            list.trusted.push(Authority { der: field(data)?, distrust_after: (after != 0).then_some(after) });
        }
        for _ in 0..count(data)? {
            list.distrusted.push(match take(data, 1)? {
                [0] => Distrusted::Key(field(data)?),
                [1] => Distrusted::Serial(field(data)?, field(data)?),
                _ => return None,
            });
        }
        data.is_empty().then_some(list)
    }

    /// `None` si algo no cabe en el formato.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&u16::try_from(self.trusted.len()).ok()?.to_be_bytes());
        for a in &self.trusted {
            out.extend_from_slice(&a.distrust_after.unwrap_or(0).to_be_bytes());
            put(&mut out, a.der)?;
        }
        out.extend_from_slice(&u16::try_from(self.distrusted.len()).ok()?.to_be_bytes());
        for d in &self.distrusted {
            match d {
                Distrusted::Key(spki) => {
                    out.push(0);
                    put(&mut out, spki)?;
                }
                Distrusted::Serial(issuer, serial) => {
                    out.push(1);
                    put(&mut out, issuer)?;
                    put(&mut out, serial)?;
                }
            }
        }
        Some(out)
    }
}

/// Lo que identifica a un ancla (RFC 5280, 6.1.1): nombre y clave.
type Identity = (Vec<u8>, Vec<u8>);

fn identity(c: &Certificate<'_>) -> Identity {
    (c.subject.to_vec(), c.spki.to_vec())
}

/// El `SubjectPublicKeyInfo` de un certificado, sin mirar nada de lo demas.
fn public_key_of(certificate: &[u8]) -> Option<&[u8]> {
    let mut outer = Reader::new(der::single(certificate, der::SEQUENCE)?);
    let tbs = outer.expect(der::SEQUENCE)?;
    let mut t = Reader::new(tbs);
    t.optional(der::CTX0)?;
    t.expect(der::INTEGER)?;
    // Algoritmo, emisor, validez y sujeto.
    for _ in 0..4 {
        t.expect(der::SEQUENCE)?;
    }
    let rest = t.remaining();
    t.expect(der::SEQUENCE)?;
    Some(&rest[..rest.len() - t.remaining().len()])
}

/// Las anclas que salen de `list` y de los ficheros del sistema.
pub fn trust_anchors(list: &List<'static>, files: &TrustFiles) -> TrustAnchors {
    let mut anchors = TrustAnchors::new();
    for d in &list.distrusted {
        match d {
            Distrusted::Key(spki) => anchors.distrust_key(spki),
            Distrusted::Serial(issuer, serial) => anchors.distrust_serial(issuer, serial),
        }
    }

    // Lo del administrador que puede ser un ancla, y las claves que no son para servidores.
    let mut admin: Vec<Vec<u8>> = Vec::new();
    let mut restricted: HashSet<Vec<u8>> = HashSet::new();
    let sources = [(&files.added, true, true), (&files.added_marked, true, false), (&files.blocked, false, false), (&files.marked, false, false)];
    for (group, gives_trust, plain_counts) in sources {
        let blocked = std::ptr::eq(group, &files.blocked);
        for item in group.iter().flat_map(|f| local::read(f)) {
            match item {
                Item::Cert(der, trust) if blocked || trust == Trust::Distrusted => {
                    // Para quitar confianza basta la clave, aunque el certificado no sea DER
                    // estricto; si ni eso se lee, no hay conexiones (`is_unreadable`).
                    match public_key_of(&der) {
                        Some(spki) => anchors.distrust_key(spki),
                        None => anchors.mark_unreadable(),
                    }
                }
                Item::Key(spki, trust) if blocked || trust == Trust::Distrusted => anchors.distrust_key(&spki),
                Item::Serial(issuer, serial, trust) if blocked || trust == Trust::Distrusted => anchors.distrust_serial(&issuer, &serial),
                Item::NotForServers(spki) => {
                    restricted.insert(spki);
                }
                Item::Cert(der, trust) if gives_trust && (trust == Trust::Server || (plain_counts && trust == Trust::Unmarked)) => admin.push(der),
                _ => {}
            }
        }
    }
    admin.retain(|der| Certificate::parse(der).is_ok_and(|c| !restricted.contains(c.spki)));

    let admin_ids: HashSet<Identity> = admin.iter().filter_map(|d| Certificate::parse(d).ok().map(|c| identity(&c))).collect();
    let bundle: Option<HashSet<Identity>> = files.bundle.as_ref().map(|pem| {
        let certs = local::read(pem).into_iter().filter_map(|item| match item {
            Item::Cert(der, Trust::Unmarked) => Some(der),
            _ => None,
        });
        certs.filter_map(|d| Certificate::parse(&d).ok().map(|c| identity(&c))).collect()
    });

    let mut public: HashSet<Identity> = HashSet::new();
    for a in &list.trusted {
        let Ok(c) = Certificate::parse(a.der) else { continue };
        if let Some((_, names)) = IMPOSED_NAMES.iter().find(|(hash, _)| *hash == Sha256::digest(a.der)) {
            anchors.impose_names(c.spki, names);
        }
        let id = identity(&c);
        if bundle.as_ref().is_none_or(|b| b.contains(&id)) || admin_ids.contains(&id) {
            anchors.add_public(Cow::Borrowed(a.der), a.distrust_after);
        }
        public.insert(id);
    }
    // Otra copia de una publica no la saca de sus reglas.
    for der in admin {
        if Certificate::parse(&der).is_ok_and(|c| !public.contains(&identity(&c))) {
            anchors.add(der);
        }
    }
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x509::chain::CertKey;
    use crate::x509::display_name;

    #[test]
    fn el_formato_de_la_lista() {
        let l = List {
            trusted: vec![Authority { der: b"uno", distrust_after: None }, Authority { der: b"dos", distrust_after: Some(5) }],
            distrusted: vec![Distrusted::Key(b"clave"), Distrusted::Serial(b"emisor", &[5])],
        };
        let data = l.encode().unwrap();
        assert_eq!(List::decode(&data), Some(l));
        for n in 0..data.len() {
            assert_eq!(List::decode(&data[..n]), None, "{n}");
        }
        assert_eq!(List::decode(&[&data[..], &[0]].concat()), None);
    }

    /// Los invariantes de `data/autoridades.bin`, y que es el que dice su aviso.
    #[test]
    fn la_lista_del_ejecutable() {
        let l = List::decode(BUILTIN).unwrap();
        assert_eq!(l.encode().as_deref(), Some(BUILTIN));
        assert!((100..400).contains(&l.trusted.len()), "{}", l.trusted.len());
        let mut names = HashSet::new();
        let mut previous = [0u8; 32];
        for a in &l.trusted {
            let c = Certificate::parse(a.der).unwrap();
            let who = display_name(c.subject);
            // Ordenadas por huella y sin repetir.
            let digest = Sha256::digest(a.der);
            assert!(digest > previous, "{who}");
            previous = digest;
            assert!(names.insert((c.subject, c.spki)), "{who}");
            // Raices: autoemitidas, CA y con una clave que la cadena admite.
            assert_eq!(c.issuer, c.subject, "{who}");
            assert!(matches!(c.extensions.basic_constraints, Some((true, _))), "{who}");
            assert!(CertKey::from_spki(c.spki).is_some(), "{who}");
            assert!(!c.extensions.unknown_critical && !c.extensions.policy_constraints, "{who}");
            assert!(a.distrust_after.is_none_or(|t| t > c.not_before && t < c.not_after), "{who}");
        }
        assert!(l.trusted.iter().any(|a| a.distrust_after.is_some()));
        // Cada limite es de una autoridad de la lista.
        for (hash, _) in IMPOSED_NAMES {
            assert!(l.trusted.iter().any(|a| Sha256::digest(a.der) == *hash));
        }
        assert_eq!(trust_anchors(&l, &TrustFiles::default()).imposed_names.len(), IMPOSED_NAMES.len());
        let notice = include_str!("../../data/AVISO.txt");
        let hex: String = Sha256::digest(BUILTIN).iter().map(|b| format!("{b:02x}")).collect();
        let dated = l.trusted.iter().filter(|a| a.distrust_after.is_some()).count();
        assert!(notice.contains(&format!("SHA-256 de la salida:  {hex}\n")));
        assert!(notice.contains(&format!("Autoridades:           {} ({dated} con fecha de desconfianza)\n", l.trusted.len())));
        assert!(notice.contains(&format!("Marcadas no fiables:   {}\n", l.distrusted.len())));
    }
}
