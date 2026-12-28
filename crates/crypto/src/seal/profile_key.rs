//! La clave del perfil en Linux y el formato de lo que se sella con ella.
//!
//! En el perfil: `llave/clave` (32 bytes del azar del sistema; carpeta 0700, archivo 0600) y `llave.marca`
//! (`HKDF-Expand(clave, "... comprobacion")`), que dice que el perfil ya tiene clave y cual. Con la marca puesta, o sin
//! ella y con algo ya sellado en el perfil, no se crea otra: si la clave falta, no cuadra o no se puede usar, no se
//! sella y no se toca nada.
//!
//! Lo sellado: `SLLV`, version (1), origen de la clave (1; 1: el archivo), identificador de la clave (8), sal (32),
//! cifrado y etiqueta (16). Cada vez, una sal nueva y con ella una clave de un solo uso
//! `HKDF-Expand(clave, "... sellado" || cabecera)` para AES-256-GCM con nonce cero: no se repite nunca un par de clave
//! y nonce sin llevar ninguna cuenta en disco. Dato asociado: la cabecera y la entropia. Otro origen (el llavero del
//! escritorio) sera otro numero: lo sellado con el archivo se seguira abriendo con el.

use std::fmt;
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use sillar_sys::secret::{self, LEN, Locked};

use super::CryptoError;
use crate::prim::{AesGcm, HashKind, Hmac};
use crate::{ct_eq, wipe};

const DIR: &str = "llave";
const FILE: &str = "clave";
const MARK: &str = "llave.marca";

const MAGIC: &[u8; 4] = b"SLLV";
const VERSION: u8 = 1;
const FROM_FILE: u8 = 1;
const ID: usize = 8;
/// Firma, version, origen, identificador y sal.
const HEADER: usize = 6 + ID + LEN;
const TAG: usize = 16;
const NONCE: [u8; 12] = [0; 12];

const CHECK_LABEL: &[u8] = b"sillar-perfil-v1 comprobacion";
const SEAL_LABEL: &[u8] = b"sillar-perfil-v1 sellado";

/// Por que no se puede usar la clave del perfil. No lleva nada de ella.
#[derive(Debug)]
pub enum Unusable {
    /// El perfil tenia clave y ya no esta.
    Lost,
    /// No es la que tenia el perfil (danada o cambiada).
    Changed,
    /// No se puede leer o crear: permisos, tipo de archivo, disco lleno, solo lectura...
    Io(io::Error),
}

impl From<io::Error> for Unusable {
    fn from(e: io::Error) -> Unusable {
        Unusable::Io(e)
    }
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unusable::Lost => write!(f, "falta {DIR}/{FILE} y el perfil ya tenia clave"),
            Unusable::Changed => write!(f, "{DIR}/{FILE} no es la clave que dice {MARK}"),
            Unusable::Io(e) => write!(f, "{e}"),
        }
    }
}

/// Si en el perfil (sus archivos y los de la red, que se escriben en cada sesion) hay algo sellado con una clave.
fn sealed_data(profile: &Path) -> io::Result<bool> {
    // La firma va tras la cabecera del archivo, que es corta.
    const HEAD: u64 = 16;
    let start = [MAGIC[0], MAGIC[1], MAGIC[2], MAGIC[3], VERSION, FROM_FILE];
    for dir in [profile.to_path_buf(), profile.join("red")] {
        let entries = match std::fs::read_dir(dir) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            // Ni enlaces ni tuberias.
            if !entry.file_type()?.is_file() {
                continue;
            }
            let mut head = Vec::new();
            match File::open(entry.path()) {
                // Un temporal de otro arranque que ya no esta.
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                file => file?.take(HEAD).read_to_end(&mut head)?,
            };
            if head.windows(start.len()).any(|w| w == start) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// La clave de un perfil, en memoria que no sale en los volcados y se borra al soltarla.
pub struct ProfileKey {
    key: Locked,
    id: [u8; ID],
}

/// `HKDF-Expand(key, label || context, 32)` (RFC 5869) sin copias en memoria dinamica.
fn derive(key: &[u8; LEN], label: &[u8], context: &[u8], out: &mut [u8; LEN]) {
    let mut mac = Hmac::new(HashKind::Sha256, key);
    mac.update(label);
    mac.update(context);
    mac.update(&[1]);
    mac.finish_en(out);
}

impl ProfileKey {
    /// La del perfil de `profile`, creandola si nunca tuvo. Dos arranques a la vez acaban con la misma.
    pub fn open(profile: &Path) -> Result<ProfileKey, Unusable> {
        let dir = profile.join(DIR);
        let path = dir.join(FILE);
        let mark = profile.join(MARK);
        let mut known = [0u8; LEN];
        let marked = secret::read_private(&mark, &mut known)?;
        let absent = || std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == io::ErrorKind::NotFound);
        // Se vuelve a mirar: otro arranque puede haberla creado, y sellado algo con ella, mientras se buscaba.
        if absent() && (marked || sealed_data(profile)?) && absent() {
            return Err(Unusable::Lost);
        }
        secret::private_dir(&dir)?;
        let mut key = Locked::new()?;
        if !secret::read_private(&path, key.bytes_mut())? {
            if marked {
                return Err(Unusable::Lost);
            }
            let mut fresh = Locked::new()?;
            sillar_sys::random::bytes(fresh.bytes_mut())?;
            secret::create_private(&path, fresh.bytes())?;
            // La que ha quedado: la de este arranque o la del que se adelanto.
            if !secret::read_private(&path, key.bytes_mut())? {
                return Err(Unusable::Lost);
            }
        }
        let mut check = [0u8; LEN];
        derive(key.bytes(), CHECK_LABEL, &[], &mut check);
        if !marked {
            // La clave, en disco antes que la marca: quien la creo puede no haber acabado.
            secret::sync_dir(&dir)?;
            secret::sync_dir(profile)?;
            secret::create_private(&mark, &check)?;
            if !secret::read_private(&mark, &mut known)? {
                return Err(Unusable::Lost);
            }
        }
        if !ct_eq(&check, &known) {
            return Err(Unusable::Changed);
        }
        let mut id = [0u8; ID];
        id.copy_from_slice(&check[..ID]);
        Ok(ProfileKey { key, id })
    }

    /// El cifrador de un solo uso de la cabecera `header`.
    fn cipher(&self, header: &[u8]) -> Result<AesGcm, CryptoError> {
        let mut once = [0u8; LEN];
        derive(self.key.bytes(), SEAL_LABEL, header, &mut once);
        let cipher = AesGcm::new(&once);
        wipe(&mut once);
        cipher.map_err(|_| CryptoError::UNAVAILABLE)
    }

    pub fn seal(&self, plain: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let mut salt = [0u8; LEN];
        sillar_sys::crypto::random_bytes(&mut salt)?;
        let mut out = Vec::with_capacity(HEADER + plain.len() + TAG);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&[VERSION, FROM_FILE]);
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&salt);
        let cipher = self.cipher(&out)?;
        let aad = [&out[..], entropy].concat();
        out.extend_from_slice(plain);
        let tag = cipher.seal(&NONCE, &aad, &mut out[HEADER..]).map_err(|_| CryptoError::UNAVAILABLE)?;
        out.extend_from_slice(&tag);
        Ok(out)
    }

    pub fn unseal(&self, data: &[u8], entropy: &[u8]) -> Result<Vec<u8>, CryptoError> {
        const BAD: CryptoError = CryptoError::UNAVAILABLE;
        let (header, rest) = data.split_at_checked(HEADER).ok_or(BAD)?;
        let (body, tag) = rest.split_last_chunk::<TAG>().ok_or(BAD)?;
        if header[..4] != *MAGIC || header[4] != VERSION || header[5] != FROM_FILE || header[6..6 + ID] != self.id {
            return Err(BAD);
        }
        let aad = [header, entropy].concat();
        let mut plain = body.to_vec();
        match self.cipher(header)?.open(&NONCE, &aad, &mut plain, tag) {
            Ok(true) => Ok(plain),
            _ => Err(BAD),
        }
    }
}

#[cfg(test)]
mod tests;
