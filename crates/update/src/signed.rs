//! El sobre firmado y su verificacion. El cuerpo no se analiza hasta que las dos firmas valen.

use sillar_crypto::{eddsa, prim::Sha256};

use crate::manifest::{Artifact, Manifest, is_name, lines};
use crate::version::{Version, number};
use crate::{Error, MAX_SIGNED, PRODUCT};

const FIRST_LINE: &str = "sillar-firmado 1";
const SEPARATOR: &str = "\n---\n";
const AUTHORIZATION_DOMAIN: &[u8] = b"sillar-autorizacion-v1\0";
const MANIFEST_DOMAIN: &[u8] = b"sillar-manifiesto-v1\0";
/// Lineas `firma` como mucho.
const MAX_SIGNATURES: usize = 4;

/// Las dos raices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    A,
    B,
}

impl Root {
    pub fn name(self) -> &'static str {
        match self {
            Root::A => "A",
            Root::B => "B",
        }
    }

    pub fn parse(text: &str) -> Option<Root> {
        [Root::A, Root::B].into_iter().find(|r| r.name() == text)
    }
}

/// En quien se confia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trust {
    /// Las publicas de las raices A y B; `None`: sin definir, y nada de lo que autorice vale.
    pub roots: [Option<[u8; 32]>; 2],
    /// No se admite una clave de publicacion de una epoca anterior.
    pub min_epoch: u32,
}

/// Las raices de este programa: las publicas que dio el dueno, cuyas privadas estan fuera de linea.
/// Una version publicada solo admite actualizaciones de estas: cambiarlas es un cambio propio y revisado.
pub const TRUST: Trust = Trust { roots: [Some(ROOT_A), Some(ROOT_B)], min_epoch: 1 };
const ROOT_A: [u8; 32] = [
    0xdd, 0xdd, 0xf3, 0x7e, 0x35, 0x06, 0x04, 0x17, 0x34, 0x79, 0xfa, 0xa9, 0x96, 0xf6, 0x66, 0x76, 0x65, 0x70, 0x50, 0x7f, 0xbb, 0xf8, 0x7f, 0x8b, 0xb9, 0xa4,
    0x12, 0x20, 0x33, 0x24, 0xea, 0x35,
];
const ROOT_B: [u8; 32] = [
    0xbf, 0xb1, 0x4b, 0x2a, 0x50, 0x63, 0x5b, 0x65, 0xd4, 0xa3, 0x45, 0xcf, 0xc0, 0x9a, 0x13, 0x5e, 0x2f, 0xe5, 0x0c, 0x88, 0xd6, 0xe8, 0x83, 0x47, 0x50, 0x97,
    0xe9, 0x27, 0x6a, 0xa9, 0xb5, 0x9c,
];

/// La autorizacion de una clave de publicacion, firmada por una raiz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Authorization {
    pub root: Root,
    pub epoch: u32,
    pub key: [u8; 32],
    pub signature: [u8; 64],
}

impl Authorization {
    /// La raiz de semilla `root_seed` autoriza `key` con la epoca `epoch`.
    pub fn sign(root: Root, root_seed: &[u8; 32], epoch: u32, key: [u8; 32]) -> Result<Authorization, Error> {
        if epoch == 0 {
            return Err(Error::Malformed("epoch 0"));
        }
        let signature = eddsa::sign(root_seed, &authorization_message(epoch, &key)).map_err(|_| Error::Crypto)?;
        Ok(Authorization { root, epoch, key, signature })
    }

    /// Si la firmo la raiz de publica `root`.
    pub fn signed_by(&self, root: &[u8; 32]) -> bool {
        eddsa::verify(root, &authorization_message(self.epoch, &self.key), &self.signature)
    }

    /// Su linea, sin el `\n`.
    pub fn line(&self) -> String {
        format!("autorizacion {} {} {} {}", self.root.name(), self.epoch, to_hex(&self.key), to_hex(&self.signature))
    }

    pub fn parse_line(line: &str) -> Result<Authorization, Error> {
        let bad = Error::Malformed("autorizacion");
        let mut parts = line.split(' ');
        let (Some("autorizacion"), Some(root), Some(epoch), Some(key), Some(signature), None) =
            (parts.next(), parts.next(), parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(bad);
        };
        let epoch = number(epoch).and_then(|n| u32::try_from(n).ok()).filter(|&n| n > 0).ok_or(bad)?;
        Ok(Authorization { root: Root::parse(root).ok_or(bad)?, epoch, key: hex(key).ok_or(bad)?, signature: hex(signature).ok_or(bad)? })
    }
}

fn authorization_message(epoch: u32, key: &[u8; 32]) -> Vec<u8> {
    [AUTHORIZATION_DOMAIN, &epoch.to_be_bytes(), key].concat()
}

fn manifest_message(epoch: u32, body: &str) -> Vec<u8> {
    [MANIFEST_DOMAIN, &epoch.to_be_bytes(), body.as_bytes()].concat()
}

/// Firma `body` tal como esta, byte a byte, con la clave de publicacion que autoriza `auth`. No
/// firma lo que el verificador no leeria.
pub fn sign_manifest(body: &str, auth: &Authorization, seed: &[u8; 32]) -> Result<Vec<u8>, Error> {
    Manifest::parse(body)?;
    if eddsa::public_key(seed).map_err(|_| Error::Crypto)? != auth.key {
        return Err(Error::Malformed("the authorization is for another key"));
    }
    let signature = eddsa::sign(seed, &manifest_message(auth.epoch, body)).map_err(|_| Error::Crypto)?;
    let out = format!("{FIRST_LINE}\n{}\nfirma ed25519 {}{SEPARATOR}{body}", auth.line(), to_hex(&signature)).into_bytes();
    if out.len() > MAX_SIGNED {
        return Err(Error::TooLarge);
    }
    Ok(out)
}

/// Lo que se recuerda del ultimo manifiesto bueno, para no volver atras.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Seen {
    pub epoch: u32,
    pub serial: u64,
    /// El mayor `emitido` de esa epoca: el reloj no cuenta si va por detras.
    pub issued: u64,
    /// SHA-256 del cuerpo de esa serie.
    pub body: [u8; 32],
    /// La publica de la raiz que autorizo lo visto.
    pub root: [u8; 32],
}

/// Un manifiesto que vale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub manifest: Manifest,
    pub epoch: u32,
    /// Lo que hay que recordar desde ahora.
    pub seen: Seen,
    /// La hora con la que se ha juzgado: el reloj, o lo ultimo emitido si va atrasado.
    pub now: u64,
    artifact: usize,
}

impl Verified {
    /// Lo de la plataforma pedida.
    pub fn artifact(&self) -> &Artifact {
        &self.manifest.artifacts[self.artifact]
    }

    /// Si hay que ponerlo sobre la version `current` en un Windows `os`: nunca una igual o menor,
    /// ni una detenida, ni una que pida un sistema mas nuevo.
    pub fn applies(&self, current: Version, os: Version) -> bool {
        !self.manifest.stopped && self.manifest.version > current && os >= self.manifest.windows_min
    }
}

/// Verifica un manifiesto firmado del canal `channel` que traiga algo para `platform`. `seen`: lo
/// recordado del anterior; `clock`: la hora del equipo, en segundos Unix.
pub fn verify(data: &[u8], trust: &Trust, channel: &str, platform: &str, seen: &Seen, clock: u64) -> Result<Verified, Error> {
    if data.len() > MAX_SIGNED {
        return Err(Error::TooLarge);
    }
    let text = std::str::from_utf8(data).map_err(|_| Error::Malformed("not UTF-8"))?;
    let at = text.find(SEPARATOR).ok_or(Error::Malformed("no separator"))?;
    let (head, body) = (&text[..at + 1], &text[at + SEPARATOR.len()..]);
    let (auth, signature) = envelope(head)?;

    let root = trust.roots[auth.root as usize].ok_or(Error::NoRoot)?;
    // Lo visto con una raiz que este programa ya no admite no cuenta: quien la robara pudo poner la
    // epoca mas alta que hay, y retirarla tiene que sacar al cliente de ahi.
    let seen = if trust.roots.contains(&Some(seen.root)) { *seen } else { Seen::default() };
    if auth.epoch < trust.min_epoch || auth.epoch < seen.epoch {
        return Err(Error::OldEpoch);
    }
    if !auth.signed_by(&root) || !eddsa::verify(&auth.key, &manifest_message(auth.epoch, body), &signature) {
        return Err(Error::BadSignature);
    }

    let manifest = Manifest::parse(body)?;
    if manifest.product != PRODUCT {
        return Err(Error::Product);
    }
    if manifest.channel != channel {
        return Err(Error::Channel);
    }
    let artifact = manifest.artifacts.iter().position(|a| a.platform == platform).ok_or(Error::Platform)?;

    let digest = Sha256::digest(body.as_bytes());
    // Con una epoca nueva no cuenta nada de la anterior, ni la serie ni las fechas: una clave
    // robada no puede dejar al cliente sin poder salir de lo que firmo.
    let same = auth.epoch == seen.epoch;
    if same && (manifest.serial < seen.serial || (manifest.serial == seen.serial && digest != seen.body)) {
        return Err(Error::OldSerial);
    }
    let floor = if same { seen.issued } else { 0 };
    let now = clock.max(floor).max(manifest.issued);
    if now > manifest.expires {
        return Err(Error::Expired);
    }
    let seen = Seen { epoch: auth.epoch, serial: manifest.serial, issued: floor.max(manifest.issued), body: digest, root };
    Ok(Verified { manifest, epoch: auth.epoch, seen, now, artifact })
}

/// Las lineas de delante del separador: la primera, una autorizacion y las firmas, una de ellas
/// Ed25519.
fn envelope(head: &str) -> Result<(Authorization, [u8; 64]), Error> {
    let lines = lines(head)?;
    let [first, auth, signatures @ ..] = lines.as_slice() else { return Err(Error::Malformed("header")) };
    if *first != FIRST_LINE || signatures.len() > MAX_SIGNATURES {
        return Err(Error::Malformed("header"));
    }
    let auth = Authorization::parse_line(auth)?;
    let mut ours = None;
    for line in signatures {
        let bad = Error::Malformed("firma");
        let mut parts = line.split(' ');
        let (Some("firma"), Some(algorithm), Some(value), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
            return Err(bad);
        };
        if !is_name(algorithm) || value.is_empty() || !value.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(bad);
        }
        if algorithm == "ed25519" && ours.replace(hex(value).ok_or(bad)?).is_some() {
            return Err(bad);
        }
    }
    Ok((auth, ours.ok_or(Error::Malformed("no ed25519 signature"))?))
}

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `N` bytes en hexadecimal en minuscula.
pub(crate) fn hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let text = text.as_bytes();
    if text.len() != 2 * N {
        return None;
    }
    let mut out = [0; N];
    for (o, pair) in out.iter_mut().zip(text.as_chunks::<2>().0) {
        *o = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(out)
}
