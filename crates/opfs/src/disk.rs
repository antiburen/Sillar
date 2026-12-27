//! El indice en disco de un origen: un registro al que se anade.
//!
//! La carpeta del origen tiene `index` y un archivo `<numero>.dat` por cada archivo de la pagina.
//! `index` es una firma, un byte de cifrado y registros `u32` de longitud, `u32` de CRC-32 y
//! contenido (sellado si el perfil cifra): el primero dice de que particion y origen es la carpeta
//! y los demas son cambios en el arbol. Al leer, el primer registro roto o incompleto termina el
//! archivo (un corte a medio anadir). Cuando crece mucho mas que lo que describe, se reescribe en
//! un temporal que se renombra encima.

use crate::sealed::Key;
use sillar_codec::checksum::crc32;
use sillar_store::Cipher;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"SILOPFS\x01";
pub(crate) const INDEX: &str = "index";
pub(crate) const INDEX_TEMP: &str = "index.tmp";
/// El indice tal como estaba antes de recortarle una cola a medias. Con el, lo que no tiene entrada
/// no se borra: la cola pudo nombrarlo.
pub(crate) const INDEX_TORN: &str = "index.cola";
/// Indice mas grande que se lee: muy por encima de lo que dan los topes de entradas y nombres.
const MAX_INDEX: u64 = 256 << 20;
/// Cuanto del principio se da a [`Cipher::lost`] para reconocer un indice.
const MARKED: usize = 64 << 10;
/// Registro mas grande que se lee o escribe.
const MAX_RECORD: usize = 16 << 20;

/// Un cambio en el arbol.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Record {
    /// La entrada `id` esta en `parent` con este nombre (nueva, movida o con otro contenido).
    Put {
        id: u64,
        parent: u64,
        name: String,
        directory: bool,
        number: u64,
        /// La clave de sus datos (solo de un archivo).
        key: Key,
    },
    /// La entrada `id` y lo de debajo se fueron.
    Del { id: u64 },
}

impl Record {
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Record::Put { id, parent, name, directory, number, key } => {
                out.push(1);
                out.extend_from_slice(&id.to_le_bytes());
                out.extend_from_slice(&parent.to_le_bytes());
                out.push(u8::from(*directory));
                out.extend_from_slice(&number.to_le_bytes());
                if !directory {
                    out.extend_from_slice(&key.0);
                }
                put_text(out, name);
            }
            Record::Del { id } => {
                out.push(2);
                out.extend_from_slice(&id.to_le_bytes());
            }
        }
    }

    fn decode_all(mut b: &[u8]) -> Option<Vec<Record>> {
        let mut out = Vec::new();
        while !b.is_empty() {
            out.push(match take(&mut b, 1)?[0] {
                1 => {
                    let (id, parent) = (number(&mut b)?, number(&mut b)?);
                    let directory = match take(&mut b, 1)?[0] {
                        0 => false,
                        1 => true,
                        _ => return None,
                    };
                    let n = number(&mut b)?;
                    let key = Key(if directory { [0; 32] } else { take(&mut b, 32)?.try_into().ok()? });
                    Record::Put { id, parent, name: text(&mut b)?, directory, number: n, key }
                }
                2 => Record::Del { id: number(&mut b)? },
                _ => return None,
            });
        }
        Some(out)
    }
}

fn put_text(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, rest) = b.split_at_checked(n)?;
    *b = rest;
    Some(head)
}

fn number(b: &mut &[u8]) -> Option<u64> {
    Some(u64::from_le_bytes(take(b, 8)?.try_into().ok()?))
}

fn text(b: &mut &[u8]) -> Option<String> {
    let n = u32::from_le_bytes(take(b, 4)?.try_into().ok()?) as usize;
    String::from_utf8(take(b, n)?.to_vec()).ok()
}

/// Por que no se ha leido un indice.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Bad {
    /// No ahora: tomado por otro programa, o el sistema no lo descifra.
    Unread,
    /// No es un indice entero, o ya no se va a descifrar.
    Damaged,
}

/// Lo leido de un indice.
#[derive(Debug)]
pub(crate) struct Loaded {
    pub partition: String,
    pub origin: String,
    pub records: Vec<Record>,
    /// Bytes buenos: lo que sigue es un registro a medias.
    pub good: u64,
    /// Sin cola a medias.
    pub clean: bool,
    /// Registros tras la cabecera: cada uno se abre aparte.
    pub frames: usize,
}

/// El indice abierto para anadir.
pub(crate) struct Log {
    dir: PathBuf,
    cipher: Option<Arc<dyn Cipher>>,
    file: File,
    pub bytes: u64,
    pub frames: usize,
}

fn frame(cipher: Option<&Arc<dyn Cipher>>, plain: &[u8]) -> Option<Vec<u8>> {
    let sealed;
    let body = match cipher {
        Some(c) => {
            sealed = c.seal(plain)?;
            &sealed
        }
        None => plain,
    };
    if body.len() > MAX_RECORD {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() + 8);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(body).to_le_bytes());
    out.extend_from_slice(body);
    Some(out)
}

fn header(cipher: Option<&Arc<dyn Cipher>>, partition: &str, origin: &str) -> Option<Vec<u8>> {
    let mut plain = vec![0];
    put_text(&mut plain, partition);
    put_text(&mut plain, origin);
    let mut out = MAGIC.to_vec();
    out.push(u8::from(cipher.is_some()));
    out.extend_from_slice(&frame(cipher, &plain)?);
    Some(out)
}

/// Si `rest`, el final de un indice que no se lee, puede ser un anadido cortado: detras de lo ultimo
/// que se empezo a escribir no hay nada. Si lo hay, el indice esta estropeado.
fn torn(rest: &[u8]) -> bool {
    let Some(n) = rest.first_chunk::<4>().map(|n| u32::from_le_bytes(*n) as usize) else { return true };
    rest.iter().all(|&b| b == 0) || (n <= MAX_RECORD && n + 8 >= rest.len())
}

/// De quien dice ser la carpeta `dir` (particion, origen), leyendo solo su cabecera.
pub(crate) fn owner(dir: &Path, cipher: Option<&Arc<dyn Cipher>>) -> Option<(String, String)> {
    let mut file = File::open(dir.join(INDEX)).ok()?;
    let mut start = [0; 17];
    file.read_exact(&mut start).ok()?;
    let sealed = start.strip_prefix(MAGIC)?[0] != 0;
    let n = u32::from_le_bytes(*start[9..].first_chunk()?) as usize;
    if n > MARKED {
        return None;
    }
    let mut body = vec![0; n];
    file.read_exact(&mut body).ok()?;
    let plain = if sealed { cipher?.open(&body)? } else { body };
    let mut head = plain.strip_prefix(&[0])?;
    Some((text(&mut head)?, text(&mut head)?))
}

/// Lee el indice de `dir`; `Ok(None)`: no hay.
pub(crate) fn load(dir: &Path, cipher: Option<&Arc<dyn Cipher>>) -> Result<Option<Loaded>, Bad> {
    let path = dir.join(INDEX);
    let mut file = match File::open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(Bad::Unread),
    };
    if file.metadata().map_err(|_| Bad::Unread)?.len() > MAX_INDEX {
        return Err(Bad::Damaged);
    }
    let mut data = Vec::new();
    file.read_to_end(&mut data).map_err(|_| Bad::Unread)?;
    // De un formato posterior: esta, no se entiende y no se toca.
    if data.strip_prefix(&MAGIC[..7]).and_then(<[u8]>::first).is_some_and(|&v| v > MAGIC[7]) {
        return Err(Bad::Unread);
    }
    let sealed = match data.strip_prefix(MAGIC).and_then(|r| r.first()) {
        Some(0) => false,
        Some(1) => true,
        _ => return Err(Bad::Damaged),
    };
    let cipher = match (sealed, cipher) {
        (true, Some(c)) => Some(c),
        (true, None) => return Err(Bad::Unread),
        (false, _) => None,
    };
    let mut at = MAGIC.len() + 1;
    let mut payloads = Vec::new();
    let mut clean = true;
    while at < data.len() {
        let read = || -> Option<&[u8]> {
            let n = u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize;
            let crc = u32::from_le_bytes(data.get(at + 4..at + 8)?.try_into().ok()?);
            let body = data.get(at + 8..(at + 8).checked_add(n)?)?;
            (n > 0 && n <= MAX_RECORD && crc32(body) == crc).then_some(body)
        };
        let Some(body) = read() else {
            if !torn(&data[at..]) {
                return Err(Bad::Damaged);
            }
            clean = false;
            break;
        };
        let plain = match cipher {
            Some(c) => match c.open(body) {
                Some(p) => p,
                None if c.lost(&path, &data[..data.len().min(MARKED)]) => return Err(Bad::Damaged),
                None => return Err(Bad::Unread),
            },
            None => body.to_vec(),
        };
        payloads.push(plain);
        at += 8 + body.len();
    }
    if let Some(c) = cipher {
        c.found(&path);
    }
    let frames = payloads.len().saturating_sub(1);
    let mut payloads = payloads.into_iter();
    let head = payloads.next().ok_or(Bad::Damaged)?;
    let mut head = head.as_slice();
    if take(&mut head, 1) != Some(&[0]) {
        return Err(Bad::Damaged);
    }
    let (Some(partition), Some(origin)) = (text(&mut head), text(&mut head)) else { return Err(Bad::Damaged) };
    let mut records = Vec::new();
    for p in payloads {
        records.extend(Record::decode_all(&p).ok_or(Bad::Damaged)?);
    }
    Ok(Some(Loaded { partition, origin, records, good: at as u64, clean, frames }))
}

impl Log {
    /// Uno nuevo en `dir`, que se crea.
    pub(crate) fn create(dir: &Path, cipher: Option<Arc<dyn Cipher>>, partition: &str, origin: &str) -> Option<Log> {
        sillar_sys::system::create_private_dir_all(dir).ok()?;
        let head = header(cipher.as_ref(), partition, origin)?;
        let mut file = sillar_sys::system::private(OpenOptions::new().write(true).create_new(true)).open(dir.join(INDEX)).ok()?;
        file.write_all(&head).ok()?;
        Some(Log { dir: dir.to_path_buf(), cipher, file, bytes: head.len() as u64, frames: 0 })
    }

    /// El ya leido, para seguir tras sus `good` bytes buenos.
    pub(crate) fn open(dir: &Path, cipher: Option<Arc<dyn Cipher>>, good: u64, frames: usize) -> Option<Log> {
        let mut file = OpenOptions::new().write(true).open(dir.join(INDEX)).ok()?;
        if file.metadata().ok()?.len() > good && !dir.join(INDEX_TORN).exists() {
            std::fs::copy(dir.join(INDEX), dir.join(INDEX_TORN)).ok()?;
        }
        file.set_len(good).ok()?;
        file.seek(SeekFrom::Start(good)).ok()?;
        Some(Log { dir: dir.to_path_buf(), cipher, file, bytes: good, frames })
    }

    /// Anade los cambios como un solo registro: entran todos o ninguno.
    pub(crate) fn append(&mut self, records: &[Record]) -> bool {
        let mut plain = Vec::new();
        records.iter().for_each(|r| r.encode(&mut plain));
        let Some(bytes) = frame(self.cipher.as_ref(), &plain) else { return false };
        if self.file.write_all(&bytes).is_err() {
            // Lo que entrara a medias no puede quedar delante de lo siguiente.
            let _ = self.file.set_len(self.bytes);
            let _ = self.file.seek(SeekFrom::Start(self.bytes));
            return false;
        }
        self.bytes += bytes.len() as u64;
        self.frames += 1;
        true
    }

    pub(crate) fn sync(&self) -> bool {
        self.file.sync_data().is_ok()
    }

    /// Lo deja con solo `records`: el archivo es el de antes o el nuevo, entero.
    pub(crate) fn rewrite(&mut self, partition: &str, origin: &str, records: &[Record]) -> bool {
        let temp = self.dir.join(INDEX_TEMP);
        let write = || -> Option<(File, u64)> {
            let mut bytes = header(self.cipher.as_ref(), partition, origin)?;
            for chunk in records.chunks(1024) {
                let mut plain = Vec::new();
                chunk.iter().for_each(|r| r.encode(&mut plain));
                bytes.extend_from_slice(&frame(self.cipher.as_ref(), &plain)?);
            }
            let mut file = sillar_sys::system::private(OpenOptions::new().write(true).create(true).truncate(true)).open(&temp).ok()?;
            file.write_all(&bytes).ok()?;
            file.sync_data().ok()?;
            Some((file, bytes.len() as u64))
        };
        let Some((file, bytes)) = write() else {
            let _ = std::fs::remove_file(&temp);
            return false;
        };
        if std::fs::rename(&temp, self.dir.join(INDEX)).is_err() {
            drop(file);
            let _ = std::fs::remove_file(&temp);
            return false;
        }
        (self.file, self.bytes, self.frames) = (file, bytes, records.len().div_ceil(1024));
        true
    }
}
