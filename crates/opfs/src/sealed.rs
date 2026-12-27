//! Los datos de un archivo en disco, cifrados por bloques con AES-256-GCM y una clave propia de
//! cada archivo (que va en el indice sellado).
//!
//! El bloque `i` es un registro de [`RECORD`] bytes en la posicion `i * RECORD` (alineado, para que
//! escribir uno no toque los sectores de otro): generacion, longitud, nonce, texto cifrado y
//! etiqueta. El nonce es aleatorio en cada escritura y los datos asociados llevan el numero del
//! archivo, el del bloque, la generacion y la longitud: un registro no vale en otro sitio. Un
//! registro a ceros es un hueco, y el ultimo dice con su longitud cuanto mide el archivo.
//!
//! Al escribir en el sitio (`createSyncAccessHandle`), lo que ya estaba a salvo en disco no se
//! pisa: hay una segunda copia del archivo (`.sh`, con la misma disposicion) y el bloque se escribe
//! en la que no tiene la version guardada. Vale la de mayor generacion que se descifre; un corte a
//! media escritura deja la anterior. Sin version anterior, el bloque roto se lee a ceros.

use sillar_files::Content;
use sillar_sys::crypto::keys::AesGcmKey;
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::SystemTime;

/// Bytes de un registro. Medido (ver `bench.rs`).
pub(crate) const RECORD: usize = 16 << 10;
/// Generacion, longitud y nonce.
const HEADER: usize = 8 + 4 + 12;
const TAG: usize = 16;
const OVERHEAD: usize = HEADER + TAG;
// Lo que el renderer guarda va alineado a lo que aqui se cifra junto.
const _: () = assert!(RECORD - OVERHEAD == sillar_protocol::limits::FS_BLOCK);

/// La clave de un archivo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Key(pub [u8; 32]);

impl std::fmt::Debug for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    pub(crate) fn random() -> io::Result<Key> {
        let mut k = [0; 32];
        sillar_sys::crypto::random_bytes(&mut k).map_err(|_| io::Error::other("sin azar"))?;
        Ok(Key(k))
    }
}

/// El archivo de datos `number`, su segunda copia y el temporal de un escritor.
pub(crate) fn data_name(number: u64) -> String {
    format!("{number:x}.dat")
}
pub(crate) fn shadow_name(number: u64) -> String {
    format!("{number:x}.sh")
}
pub(crate) fn temp_name(number: u64) -> String {
    format!("{number:x}.tmp")
}

/// El numero de un archivo de datos nuestro (`<hex>.dat`, `.sh` o `.tmp`) y su extension.
pub(crate) fn parse_name(name: &str) -> Option<(u64, &str)> {
    let (stem, ext) = name.split_once('.')?;
    let ours = !stem.is_empty() && !stem.starts_with('0') && stem.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if !ours || !matches!(ext, "dat" | "sh" | "tmp") {
        return None;
    }
    Some((u64::from_str_radix(stem, 16).ok()?, ext))
}

/// Bytes de texto de un registro de `record`.
fn payload(record: usize) -> u64 {
    (record - OVERHEAD) as u64
}

/// Lo que mide un archivo cuyo registro cifrado mide `len`.
pub(crate) fn logical(len: u64, record: usize) -> u64 {
    let r = record as u64;
    len / r * payload(record) + (len % r).saturating_sub(OVERHEAD as u64).min(payload(record))
}

fn physical(size: u64, record: usize) -> u64 {
    let rest = size % payload(record);
    size / payload(record) * record as u64 + if rest == 0 { 0 } else { rest + OVERHEAD as u64 }
}

fn fill(file: &mut File, at: u64, out: &mut [u8]) -> io::Result<usize> {
    file.seek(SeekFrom::Start(at))?;
    let mut n = 0;
    while n < out.len() {
        match file.read(&mut out[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Lo que hay en el sitio de un registro.
enum Slot {
    Hole,
    Broken,
    Good(u64, Vec<u8>),
}

struct Identity {
    key: Key,
    /// La clave preparada para CNG.
    cipher: AesGcmKey,
    number: u64,
    record: usize,
}

impl Identity {
    fn new(key: Key, number: u64, record: usize) -> io::Result<Identity> {
        let cipher = AesGcmKey::new(&key.0).map_err(|_| io::Error::other("sin cifrado"))?;
        Ok(Identity { key, cipher, number, record })
    }

    fn aad(&self, block: u64, generation: u64, len: u32) -> [u8; 28] {
        let mut a = [0; 28];
        a[..8].copy_from_slice(&self.number.to_le_bytes());
        a[8..16].copy_from_slice(&block.to_le_bytes());
        a[16..24].copy_from_slice(&generation.to_le_bytes());
        a[24..].copy_from_slice(&len.to_le_bytes());
        a
    }

    fn parse(&self, block: u64, rec: &[u8]) -> Slot {
        if rec.iter().take(OVERHEAD).all(|&b| b == 0) {
            return Slot::Hole;
        }
        let read = || -> Option<(u64, Vec<u8>)> {
            let generation = u64::from_le_bytes(rec.get(..8)?.try_into().ok()?);
            let len = u32::from_le_bytes(rec.get(8..12)?.try_into().ok()?);
            let nonce = rec.get(12..HEADER)?;
            if generation == 0 || u64::from(len) > payload(self.record) {
                return None;
            }
            let body = rec.get(HEADER..HEADER + len as usize)?;
            let tag: [u8; TAG] = rec.get(HEADER + len as usize..HEADER + len as usize + TAG)?.try_into().ok()?;
            let plain = self.cipher.decrypt(nonce, &self.aad(block, generation, len), body, &tag).ok()?;
            Some((generation, plain))
        };
        read().map_or(Slot::Broken, |(g, p)| Slot::Good(g, p))
    }

    fn seal(&self, block: u64, generation: u64, plain: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
        let failed = || io::Error::other("no se ha podido cifrar");
        let mut nonce = [0; 12];
        sillar_sys::crypto::random_bytes(&mut nonce).map_err(|_| failed())?;
        let len = plain.len() as u32;
        let (body, tag) = self.cipher.encrypt(&nonce, &self.aad(block, generation, len), plain).map_err(|_| failed())?;
        out.extend_from_slice(&generation.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&body);
        out.extend_from_slice(&tag);
        Ok(())
    }
}

/// Las dos copias abiertas de un archivo (la segunda, si la hay).
pub(crate) type Copies = [Option<File>; 2];

fn copies(dir: &Path, number: u64, write: bool) -> io::Result<Copies> {
    let open = |name: String| OpenOptions::new().read(true).write(write).open(dir.join(name));
    let first = open(data_name(number))?;
    let second = match open(shadow_name(number)) {
        Ok(f) => Some(f),
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    Ok([Some(first), second])
}

/// Un archivo de datos abierto.
pub(crate) struct Sealed {
    id: Identity,
    files: [Option<File>; 2],
    /// Donde va la segunda copia; `None`: no se protege lo anterior (el temporal de un escritor).
    shadow: Option<PathBuf>,
    size: u64,
    /// De cada bloque mirado, la copia que vale y su generacion (`None`: ninguna).
    current: HashMap<u64, Option<(usize, u64)>>,
    /// Escritos desde el ultimo `flush` (y los que se estan llevando a disco): su otra copia es la
    /// que esta a salvo, asi que se reescriben donde estan.
    fresh: HashSet<u64>,
    syncing: HashSet<u64>,
    /// Llevadas a disco sin acabar (varios manejadores pueden pedirlo a la vez) y si alguna fallo.
    syncs: (u32, bool),
    /// Otro manejador de cada copia, que comparten las llevadas a disco sin acabar: uno por
    /// peticion agotaria los descriptores del proceso (1024 por defecto en Linux).
    spare: [Option<Arc<File>>; 2],
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Sealed({:x}, {})", self.id.number, self.size)
    }
}

impl Sealed {
    fn over(id: Identity, files: [Option<File>; 2], shadow: Option<PathBuf>) -> io::Result<Sealed> {
        let mut size = 0;
        for f in files.iter().flatten() {
            size = size.max(logical(f.metadata()?.len(), id.record));
        }
        Ok(Sealed { id, files, shadow, size, current: HashMap::new(), fresh: HashSet::new(), syncing: HashSet::new(), syncs: (0, false), spare: [None, None] })
    }

    /// Uno nuevo y vacio en `path`, sin segunda copia.
    pub(crate) fn create(path: &Path, number: u64, key: Key, record: usize) -> io::Result<Sealed> {
        let file = sillar_sys::system::private(OpenOptions::new().read(true).write(true).create_new(true)).open(path)?;
        let _ = sillar_sys::system::set_sparse(&file);
        Sealed::over(Identity::new(key, number, record)?, [Some(file), None], None)
    }

    /// El archivo `number` de la carpeta `dir`, para escribir en el o solo para leerlo.
    pub(crate) fn open(dir: &Path, number: u64, key: Key, record: usize, write: bool) -> io::Result<Sealed> {
        Sealed::held(dir, number, key, record, copies(dir, number, write)?)
    }

    /// Como [`Sealed::open`], con sus dos copias ya abiertas. Para escribir, lo que tuvieran tiene
    /// que estar en disco ([`bring`]): solo entonces se puede dar por buena una de las dos.
    pub(crate) fn held(dir: &Path, number: u64, key: Key, record: usize, files: Copies) -> io::Result<Sealed> {
        Sealed::over(Identity::new(key, number, record)?, files, Some(dir.join(shadow_name(number))))
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    pub(crate) fn key(&self) -> Key {
        self.id.key
    }

    fn block_len(&self, block: u64) -> usize {
        self.size.saturating_sub(block * payload(self.id.record)).min(payload(self.id.record)) as usize
    }

    fn slot(&mut self, copy: usize, block: u64, buf: &mut Vec<u8>) -> io::Result<Slot> {
        let record = self.id.record;
        let Some(f) = self.files[copy].as_mut() else { return Ok(Slot::Hole) };
        buf.resize(record, 0);
        let n = fill(f, block * record as u64, buf)?;
        Ok(self.id.parse(block, &buf[..n]))
    }

    /// El contenido del bloque, con sus ceros. `strict`: un bloque estropeado sin otra copia es un
    /// error, no ceros.
    fn block(&mut self, block: u64, strict: bool, buf: &mut Vec<u8>) -> io::Result<Vec<u8>> {
        let mut best: Option<(usize, u64, Vec<u8>)> = None;
        let mut broken = false;
        // Si ya se sabe cual vale, no se descifra la otra.
        if let Some(Some((copy, generation))) = self.current.get(&block).copied()
            && let Slot::Good(g, p) = self.slot(copy, block, buf)?
            && g == generation
        {
            best = Some((copy, g, p));
        }
        let known = best.is_some();
        for copy in (0..2).filter(|_| !known) {
            match self.slot(copy, block, buf)? {
                Slot::Good(g, p) if best.as_ref().is_none_or(|b| g > b.1) => best = Some((copy, g, p)),
                Slot::Broken => broken = true,
                _ => {}
            }
        }
        self.current.insert(block, best.as_ref().map(|b| (b.0, b.1)));
        if strict && broken && best.is_none() {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut plain = best.map_or_else(Vec::new, |b| b.2);
        plain.resize(self.block_len(block), 0);
        Ok(plain)
    }

    /// Llena `out` desde `offset`, que no pasa del final.
    pub(crate) fn read(&mut self, offset: u64, out: &mut [u8], strict: bool) -> io::Result<()> {
        if offset.checked_add(out.len() as u64).is_none_or(|end| end > self.size) {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        let p = payload(self.id.record);
        let mut buf = Vec::new();
        let mut done = 0;
        while done < out.len() {
            let at = offset + done as u64;
            let plain = self.block(at / p, strict, &mut buf)?;
            let from = (at % p) as usize;
            let n = (plain.len() - from).min(out.len() - done);
            out[done..done + n].copy_from_slice(&plain[from..from + n]);
            done += n;
        }
        Ok(())
    }

    fn file(&mut self, copy: usize) -> io::Result<&mut File> {
        if self.files[copy].is_none() {
            let path = self.shadow.as_ref().ok_or(ErrorKind::NotFound)?;
            let file = sillar_sys::system::private(OpenOptions::new().read(true).write(true).create(true).truncate(false)).open(path)?;
            let _ = sillar_sys::system::set_sparse(&file);
            self.files[copy] = Some(file);
        }
        self.files[copy].as_mut().ok_or_else(|| ErrorKind::NotFound.into())
    }

    /// En que copia y con que generacion se escribe el bloque.
    fn target(&mut self, block: u64, buf: &mut Vec<u8>) -> io::Result<(usize, u64)> {
        // Un bloque que se esta llevando a disco no se pisa (es lo que ese `flush` va a dar por
        // bueno), ni la otra copia mientras no acabe: se acaba aqui. Solo pasa si un manejador
        // escribe durante el `flush` de otro (`readwrite-unsafe`).
        if self.shadow.is_some() && self.syncing.contains(&block) {
            self.sync()?;
        }
        if !self.current.contains_key(&block) {
            // Mas alla del final no hay nada que mirar.
            if block * payload(self.id.record) >= self.size {
                self.current.insert(block, None);
            } else {
                self.block(block, false, buf)?;
            }
        }
        Ok(match self.current.get(&block).copied().flatten() {
            None => (0, 1),
            Some((copy, g)) => {
                let stay = self.shadow.is_none() || self.fresh.contains(&block);
                (if stay { copy } else { 1 - copy }, g + 1)
            }
        })
    }

    /// Escribe `data` en `offset`; lo que quede en medio son ceros.
    pub(crate) fn write(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        let p = payload(self.id.record);
        let end = offset.checked_add(data.len() as u64).ok_or(ErrorKind::InvalidInput)?;
        let mut buf = Vec::new();
        // Registros seguidos de una misma copia, en una sola escritura.
        let mut run: (usize, u64, Vec<u8>) = (0, 0, Vec::new());
        let mut written = Vec::new();
        for block in offset / p..=(end - 1) / p {
            let start = block * p;
            let (from, to) = ((offset.max(start) - start) as usize, (end.min(start + p) - start) as usize);
            let old = self.block_len(block);
            let (copy, generation) = self.target(block, &mut buf)?;
            let mut plain = if from > 0 || to < old { self.block(block, false, &mut buf)? } else { Vec::new() };
            plain.resize(old.max(to), 0);
            plain[from..to].copy_from_slice(&data[(start + from as u64 - offset) as usize..(start + to as u64 - offset) as usize]);
            let at = block * self.id.record as u64;
            if !run.2.is_empty() && (run.0 != copy || run.1 + run.2.len() as u64 != at) {
                self.put(&run)?;
                run.2.clear();
            }
            if run.2.is_empty() {
                (run.0, run.1) = (copy, at);
            }
            self.id.seal(block, generation, &plain, &mut run.2)?;
            written.push((block, copy, generation));
        }
        self.put(&run)?;
        for (block, copy, generation) in written {
            self.current.insert(block, Some((copy, generation)));
            self.fresh.insert(block);
        }
        self.size = self.size.max(end);
        Ok(())
    }

    fn put(&mut self, (copy, at, bytes): &(usize, u64, Vec<u8>)) -> io::Result<()> {
        let f = self.file(*copy)?;
        f.seek(SeekFrom::Start(*at))?;
        f.write_all(bytes)
    }

    /// Lo deja en `to` bytes. Acortar no es atomico entre las dos copias: un corte entre una y otra
    /// deja el tamano de antes, y lo que habia mas alla de `to` se lee a ceros o en una version
    /// anterior a la ultima guardada. Lo de antes de `to` no cambia.
    pub(crate) fn set_len(&mut self, to: u64) -> io::Result<()> {
        if to == self.size {
            return Ok(());
        }
        let p = payload(self.id.record);
        let target_len = physical(to, self.id.record);
        if to > self.size {
            self.file(0)?.set_len(target_len)?;
            self.size = to;
            return Ok(());
        }
        if !to.is_multiple_of(p) {
            // El bloque del corte se vuelve a escribir mas corto, y a salvo antes de cortar.
            let block = to / p;
            let mut buf = Vec::new();
            let mut plain = self.block(block, false, &mut buf)?;
            plain.truncate((to % p) as usize);
            let (copy, generation) = self.target(block, &mut buf)?;
            let mut run = (copy, block * self.id.record as u64, Vec::new());
            self.id.seal(block, generation, &plain, &mut run.2)?;
            self.put(&run)?;
            self.current.insert(block, Some((copy, generation)));
            self.fresh.insert(block);
            if self.shadow.is_some() {
                self.sync()?;
            }
        }
        for f in self.files.iter_mut().flatten() {
            if f.metadata()?.len() > target_len {
                f.set_len(target_len)?;
            }
        }
        self.size = to;
        let kept = to.div_ceil(p);
        self.current.retain(|&b, _| b < kept);
        self.fresh.retain(|&b| b < kept);
        Ok(())
    }

    /// Lo lleva a disco ahora.
    pub(crate) fn sync(&mut self) -> io::Result<()> {
        for f in self.files.iter().flatten() {
            f.sync_data()?;
        }
        self.fresh.clear();
        self.syncing.clear();
        Ok(())
    }

    /// Si hay bloques escritos que aun no se han llevado a disco.
    pub(crate) fn unflushed(&self) -> bool {
        !self.fresh.is_empty()
    }

    /// Lo que hay que llevar a disco en otro hilo; al acabar, [`Sealed::sync_end`].
    pub(crate) fn sync_begin(&mut self) -> io::Result<Vec<Arc<File>>> {
        let mut files = Vec::new();
        for (file, spare) in self.files.iter().zip(&mut self.spare) {
            let Some(file) = file else { continue };
            if spare.is_none() {
                *spare = Some(Arc::new(file.try_clone()?));
            }
            files.extend(spare.clone());
        }
        self.syncing.extend(self.fresh.drain());
        self.syncs.0 += 1;
        Ok(files)
    }

    pub(crate) fn sync_end(&mut self, ok: bool) {
        self.syncs = (self.syncs.0.saturating_sub(1), self.syncs.1 || !ok);
        if self.syncs.0 > 0 {
            return;
        }
        self.spare = [None, None];
        if std::mem::take(&mut self.syncs.1) {
            self.fresh.extend(self.syncing.drain());
        } else {
            self.syncing.clear();
        }
    }
}

/// Abre para un manejador el archivo `number` y lleva a disco lo que ya tenga. Abrir lo que se
/// acaba de escribir puede tardar cientos de milisegundos: se hace en otro hilo.
pub(crate) fn bring(dir: &Path, number: u64) -> Option<Copies> {
    let files = copies(dir, number, true).ok()?;
    files.iter().flatten().all(|f| f.sync_data().is_ok()).then_some(files)
}

type Stamp = Option<(u64, SystemTime)>;

fn stamps(dir: &Path, number: u64) -> [Stamp; 2] {
    [data_name(number), shadow_name(number)].map(|n| std::fs::metadata(dir.join(n)).ok().and_then(|m| Some((m.len(), m.modified().ok()?))))
}

/// Un archivo tal como estaba al pedirlo (`getFile`): si cambia o desaparece, no se lee.
#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    dir: PathBuf,
    number: u64,
    key: Key,
    record: usize,
    stamps: [Stamp; 2],
    /// Sin ella, el archivo se quito o se sustituyo.
    alive: Weak<()>,
}

impl Snapshot {
    pub(crate) fn new(dir: &Path, number: u64, key: Key, record: usize, alive: Weak<()>) -> Snapshot {
        Snapshot { dir: dir.to_path_buf(), number, key, record, stamps: stamps(dir, number), alive }
    }

    fn unchanged(&self) -> bool {
        self.alive.strong_count() > 0 && stamps(&self.dir, self.number) == self.stamps
    }
}

struct Reading {
    of: Snapshot,
    file: Sealed,
    at: u64,
}

impl Content for Snapshot {
    fn unchanged(&self) -> bool {
        Snapshot::unchanged(self)
    }

    fn open(&self, offset: u64) -> Option<Box<dyn Read + Send>> {
        if !self.unchanged() {
            return None;
        }
        let file = Sealed::open(&self.dir, self.number, self.key, self.record, false).ok()?;
        Some(Box::new(Reading { of: self.clone(), file, at: offset }))
    }
}

impl Read for Reading {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.file.size().saturating_sub(self.at).min(out.len() as u64).min(256 << 10) as usize;
        self.file.read(self.at, &mut out[..n], true)?;
        // Cambiado mientras se leia: lo leido no vale.
        if !self.of.unchanged() {
            return Err(ErrorKind::InvalidData.into());
        }
        self.at += n as u64;
        Ok(n)
    }
}

/// Un archivo en memoria tal como estaba al pedirlo: cambiarlo o borrarlo deja sin destino la
/// referencia (`Arc::make_mut` la separa) y ya no se lee.
#[derive(Debug)]
pub(crate) struct MemorySnapshot(pub Weak<Vec<u8>>);

impl Content for MemorySnapshot {
    fn unchanged(&self) -> bool {
        self.0.strong_count() > 0
    }

    fn open(&self, offset: u64) -> Option<Box<dyn Read + Send>> {
        let data = self.0.upgrade()?;
        let mut reading = io::Cursor::new(Shared(data));
        reading.set_position(offset);
        Some(Box::new(reading))
    }
}

struct Shared(Arc<Vec<u8>>);

impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
