//! Las operaciones sobre los arboles de los origenes. Sin hilos: lo que puede tardar (un `fsync`,
//! la copia de un archivo grande) se deja en [`Engine::jobs`] y vuelve por [`Engine::finish`].

use crate::Client;
use crate::OriginKey;
use crate::disk::{self, Bad, Log, Record};
use crate::sealed::{self, Copies, Key, MemorySnapshot, RECORD, Sealed, Snapshot, data_name, parse_name, shadow_name, temp_name};
use crate::tree::{Content, Kind, ROOT, Tree, valid_name};
use sillar_files::{Chosen, Source};
use sillar_protocol::{Bytes, FsAnswer, FsCall, FsEntry, FsError, RequestId, limits};
use sillar_store::Cipher;
use sillar_store::erase::Erase;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Los escritores y manejadores de este motor llevan este bit: asi se distinguen de los de lo que
/// elige el usuario, y el numero sigue siendo exacto en un script.
pub const HANDLE_BIT: u64 = 1 << 52;
/// Lo que cuenta en la cuota cada entrada ademas de sus bytes.
const ENTRY_COST: u64 = 100;
/// El indice se reescribe cuando pasa de esto y de cuatro veces lo que describe.
const COMPACT_MIN: u64 = 256 << 10;
/// Trabajos en otros hilos (copias y `fsync`) sin acabar de un renderer. Cada uno retiene archivos
/// abiertos; un script espera los suyos y los escritores ya tienen su tope, asi que solo lo pasa
/// quien pide sin esperar.
pub(crate) const MAX_DEFERRED: usize = 1024;
/// Origenes cargados a la vez sin nada abierto.
const MAX_LOADED: usize = 32;
/// Registros sueltos del indice que se dejan acumular.
const COMPACT_FRAMES: usize = 256;

/// Si `call` es de los archivos privados (la raiz numero 0 y lo abierto en ellos) y no de lo que
/// elige el usuario.
pub fn is_origin_call(call: &FsCall) -> bool {
    match call {
        FsCall::File { root, .. } | FsCall::List { root, .. } | FsCall::Child { root, .. } | FsCall::Create { root, .. } => *root == 0,
        FsCall::Survey { root, .. } => *root == 0,
        // `getDirectory`: pedir la raiz.
        FsCall::Grant { root } => *root == 0,
        FsCall::Remove { root, .. } | FsCall::Writer { root, .. } | FsCall::Move { root, .. } => *root == 0,
        FsCall::Write { writer, .. } | FsCall::Truncate { writer, .. } | FsCall::Commit { writer } | FsCall::Discard { writer } => writer & HANDLE_BIT != 0,
        FsCall::AccessOpen { .. }
        | FsCall::AccessRead { .. }
        | FsCall::AccessWrite { .. }
        | FsCall::AccessTruncate { .. }
        | FsCall::AccessSize { .. }
        | FsCall::AccessFlush { .. }
        | FsCall::AccessClose { .. } => true,
        _ => false,
    }
}

/// Los topes.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Carpetas y archivos de un origen.
    pub entries: usize,
    /// Escritores y manejadores abiertos de un documento (un renderer, el cuadruple).
    pub handles: usize,
    /// Bytes de un archivo.
    pub file: u64,
    /// Bytes de un sitio, contando los demas almacenes; `0`: segun el disco (en memoria, 256 MiB,
    /// como el incognito de Cache Storage).
    pub per_site: u64,
    /// Bytes de todos los origenes en memoria (incognito).
    pub memory: u64,
    /// Sitio que se deja libre en el disco.
    pub free: u64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { entries: 50_000, handles: 256, file: 2 << 30, per_site: 0, memory: 512 << 20, free: 1 << 30 }
    }
}

/// Lo que se contesta.
#[derive(Debug)]
pub enum Answer {
    Msg(FsAnswer),
    /// Un archivo del disco: el navegador da su permiso de lectura. `path` es su ruta en el
    /// origen.
    File {
        path: Vec<String>,
        chosen: Chosen,
    },
}

#[derive(Debug)]
pub struct Reply {
    pub client: Client,
    pub request: RequestId,
    pub answer: Answer,
}

/// Algo que puede tardar, para otro hilo.
pub type Job = Box<dyn FnOnce() -> Done + Send>;

/// Lo que un [`Job`] deja.
#[derive(Debug)]
#[allow(private_interfaces)]
pub enum Done {
    /// Copiado lo que ya tenia el archivo de un escritor.
    Copied {
        handle: u64,
        request: RequestId,
        temp: PathBuf,
        file: Box<Sealed>,
        ok: bool,
    },
    /// Lo escrito por un escritor esta en disco.
    Synced {
        handle: u64,
        request: RequestId,
        ok: bool,
    },
    Flushed {
        client: Client,
        request: RequestId,
        handle: u64,
        ok: bool,
    },
    /// Los datos de un manejador nuevo, abiertos y con lo que tenian en disco.
    Opened {
        client: Client,
        request: RequestId,
        handle: u64,
        files: Option<Copies>,
    },
    /// En disco lo que habia antes de acortar un archivo.
    Cut {
        client: Client,
        request: RequestId,
        handle: u64,
        size: u64,
        ok: bool,
    },
    /// Borrado lo que sobraba.
    Nothing,
}

/// Borra lo que sobra en otro hilo: quitar un archivo grande tarda.
fn later(jobs: &mut Vec<(u32, Job)>, gone: Vec<PathBuf>) {
    if !gone.is_empty() {
        jobs.push((
            0,
            Box::new(move || {
                gone.iter().for_each(|p| drop(std::fs::remove_file(p)));
                Done::Nothing
            }),
        ));
    }
}

struct Origin {
    tree: Tree,
    /// La carpeta del origen (`None`: en memoria).
    dir: Option<PathBuf>,
    /// El indice, desde que hay algo que guardar.
    log: Option<Log>,
    /// Bytes que cuentan en la cuota: archivos, entradas y lo que llevan los escritores.
    used: u64,
    /// Datos que sobran cuando el indice este en disco.
    garbage: Vec<PathBuf>,
    /// De cada archivo pedido con `getFile`, la senal que dejan de tener sus copias cuando sus
    /// datos sobran: un archivo quitado no se lee aunque aun no se haya borrado.
    live: HashMap<u64, Arc<()>>,
    /// Los datos con un manejador sincrono abierto, por su numero, y cuantos.
    open: HashMap<u64, (Sealed, u32)>,
    unsynced: bool,
    last_use: u64,
}

/// Lo que lleva escrito un escritor.
enum Swap {
    Memory(Vec<u8>),
    /// En su temporal; `None` mientras otro hilo copia en el lo que habia (`size` bytes).
    Disk {
        number: u64,
        file: Option<Box<Sealed>>,
        size: u64,
    },
}

impl Swap {
    fn size(&self) -> u64 {
        match self {
            Swap::Memory(d) => d.len() as u64,
            Swap::Disk { file, size, .. } => file.as_ref().map_or(*size, |f| f.size()),
        }
    }
}

enum Held {
    /// Un `createWritable`: escribe aparte y al cerrar ocupa el sitio de `name` en `parent`.
    Writer { parent: u64, name: String, swap: Swap, exclusive: bool, busy: bool },
    /// Un `createSyncAccessHandle`; `number` son sus datos en disco.
    Access { node: u64, parent: u64, name: String, mode: u8, number: u64 },
}

struct Handle {
    client: Client,
    key: OriginKey,
    held: Held,
}

/// Modos de un manejador sincrono.
const MODE_READ_WRITE: u8 = 0;
const MODE_READ_ONLY: u8 = 1;
const MODE_UNSAFE: u8 = 2;

pub type UsageSink = Box<dyn Fn(&OriginKey, u64) + Send>;
/// Lo que usa el sitio de un origen en todos los almacenes, este incluido.
pub type SiteUsage = Box<dyn Fn(&str) -> u64 + Send>;

pub struct Engine {
    /// `OriginFiles` del perfil; `None`: en memoria.
    root: Option<PathBuf>,
    cipher: Option<Arc<dyn Cipher>>,
    erase: Option<Erase>,
    limits: Limits,
    origins: HashMap<OriginKey, Origin>,
    handles: HashMap<u64, Handle>,
    last_handle: u64,
    /// El numero del siguiente archivo de datos: no se repite ni tras borrar un origen.
    next_file: u64,
    /// Bytes de un registro cifrado.
    record: usize,
    clock: u64,
    /// Lo ultimo que se conto de cada origen.
    reported: HashMap<OriginKey, u64>,
    sink: Option<UsageSink>,
    site_usage: Option<SiteUsage>,
    /// Las respuestas listas.
    pub out: Vec<Reply>,
    /// Lo que hay que hacer en otro hilo, con el renderer que lo pide.
    pub jobs: Vec<(u32, Job)>,
    /// Los trabajos sin acabar de cada renderer.
    deferred: HashMap<u32, usize>,
}

/// Como el de Cache Storage: un resumen que nadie puede hacer coincidir con el de otro.
fn base_name(key: &OriginKey) -> String {
    let h = sillar_crypto::fachada::sha256(format!("{}\n{}", key.0, key.1).as_bytes());
    h[..16].iter().map(|b| format!("{b:02x}")).collect()
}

/// El numero de la carpeta `name` entre las del origen `base` (0: sin numero).
fn dir_number(name: &str, base: &str) -> Option<u32> {
    match name.strip_prefix(base)? {
        "" => Some(0),
        rest => rest.strip_prefix('-')?.parse().ok(),
    }
}

fn dir_name(base: &str, n: u32) -> String {
    if n == 0 { base.to_string() } else { format!("{base}-{n}") }
}

/// Si `name` tiene la forma de las carpetas de un origen.
fn origin_dir(name: &str) -> bool {
    let (base, n) = name.split_once('-').map_or((name, None), |(b, n)| (b, Some(n)));
    base.len() == 32 && base.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && n.is_none_or(|n| n.parse::<u32>().is_ok())
}

/// Los archivos de una carpeta de origen que son nuestros: nombre, numero y extension (vacia: el
/// indice). Ni carpetas, ni enlaces, ni nada con otro nombre.
fn our_files(dir: &Path) -> Vec<(String, u64, String)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
        if !e.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        if [disk::INDEX, disk::INDEX_TEMP, disk::INDEX_TORN].contains(&name.as_str()) {
            out.push((name, 0, String::new()));
        } else if let Some((n, ext)) = parse_name(&name) {
            let ext = ext.to_string();
            out.push((name, n, ext));
        }
    }
    out
}

fn disk_error(e: &std::io::Error) -> FsError {
    match e.kind() {
        std::io::ErrorKind::StorageFull => FsError::Quota,
        std::io::ErrorKind::NotFound => FsError::NotReadable,
        _ => FsError::NoModification,
    }
}

fn millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

/// Cuanto ocupa en el disco lo de una carpeta sin cargar, y cuando cambio.
fn measure(dir: &Path, record: usize) -> (u64, i64) {
    let mut used = 0;
    let mut modified = 0;
    for (name, _, ext) in our_files(dir) {
        let Ok(meta) = std::fs::metadata(dir.join(&name)) else { continue };
        if ext == "dat" {
            used += sealed::logical(meta.len(), record) + ENTRY_COST;
        }
        modified = modified.max(meta.modified().ok().map_or(0, |t| millis(t) / 1000));
    }
    (used, modified)
}

/// Tamano y fecha de los datos `number`: los de la copia mas larga y el cambio mas reciente.
fn stat(dir: &Path, number: u64, record: usize) -> Option<(u64, SystemTime)> {
    let meta = std::fs::metadata(dir.join(data_name(number))).ok()?;
    let mut out = (sealed::logical(meta.len(), record), meta.modified().ok()?);
    if let Ok(shadow) = std::fs::metadata(dir.join(shadow_name(number))) {
        out = (out.0.max(sealed::logical(shadow.len(), record)), out.1.max(shadow.modified().ok()?));
    }
    Some(out)
}

impl Origin {
    fn empty(dir: Option<PathBuf>) -> Origin {
        Origin { tree: Tree::default(), dir, log: None, used: 0, garbage: Vec::new(), live: HashMap::new(), open: HashMap::new(), unsynced: false, last_use: 0 }
    }

    /// Aplica los cambios leidos del indice y mide los archivos. `next` queda por encima de todos
    /// los numeros vistos.
    fn replay(&mut self, records: Vec<Record>, next: &mut u64, record: usize) {
        for r in records {
            match r {
                Record::Del { id } => {
                    self.tree.remove(id);
                }
                Record::Put { id, parent, name, directory, number, key } => {
                    *next = (*next).max(number.saturating_add(1));
                    let taken = self.tree.child(parent, &name).filter(|&o| o != id);
                    if !valid_name(&name) || self.tree.children(parent).is_none() {
                        continue;
                    }
                    if let Some(other) = taken {
                        self.tree.remove(other);
                    }
                    let content = || Content::Disk { number, size: 0, modified: UNIX_EPOCH, key };
                    if self.tree.node(id).is_some() {
                        if !self.tree.below(parent, id) {
                            self.tree.relink(id, parent, &name);
                        }
                        if let Some(Kind::File(c)) = self.tree.node_mut(id).map(|n| &mut n.kind) {
                            *c = content();
                        }
                    } else {
                        let kind = if directory { Kind::Dir(Default::default()) } else { Kind::File(content()) };
                        self.tree.insert(id, parent, &name, kind);
                    }
                }
            }
        }
        // Lo que no llegue a la raiz por el camino permitido no cuenta.
        let lost: Vec<u64> = self.tree.iter().filter(|(id, _)| self.tree.depth(**id).is_none()).map(|(id, _)| *id).collect();
        for id in lost {
            self.tree.remove(id);
        }
        let Some(dir) = self.dir.clone() else { return };
        self.used = self.tree.entries() as u64 * ENTRY_COST;
        for (id, n) in self.data_files() {
            let Some((len, at)) = stat(&dir, n, record) else { continue };
            self.used += len;
            if let Some(Kind::File(Content::Disk { size, modified, .. })) = self.tree.node_mut(id).map(|n| &mut n.kind) {
                (*size, *modified) = (len, at);
            }
        }
    }

    /// Las entradas con datos en disco y su numero.
    fn data_files(&self) -> Vec<(u64, u64)> {
        self.tree
            .iter()
            .filter_map(|(id, n)| match &n.kind {
                Kind::File(Content::Disk { number, .. }) => Some((*id, *number)),
                _ => None,
            })
            .collect()
    }

    /// Borra lo que sobra en la carpeta: temporales de un cierre a medias y datos sin entrada.
    fn remove_orphans(&self) {
        let Some(dir) = &self.dir else { return };
        if dir.join(disk::INDEX_TORN).exists() {
            return;
        }
        let used: std::collections::HashSet<u64> = self.data_files().into_iter().map(|(_, n)| n).collect();
        for (name, number, ext) in our_files(dir) {
            if ext == "tmp" || name == disk::INDEX_TEMP || (!ext.is_empty() && !used.contains(&number)) {
                let _ = std::fs::remove_file(dir.join(name));
            }
        }
    }

    /// Los cambios que describen el arbol entero, cada carpeta antes que lo de dentro.
    fn snapshot(&self) -> Vec<Record> {
        let mut out = Vec::new();
        let mut left = vec![ROOT];
        while let Some(dir) = left.pop() {
            for (name, &id) in self.tree.children(dir).into_iter().flatten() {
                let (number, key) = match self.tree.node(id).map(|n| &n.kind) {
                    Some(Kind::File(Content::Disk { number, key, .. })) => (*number, *key),
                    _ => (0, Key([0; 32])),
                };
                let directory = self.tree.children(id).is_some();
                out.push(Record::Put { id, parent: dir, name: name.clone(), directory, number, key });
                if directory {
                    left.push(id);
                }
            }
        }
        out
    }

    /// Lleva el indice a disco y borra lo que ya no se necesita.
    #[must_use]
    fn sync(&mut self) -> Vec<PathBuf> {
        if self.unsynced && self.log.as_ref().is_some_and(Log::sync) {
            self.unsynced = false;
        }
        if self.unsynced { Vec::new() } else { std::mem::take(&mut self.garbage) }
    }

    /// Los datos `number` sobran en cuanto el indice que ya no los nombra este en disco.
    fn discard_data(&mut self, number: u64) {
        self.live.remove(&number);
        if let Some(d) = &self.dir {
            self.garbage.push(d.join(data_name(number)));
            self.garbage.push(d.join(shadow_name(number)));
        }
    }
}

impl Engine {
    /// En memoria (incognito).
    pub fn memory(mut limits: Limits) -> Engine {
        if limits.per_site == 0 {
            limits.per_site = 256 << 20;
        }
        Engine {
            root: None,
            cipher: None,
            erase: None,
            limits,
            origins: HashMap::new(),
            handles: HashMap::new(),
            last_handle: 0,
            next_file: 1,
            record: RECORD,
            clock: 0,
            reported: HashMap::new(),
            sink: None,
            site_usage: None,
            out: Vec::new(),
            jobs: Vec::new(),
            deferred: HashMap::new(),
        }
    }

    /// En la carpeta `root`, que se crea con lo primero que se guarde.
    pub fn disk(root: &Path, cipher: Option<Arc<dyn Cipher>>, limits: Limits) -> Engine {
        let mut e = Engine::memory(limits);
        e.limits.per_site = limits.per_site;
        e.erase = root.is_dir().then(|| Erase::open(root, cipher.clone()));
        e.root = Some(root.to_path_buf());
        e.cipher = cipher;
        e
    }

    /// A quien contar lo de cada origen y como saber lo de su sitio. Cuenta ya lo que hay.
    pub fn set_usage(&mut self, sink: UsageSink, site: SiteUsage) {
        for (key, _, used, _) in self.on_disk() {
            sink(&key, used);
            self.reported.insert(key, used);
        }
        self.sink = Some(sink);
        self.site_usage = Some(site);
    }

    /// Las carpetas guardadas: de quien, donde, cuanto ocupan y cuando cambiaron. De un origen con
    /// varias, la ultima.
    fn on_disk(&self) -> Vec<(OriginKey, String, u64, i64)> {
        let Some(root) = &self.root else { return Vec::new() };
        let mut found: HashMap<OriginKey, (u32, String, u64, i64)> = HashMap::new();
        for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let Some(name) = e.file_name().to_str().map(str::to_string) else { continue };
            if !origin_dir(&name) || self.erase.as_ref().is_some_and(|x| x.hides(&name)) {
                continue;
            }
            let Ok(Some(head)) = disk::load(&e.path(), self.cipher.as_ref()) else { continue };
            let key = (head.partition, head.origin);
            let Some(n) = dir_number(&name, &base_name(&key)) else { continue };
            if found.get(&key).is_none_or(|(old, ..)| *old < n) {
                let (used, modified) = measure(&e.path(), self.record);
                found.insert(key, (n, name, used, modified));
            }
        }
        found.into_iter().map(|(k, (_, name, used, modified))| (k, name, used, modified)).collect()
    }

    fn report(&mut self, key: &OriginKey) {
        let used = self.origins.get(key).map_or(0, |o| o.used);
        if self.reported.get(key).copied().unwrap_or(0) == used {
            return;
        }
        if used == 0 {
            self.reported.remove(key);
        } else {
            self.reported.insert(key.clone(), used);
        }
        if let Some(sink) = &self.sink {
            sink(key, used);
        }
    }

    /// Carga el arbol de `key` si no esta.
    fn load(&mut self, key: &OriginKey) -> Result<(), FsError> {
        self.clock += 1;
        if let Some(o) = self.origins.get_mut(key) {
            o.last_use = self.clock;
            return Ok(());
        }
        self.unload();
        let mut origin = Origin::empty(None);
        if let Some(root) = self.root.clone() {
            let base = base_name(key);
            let mut numbers: Vec<u32> =
                std::fs::read_dir(&root).into_iter().flatten().flatten().filter_map(|e| dir_number(e.file_name().to_str()?, &base)).collect();
            numbers.sort_unstable_by_key(|&n| std::cmp::Reverse(n));
            let next = numbers.first().map_or(0, |n| n.saturating_add(1));
            // La ultima que no diga ser de otro origen.
            let current = numbers.into_iter().find(|&n| disk::owner(&root.join(dir_name(&base, n)), self.cipher.as_ref()).is_none_or(|o| &o == key));
            let n = current.unwrap_or(next);
            if self.erase.as_ref().is_some_and(|e| e.hides(&dir_name(&base, n))) {
                return Err(FsError::NotReadable);
            }
            let dir = root.join(dir_name(&base, n));
            match disk::load(&dir, self.cipher.as_ref()) {
                Ok(Some(l)) if (l.partition.as_str(), l.origin.as_str()) == (key.0.as_str(), key.1.as_str()) => {
                    origin.dir = Some(dir.clone());
                    origin.replay(l.records, &mut self.next_file, self.record);
                    // Ni el numero de un archivo que el indice ya no nombre se vuelve a usar.
                    self.next_file = our_files(&dir).iter().map(|f| f.1.saturating_add(1)).fold(self.next_file, u64::max);
                    origin.log = Log::open(&dir, self.cipher.clone(), l.good, l.frames);
                    if origin.log.is_none() {
                        return Err(FsError::NotReadable);
                    }
                    if l.clean {
                        origin.remove_orphans();
                    }
                }
                Ok(None) if !dir.exists() => origin.dir = Some(dir),
                Err(Bad::Unread) => return Err(FsError::NotReadable),
                // Estropeado, de otro origen o una carpeta sin indice: se queda donde esta.
                _ => origin.dir = Some(root.join(dir_name(&base, next.max(n.saturating_add(1))))),
            }
        }
        origin.last_use = self.clock;
        self.origins.insert(key.clone(), origin);
        self.compact(key);
        self.report(key);
        Ok(())
    }

    /// Suelta de memoria el origen en disco que hace mas que no se usa, si hay muchos.
    fn unload(&mut self) {
        if self.root.is_none() || self.origins.len() < MAX_LOADED {
            return;
        }
        let held = |k: &OriginKey| self.handles.values().any(|h| &h.key == k);
        let oldest = self.origins.iter().filter(|(k, _)| !held(k)).min_by_key(|(_, o)| o.last_use).map(|(k, _)| k.clone());
        if let Some(mut o) = oldest.and_then(|k| self.origins.remove(&k)) {
            later(&mut self.jobs, o.sync());
        }
    }

    fn origin(&mut self, key: &OriginKey) -> Result<&mut Origin, FsError> {
        self.origins.get_mut(key).ok_or(FsError::InvalidState)
    }

    /// Si caben `growth` bytes mas en `key`.
    fn room(&mut self, key: &OriginKey, growth: u64) -> Result<(), FsError> {
        if growth == 0 {
            return Ok(());
        }
        let used = self.origins.get(key).map_or(0, |o| o.used);
        let mine = self.reported.get(key).copied().unwrap_or(0);
        let site = self.site_usage.as_ref().map_or(mine, |f| f(&key.1)).saturating_sub(mine).saturating_add(used);
        if self.limits.per_site == 0 {
            // Una quinta parte del 60 % de lo libre, como Cache Storage.
            let free = self.root.as_deref().and_then(free_space).unwrap_or(0);
            self.limits.per_site = (free / 10 * 6 / 5).clamp(512 << 20, 10 << 30);
        }
        if site.saturating_add(growth) > self.limits.per_site {
            return Err(FsError::Quota);
        }
        match &self.root {
            None => {
                let all: u64 = self.origins.values().map(|o| o.used).sum();
                if all.saturating_add(growth) > self.limits.memory {
                    return Err(FsError::Quota);
                }
            }
            Some(root) => {
                let free = free_space(root).ok_or(FsError::NoModification)?;
                if free.saturating_sub(self.limits.free) < growth {
                    return Err(FsError::Quota);
                }
            }
        }
        Ok(())
    }

    /// El indice de `key`, creandolo con la primera cosa que guarda. `None`: en memoria.
    fn record(&mut self, key: &OriginKey, records: &[Record]) -> Result<(), FsError> {
        let cipher = self.cipher.clone();
        let Some(root) = self.root.clone() else { return Ok(()) };
        if self.erase.is_none() {
            sillar_sys::system::create_private_dir_all(&root).map_err(|e| disk_error(&e))?;
            self.erase = Some(Erase::open(&root, cipher.clone()));
        }
        let o = self.origin(key)?;
        let dir = o.dir.clone().ok_or(FsError::InvalidState)?;
        if o.log.is_none() {
            o.log = Some(Log::create(&dir, cipher, &key.0, &key.1).ok_or(FsError::NoModification)?);
        }
        let log = o.log.as_mut().ok_or(FsError::NoModification)?;
        if !records.is_empty() && !log.append(records) {
            return Err(FsError::NoModification);
        }
        o.unsynced = true;
        Ok(())
    }

    /// Reescribe el indice si ha crecido mucho mas que lo que describe o si junta muchos registros
    /// pequenos, que al cargarlo se abren uno a uno (con DPAPI, unos 0,35 ms cada uno).
    fn compact(&mut self, key: &OriginKey) {
        let Some(o) = self.origins.get_mut(key) else { return };
        let Some(log) = o.log.as_ref() else { return };
        let described = o.tree.entries() as u64 * 128;
        let many = log.frames > COMPACT_FRAMES.max(o.tree.entries() / 64);
        if !many && (log.bytes <= COMPACT_MIN || log.bytes <= described * 4) {
            return;
        }
        let snapshot = o.snapshot();
        if o.log.as_mut().is_some_and(|l| l.rewrite(&key.0, &key.1, &snapshot)) {
            o.unsynced = false;
        }
    }

    /// Sin nada mas que atender: lo cambiado va a disco, un origen tras otro mientras no pase de
    /// `most`. Si queda alguno.
    pub fn idle(&mut self, most: Duration) -> bool {
        let start = Instant::now();
        let mut left = false;
        for o in self.origins.values_mut().filter(|o| o.unsynced || !o.garbage.is_empty()) {
            left = start.elapsed() >= most;
            if left {
                break;
            }
            later(&mut self.jobs, o.sync());
        }
        if let Some(e) = &mut self.erase {
            e.retry();
        }
        left
    }

    /// Hay algo que borrar y el sistema no ha dejado.
    pub fn pending(&self) -> bool {
        self.erase.as_ref().is_some_and(Erase::pending)
    }

    fn answer(&mut self, client: Client, request: RequestId, answer: FsAnswer) {
        self.out.push(Reply { client, request, answer: Answer::Msg(answer) });
    }

    fn settle(&mut self, client: Client, request: RequestId, result: Result<FsAnswer, FsError>) {
        self.answer(client, request, result.unwrap_or_else(|why| FsAnswer::Failed { why }));
    }

    /// Lo que `client` pide de su origen `key`, que decidio el navegador.
    pub fn call(&mut self, client: Client, key: &OriginKey, request: RequestId, call: FsCall) {
        if let Err(why) = self.load(key) {
            // Cerrar lo que no esta no falla.
            let closing = matches!(call, FsCall::Discard { .. } | FsCall::AccessClose { .. });
            return self.settle(client, request, if closing { Ok(FsAnswer::Found {}) } else { Err(why) });
        }
        let result = match call {
            FsCall::File { path, .. } => return self.file(client, key, request, path),
            FsCall::List { path, .. } => return self.list(client, key, request, &path, false),
            FsCall::Survey { path, .. } => return self.list(client, key, request, &path, true),
            FsCall::Child { path, name, directory, .. } => self.child(key, path, &name, directory),
            FsCall::Create { path, name, directory, .. } => self.create(key, &path, &name, directory),
            FsCall::Remove { path, name, recursive, .. } => self.remove(key, &path, &name, recursive),
            FsCall::Move { path, to, name, .. } => self.rename(key, &path, &to, &name),
            FsCall::Writer { path, keep, exclusive, .. } => return self.writer(client, key, request, &path, keep, exclusive),
            FsCall::Write { writer, offset, data } => {
                let end = offset.checked_add(data.0.len() as u64).ok_or(FsError::Quota);
                end.and_then(|end| self.change_writer(client, writer, end, Some((offset, &data.0))))
            }
            FsCall::Truncate { writer, size } => self.change_writer(client, writer, size, None),
            FsCall::Commit { writer } => return self.commit(client, request, writer),
            FsCall::Discard { writer } => {
                self.close(client, writer);
                Ok(FsAnswer::Found {})
            }
            FsCall::AccessOpen { path, mode } => return self.access_open(client, key, request, &path, mode),
            FsCall::AccessRead { handle, offset, len } => self.read(client, handle, offset, len),
            FsCall::AccessWrite { handle, offset, data } => self.write_access(client, handle, offset, &data.0),
            FsCall::AccessTruncate { handle, size } => return self.truncate(client, request, handle, size),
            FsCall::AccessSize { handle } => self.size(client, handle).map(|size| FsAnswer::Size { size }),
            FsCall::AccessFlush { handle } => return self.flush(client, request, handle),
            FsCall::AccessClose { handle } => {
                self.close(client, handle);
                Ok(FsAnswer::Found {})
            }
            FsCall::Grant { .. } => Ok(FsAnswer::Found {}),
            // Lo de elegir archivos no llega aqui.
            _ => Err(FsError::NotAllowed),
        };
        self.compact(key);
        self.report(key);
        self.settle(client, request, result);
    }

    fn file(&mut self, client: Client, key: &OriginKey, request: RequestId, asked: Vec<String>) {
        let record = self.record;
        let found = self.origin(key).and_then(|o| {
            let id = o.tree.file(&asked)?;
            let node = o.tree.node(id).ok_or(FsError::NotFound)?;
            let Kind::File(content) = &node.kind else { return Err(FsError::TypeMismatch) };
            let (path, size, modified, content): (_, _, _, Arc<dyn sillar_files::Content>) = match content {
                Content::Memory { data, modified } => (PathBuf::new(), data.len() as u64, *modified, Arc::new(MemorySnapshot(Arc::downgrade(data)))),
                Content::Disk { number, key, .. } => {
                    let dir = o.dir.as_ref().ok_or(FsError::NotReadable)?;
                    let (size, modified) = stat(dir, *number, record).ok_or(FsError::NotReadable)?;
                    let alive = Arc::downgrade(o.live.entry(*number).or_default());
                    (dir.join(data_name(*number)), size, modified, Arc::new(Snapshot::new(dir, *number, *key, record, alive)))
                }
            };
            let source = Source { path, size, modified: Some(modified), content: Some(content) };
            Ok(Chosen { source: Arc::new(source), name: node.name.clone(), relative: String::new() })
        });
        match found {
            Err(why) => self.settle(client, request, Err(why)),
            Ok(chosen) => self.out.push(Reply { client, request, answer: Answer::File { path: asked, chosen } }),
        }
    }

    fn list(&mut self, client: Client, key: &OriginKey, request: RequestId, path: &[String], stamps: bool) {
        let record = self.record;
        let listed = self.origin(key).and_then(|o| {
            let dir = o.tree.dir(path)?;
            let children = o.tree.children(dir).ok_or(FsError::TypeMismatch)?;
            let entry = |(name, &id): (&String, &u64)| {
                let file = o.tree.node(id).filter(|_| stamps).and_then(|n| match &n.kind {
                    Kind::File(Content::Memory { data, modified }) => Some((data.len() as u64, *modified)),
                    Kind::File(Content::Disk { number, .. }) => stat(o.dir.as_ref()?, *number, record),
                    _ => None,
                });
                let since = file.and_then(|(_, at)| at.duration_since(std::time::UNIX_EPOCH).ok());
                let (size, modified) = (file.map_or(0, |f| f.0), since.map_or(0, |d| d.as_millis() as u64));
                FsEntry { id: 0, name: name.clone(), directory: o.tree.children(id).is_some(), size, modified }
            };
            Ok(children.iter().map(entry).collect::<Vec<_>>())
        });
        match listed {
            Err(why) => self.settle(client, request, Err(why)),
            Ok(mut left) => loop {
                let rest = left.split_off(left.len().min(limits::MAX_CHOSEN_BATCH));
                let more = !rest.is_empty();
                self.answer(client, request, FsAnswer::Entries { entries: left, more });
                if !more {
                    break;
                }
                left = rest;
            },
        }
    }

    fn child(&mut self, key: &OriginKey, mut path: Vec<String>, name: &str, directory: bool) -> Result<FsAnswer, FsError> {
        if !valid_name(name) {
            return Err(FsError::Name);
        }
        let o = self.origin(key)?;
        let dir = o.tree.dir(&path)?;
        path.push(name.to_string());
        let id = o.tree.child(dir, name).ok_or(FsError::NotFound)?;
        if o.tree.children(id).is_some() != directory {
            return Err(FsError::TypeMismatch);
        }
        Ok(FsAnswer::Found {})
    }

    fn create(&mut self, key: &OriginKey, path: &[String], name: &str, directory: bool) -> Result<FsAnswer, FsError> {
        if !valid_name(name) {
            return Err(FsError::Name);
        }
        let entries = self.limits.entries;
        let o = self.origin(key)?;
        let dir = o.tree.dir(path)?;
        if let Some(id) = o.tree.child(dir, name) {
            return if o.tree.children(id).is_some() == directory { Ok(FsAnswer::Found {}) } else { Err(FsError::TypeMismatch) };
        }
        if o.tree.entries() >= entries || path.len() >= limits::MAX_FS_DEPTH {
            return Err(FsError::Quota);
        }
        self.room(key, ENTRY_COST)?;
        // El indice (y con el la carpeta) antes que el archivo de datos.
        self.record(key, &[])?;
        let number = if directory { 0 } else { self.take_number() };
        let data_key = if directory || self.root.is_none() { Key([0; 32]) } else { Key::random().map_err(|e| disk_error(&e))? };
        let o = self.origin(key)?;
        let id = o.tree.number();
        let kind = match (&o.dir, directory) {
            (_, true) => Kind::Dir(Default::default()),
            (None, false) => Kind::File(Content::Memory { data: Arc::default(), modified: SystemTime::now() }),
            (Some(d), false) => {
                let _ = std::fs::remove_file(d.join(shadow_name(number)));
                let mut new = std::fs::OpenOptions::new();
                let file =
                    sillar_sys::system::private(new.write(true).create(true).truncate(true)).open(d.join(data_name(number))).map_err(|e| disk_error(&e))?;
                let _ = sillar_sys::system::set_sparse(&file);
                let modified = file.metadata().and_then(|m| m.modified()).map_err(|e| disk_error(&e))?;
                Kind::File(Content::Disk { number, size: 0, modified, key: data_key })
            }
        };
        self.record(key, &[Record::Put { id, parent: dir, name: name.to_string(), directory, number, key: data_key }])?;
        let o = self.origin(key)?;
        o.tree.insert(id, dir, name, kind);
        o.used += ENTRY_COST;
        Ok(FsAnswer::Found {})
    }

    fn take_number(&mut self) -> u64 {
        self.next_file += 1;
        self.next_file - 1
    }

    /// Si hay algo abierto en `id` o por debajo.
    fn locked(&self, key: &OriginKey, id: u64) -> bool {
        let Some(o) = self.origins.get(key) else { return false };
        self.handles.values().filter(|h| &h.key == key).any(|h| {
            let (parent, name) = match &h.held {
                Held::Writer { parent, name, .. } | Held::Access { parent, name, .. } => (*parent, name),
            };
            o.tree.below(parent, id) || o.tree.child(parent, name) == Some(id)
        })
    }

    /// Quita las entradas `ids`: del indice, del arbol y, cuando este en disco, sus datos.
    fn drop_entries(&mut self, key: &OriginKey, ids: &[u64]) -> Result<(), FsError> {
        let records: Vec<Record> = ids.iter().map(|&id| Record::Del { id }).collect();
        self.record(key, &records)?;
        let o = self.origin(key)?;
        for &id in ids {
            for (_, node) in o.tree.remove(id) {
                let size = match &node.kind {
                    Kind::File(c) => c.size(),
                    Kind::Dir(_) => 0,
                };
                o.used = o.used.saturating_sub(size + ENTRY_COST);
                if let Kind::File(Content::Disk { number, .. }) = node.kind {
                    o.discard_data(number);
                }
            }
        }
        Ok(())
    }

    /// `removeEntry` de `name` en `path`; sin nombre, todo lo de la raiz (`remove()` de ella).
    fn remove(&mut self, key: &OriginKey, path: &[String], name: &str, recursive: bool) -> Result<FsAnswer, FsError> {
        let root = path.is_empty() && name.is_empty();
        if !root && !valid_name(name) {
            return Err(FsError::Name);
        }
        let o = self.origin(key)?;
        let dir = o.tree.dir(path)?;
        let ids: Vec<u64> = if root {
            o.tree.children(ROOT).into_iter().flatten().map(|(_, &id)| id).collect()
        } else {
            vec![o.tree.child(dir, name).ok_or(FsError::NotFound)?]
        };
        let full = if root { !ids.is_empty() } else { o.tree.children(ids[0]).is_some_and(|c| !c.is_empty()) };
        if ids.iter().any(|&id| self.locked(key, id)) {
            return Err(FsError::NoModification);
        }
        // La raiz se vacia tambien sin `recursive`, como en Chrome.
        if full && !recursive && !root {
            return Err(FsError::InvalidModification);
        }
        self.drop_entries(key, &ids)?;
        Ok(FsAnswer::Found {})
    }

    /// `move()` de un archivo a la carpeta `to` con el nombre `name`; lo que hubiera alli se
    /// sustituye.
    fn rename(&mut self, key: &OriginKey, path: &[String], to: &[String], name: &str) -> Result<FsAnswer, FsError> {
        if !valid_name(name) {
            return Err(FsError::Name);
        }
        let o = self.origin(key)?;
        let id = o.tree.file(path)?;
        let dir = o.tree.dir(to)?;
        if to.len() >= limits::MAX_FS_DEPTH {
            return Err(FsError::Quota);
        }
        let existing = o.tree.child(dir, name);
        if existing == Some(id) {
            return Ok(FsAnswer::Found {});
        }
        if existing.is_some_and(|e| o.tree.children(e).is_some()) {
            return Err(FsError::InvalidModification);
        }
        let (number, data_key) = match o.tree.node(id).map(|n| &n.kind) {
            Some(Kind::File(Content::Disk { number, key, .. })) => (*number, *key),
            _ => (0, Key([0; 32])),
        };
        if self.locked(key, id) || existing.is_some_and(|e| self.locked(key, e)) {
            return Err(FsError::NoModification);
        }
        if let Some(e) = existing {
            self.drop_entries(key, &[e])?;
        }
        self.record(key, &[Record::Put { id, parent: dir, name: name.to_string(), directory: false, number, key: data_key }])?;
        self.origin(key)?.tree.relink(id, dir, name);
        Ok(FsAnswer::Found {})
    }

    /// Si se puede abrir algo mas en `name` de `parent`: `compatible` dice si convive con lo ya
    /// abierto.
    fn lock(&self, client: Client, key: &OriginKey, parent: u64, name: &str, compatible: impl Fn(&Held) -> bool) -> Result<(), FsError> {
        let held = |f: &dyn Fn(Client) -> bool| self.handles.values().filter(|h| f(h.client)).count();
        if held(&|c| c == client) >= self.limits.handles || held(&|c| c.host == client.host) >= self.limits.handles * 4 {
            return Err(FsError::Quota);
        }
        let clash = self.handles.values().filter(|h| &h.key == key).any(|h| match &h.held {
            Held::Writer { parent: p, name: n, .. } | Held::Access { parent: p, name: n, .. } => *p == parent && n == name && !compatible(&h.held),
        });
        if clash { Err(FsError::NoModification) } else { Ok(()) }
    }

    fn keep_handle(&mut self, client: Client, key: &OriginKey, held: Held) -> u64 {
        self.last_handle += 1;
        let id = HANDLE_BIT | self.last_handle;
        self.handles.insert(id, Handle { client, key: key.clone(), held });
        id
    }

    fn writer(&mut self, client: Client, key: &OriginKey, request: RequestId, path: &[String], keep: bool, exclusive: bool) {
        match self.open_writer(client, key, path, keep, exclusive) {
            Err(why) => self.settle(client, request, Err(why)),
            Ok((handle, None)) => {
                let size = match self.handles.get(&handle).map(|h| &h.held) {
                    Some(Held::Writer { swap, .. }) => swap.size(),
                    _ => 0,
                };
                self.report(key);
                self.answer(client, request, FsAnswer::Writer { writer: handle, size });
            }
            Ok((handle, Some(copy))) => {
                self.report(key);
                self.defer(client.host, copy.job(handle, request));
            }
        }
    }

    /// Si el renderer `host` ya no puede pedir nada mas que vaya a otro hilo.
    fn full(&self, host: u32) -> bool {
        self.deferred.get(&host).is_some_and(|&n| n >= MAX_DEFERRED)
    }

    fn defer(&mut self, host: u32, job: Job) {
        *self.deferred.entry(host).or_default() += 1;
        self.jobs.push((host, job));
    }

    /// El escritor, y lo que hay que copiar antes de darlo.
    fn open_writer(&mut self, client: Client, key: &OriginKey, path: &[String], keep: bool, exclusive: bool) -> Result<(u64, Option<Copy>), FsError> {
        let o = self.origin(key)?;
        let (parent, name) = o.tree.split(path)?;
        let existing = o.tree.child(parent, name);
        if existing.is_some_and(|id| o.tree.children(id).is_some()) {
            return Err(FsError::TypeMismatch);
        }
        // De un archivo que ya no esta no hay contenido que conservar; sin conservarlo se vuelve a
        // crear al cerrar, como en Chrome.
        if keep && existing.is_none() {
            return Err(FsError::NotFound);
        }
        self.lock(client, key, parent, name, |h| matches!(h, Held::Writer { exclusive: false, .. }) && !exclusive)?;
        let o = self.origin(key)?;
        let old = o.tree.child(parent, name).and_then(|id| match &o.tree.node(id)?.kind {
            Kind::File(c) if keep => Some(match c {
                Content::Memory { data, .. } => (c.size(), Vec::clone(data), None),
                Content::Disk { number, size, key, .. } => (*size, Vec::new(), Some((*number, *key))),
            }),
            _ => None,
        });
        let (size, bytes, data) = old.unwrap_or((0, Vec::new(), None));
        if size > 0 && self.full(client.host) {
            return Err(FsError::Quota);
        }
        self.room(key, size)?;
        self.record(key, &[])?;
        let number = self.take_number();
        let record = self.record;
        let o = self.origin(key)?;
        let mut copy = None;
        let swap = match &o.dir {
            None => Swap::Memory(bytes),
            Some(d) => {
                let temp = d.join(temp_name(number));
                let new_key = Key::random().map_err(|e| disk_error(&e))?;
                let file = Box::new(Sealed::create(&temp, number, new_key, record).map_err(|e| disk_error(&e))?);
                match data.filter(|_| size > 0) {
                    None => Swap::Disk { number, file: Some(file), size: 0 },
                    Some((old, old_key)) => {
                        let from = Sealed::open(d, old, old_key, record, false).map_err(|_| FsError::NotReadable)?;
                        copy = Some(Copy { from, to: file, temp });
                        Swap::Disk { number, file: None, size }
                    }
                }
            }
        };
        let size = swap.size();
        o.used += size;
        let name = name.to_string();
        let busy = copy.is_some();
        Ok((self.keep_handle(client, key, Held::Writer { parent, name, swap, exclusive, busy }), copy))
    }

    /// Lo que un trabajo en otro hilo, de los de `host`, dejo hecho.
    pub fn finish(&mut self, host: u32, done: Done) {
        if let Some(n) = self.deferred.get_mut(&host) {
            *n -= 1;
            if *n == 0 {
                self.deferred.remove(&host);
            }
        }
        self.apply(done);
    }

    /// Los datos abiertos del manejador `handle`, si es de uno sincrono en disco.
    fn open_of(&mut self, handle: u64) -> Option<&mut Sealed> {
        let h = self.handles.get(&handle)?;
        let Held::Access { number, .. } = h.held else { return None };
        self.origins.get_mut(&h.key)?.open.get_mut(&number).map(|f| &mut f.0)
    }

    /// Da el manejador `handle`, ya apuntado; `files`, sus datos si no estaban abiertos.
    fn ready(&mut self, handle: u64, files: Option<Copies>) -> Result<FsAnswer, FsError> {
        let record = self.record;
        // Sin el, se borro el origen o se fue el documento mientras tanto.
        let h = self.handles.get_mut(&handle).ok_or(FsError::InvalidState)?;
        let Held::Access { node, number, .. } = &mut h.held else { return Err(FsError::InvalidState) };
        let o = self.origins.get_mut(&h.key).ok_or(FsError::InvalidState)?;
        let Some(Kind::File(content)) = o.tree.node(*node).map(|n| &n.kind) else { return Err(FsError::NotFound) };
        let mut size = content.size();
        if let (Content::Disk { number: data, key, .. }, Some(d)) = (content, &o.dir) {
            let entry = match o.open.entry(*data) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let files = files.ok_or(FsError::NoModification)?;
                    e.insert((Sealed::held(d, *data, *key, record, files).map_err(|e| disk_error(&e))?, 0))
                }
            };
            entry.1 += 1;
            *number = *data;
            size = entry.0.size();
        }
        Ok(FsAnswer::Access { handle, size })
    }

    fn apply(&mut self, done: Done) {
        match done {
            Done::Nothing => {}
            Done::Cut { client, request, handle, size, ok } => {
                if let Some(file) = self.open_of(handle) {
                    file.sync_end(ok);
                }
                let cut = if ok { self.change(client, handle, size, None) } else { Err(FsError::NoModification) };
                self.settle(client, request, cut)
            }
            Done::Opened { client, request, handle, files } => self.give(client, request, handle, files),
            Done::Flushed { client, request, handle, ok } => {
                if let Some(file) = self.open_of(handle) {
                    file.sync_end(ok);
                }
                self.settle(client, request, if ok { Ok(FsAnswer::Found {}) } else { Err(FsError::NoModification) })
            }
            Done::Copied { handle, request, temp, file, ok } => {
                let Some(h) = self.handles.get_mut(&handle) else {
                    // El escritor ya no esta: su temporal tampoco.
                    drop(file);
                    let _ = std::fs::remove_file(temp);
                    return;
                };
                let (client, key) = (h.client, h.key.clone());
                let Held::Writer { busy, swap: Swap::Disk { file: slot, size, .. }, .. } = &mut h.held else { return };
                *busy = false;
                let size = *size;
                *slot = Some(file);
                if ok {
                    self.answer(client, request, FsAnswer::Writer { writer: handle, size });
                } else {
                    self.close(client, handle);
                    self.settle(client, request, Err(FsError::NotReadable));
                    self.report(&key);
                }
            }
            Done::Synced { handle, request, ok } => {
                let Some(h) = self.handles.get(&handle) else { return };
                let (client, key) = (h.client, h.key.clone());
                let result = if ok { self.replace(handle) } else { Err(FsError::NoModification) };
                if result.is_err() {
                    self.close(client, handle);
                }
                self.compact(&key);
                self.report(&key);
                self.settle(client, request, result.map(|()| FsAnswer::Found {}));
            }
        }
    }

    /// El escritor `handle`, de `client` y sin trabajo a medias.
    fn writer_of(&mut self, client: Client, handle: u64) -> Result<(&mut Swap, OriginKey), FsError> {
        let h = self.handles.get_mut(&handle).filter(|h| h.client == client).ok_or(FsError::InvalidState)?;
        match &mut h.held {
            Held::Writer { busy: false, swap, .. } => Ok((swap, h.key.clone())),
            _ => Err(FsError::InvalidState),
        }
    }

    /// Cambia un escritor: hasta `size` y, si `data`, escrito en `offset`.
    fn change_writer(&mut self, client: Client, writer: u64, size: u64, at: Option<(u64, &[u8])>) -> Result<FsAnswer, FsError> {
        let (swap, key) = self.writer_of(client, writer)?;
        let old = swap.size();
        let new = if at.is_some() { old.max(size) } else { size };
        if new > self.limits.file {
            return Err(FsError::Quota);
        }
        self.room(&key, new.saturating_sub(old))?;
        match self.writer_of(client, writer)?.0 {
            Swap::Memory(data) => match at {
                Some((offset, bytes)) => put(data, offset, bytes)?,
                None => resize(data, size)?,
            },
            Swap::Disk { file, .. } => {
                let file = file.as_mut().ok_or(FsError::InvalidState)?;
                match at {
                    Some((offset, bytes)) => file.write(offset, bytes),
                    None => file.set_len(size),
                }
                .map_err(|e| disk_error(&e))?;
            }
        }
        let o = self.origin(&key)?;
        o.used = (o.used + new).saturating_sub(old);
        self.report(&key);
        Ok(FsAnswer::Found {})
    }

    fn commit(&mut self, client: Client, request: RequestId, writer: u64) {
        if self.full(client.host) {
            return self.settle(client, request, Err(FsError::Quota));
        }
        let files = match self.writer_of(client, writer) {
            Err(why) => return self.settle(client, request, Err(why)),
            Ok((Swap::Disk { file: Some(f), .. }, _)) => match f.sync_begin() {
                Ok(files) => Some(files),
                Err(e) => return self.settle(client, request, Err(disk_error(&e))),
            },
            Ok(_) => None,
        };
        match files {
            Some(files) => {
                if let Some(Handle { held: Held::Writer { busy, .. }, .. }) = self.handles.get_mut(&writer) {
                    *busy = true;
                }
                let job: Job = Box::new(move || Done::Synced { handle: writer, request, ok: files.iter().all(|f| f.sync_data().is_ok()) });
                self.defer(client.host, job);
            }
            None => self.apply(Done::Synced { handle: writer, request, ok: true }),
        }
    }

    /// Pone lo escrito en el sitio del archivo: en disco, el viejo o el nuevo, entero.
    fn replace(&mut self, handle: u64) -> Result<(), FsError> {
        let h = self.handles.get(&handle).ok_or(FsError::InvalidState)?;
        let key = h.key.clone();
        let Held::Writer { parent, name, .. } = &h.held else { return Err(FsError::InvalidState) };
        let (parent, name) = (*parent, name.clone());
        let entries = self.limits.entries;
        let o = self.origin(&key)?;
        if o.tree.children(parent).is_none() {
            return Err(FsError::NotFound);
        }
        let existing = o.tree.child(parent, &name);
        if existing.is_some_and(|id| o.tree.children(id).is_some()) {
            return Err(FsError::InvalidModification);
        }
        if existing.is_none() && o.tree.entries() >= entries {
            return Err(FsError::Quota);
        }
        let Some(Handle { held: Held::Writer { swap, .. }, .. }) = self.handles.remove(&handle) else { return Err(FsError::InvalidState) };
        let o = self.origin(&key)?;
        let size = swap.size();
        let id = existing.unwrap_or_else(|| o.tree.number());
        let (number, data_key, content) = match (swap, o.dir.clone()) {
            (Swap::Disk { number, file: Some(file), .. }, Some(d)) => {
                let data_key = file.key();
                drop(file);
                let data = d.join(data_name(number));
                let _ = std::fs::remove_file(d.join(shadow_name(number)));
                let named = std::fs::rename(d.join(temp_name(number)), &data).and_then(|()| std::fs::metadata(&data));
                let meta = match named {
                    Ok(m) => m,
                    Err(e) => {
                        o.used = o.used.saturating_sub(size);
                        let _ = std::fs::remove_file(d.join(temp_name(number)));
                        return Err(disk_error(&e));
                    }
                };
                (number, data_key, Content::Disk { number, size, modified: meta.modified().unwrap_or(UNIX_EPOCH), key: data_key })
            }
            (Swap::Memory(data), _) => (0, Key([0; 32]), Content::Memory { data: Arc::new(data), modified: SystemTime::now() }),
            _ => return Err(FsError::InvalidState),
        };
        if let Err(why) = self.record(&key, &[Record::Put { id, parent, name: name.clone(), directory: false, number, key: data_key }]) {
            let o = self.origin(&key)?;
            o.used = o.used.saturating_sub(size);
            return Err(why);
        }
        let o = self.origin(&key)?;
        match existing {
            Some(id) => {
                if let Some(Kind::File(c)) = o.tree.node_mut(id).map(|n| &mut n.kind) {
                    let old = std::mem::replace(c, content);
                    o.used = o.used.saturating_sub(old.size());
                    if let Content::Disk { number, .. } = old {
                        o.discard_data(number);
                    }
                }
            }
            None => {
                o.tree.insert(id, parent, &name, Kind::File(content));
                o.used += ENTRY_COST;
            }
        }
        // Cerrar quiere decir que esta guardado.
        let gone = o.sync();
        later(&mut self.jobs, gone);
        Ok(())
    }

    /// Cierra un escritor (sin guardar) o un manejador de `client`.
    fn close(&mut self, client: Client, handle: u64) {
        if self.handles.get(&handle).is_none_or(|h| h.client != client) {
            return;
        }
        let Some(h) = self.handles.remove(&handle) else { return };
        let Some(o) = self.origins.get_mut(&h.key) else { return };
        match h.held {
            Held::Writer { swap, .. } => {
                o.used = o.used.saturating_sub(swap.size());
                if let (Swap::Disk { number, file, .. }, Some(d)) = (swap, &o.dir) {
                    drop(file);
                    let _ = std::fs::remove_file(d.join(temp_name(number)));
                }
            }
            Held::Access { number, .. } => {
                if let Some((_, open)) = o.open.get_mut(&number) {
                    *open -= 1;
                    if *open == 0 {
                        o.open.remove(&number);
                    }
                }
            }
        }
        self.report(&h.key);
    }

    /// El documento de `client` se fue: fuera lo que tenia abierto.
    pub fn gone(&mut self, client: Client) {
        let held: Vec<u64> = self.handles.iter().filter(|(_, h)| h.client == client).map(|(&id, _)| id).collect();
        for id in held {
            self.close(client, id);
        }
    }

    /// El renderer `host` se fue.
    pub fn gone_host(&mut self, host: u32) {
        let held: Vec<(u64, Client)> = self.handles.iter().filter(|(_, h)| h.client.host == host).map(|(&id, h)| (id, h.client)).collect();
        for (id, client) in held {
            self.close(client, id);
        }
    }

    fn give(&mut self, client: Client, request: RequestId, handle: u64, files: Option<Copies>) {
        let given = self.ready(handle, files);
        if given.is_err() {
            self.close(client, handle);
        }
        self.settle(client, request, given)
    }

    /// `createSyncAccessHandle`. Si los datos no estan abiertos, los abre y los lleva a disco otro
    /// hilo, y se contesta despues sin que este espere.
    fn access_open(&mut self, client: Client, key: &OriginKey, request: RequestId, path: &[String], mode: u8) {
        if self.full(client.host) {
            return self.settle(client, request, Err(FsError::Quota));
        }
        match self.access(client, key, path, mode) {
            Ok((handle, None)) => self.give(client, request, handle, None),
            Ok((handle, Some((dir, number)))) => {
                let job: Job = Box::new(move || Done::Opened { client, request, handle, files: sealed::bring(&dir, number) });
                self.defer(client.host, job);
            }
            Err(why) => self.settle(client, request, Err(why)),
        }
    }

    /// Apunta el manejador, que desde ya excluye a otros, y dice que datos hay que abrir.
    fn access(&mut self, client: Client, key: &OriginKey, path: &[String], mode: u8) -> Result<(u64, Option<(PathBuf, u64)>), FsError> {
        if mode > MODE_UNSAFE {
            return Err(FsError::NotAllowed);
        }
        let o = self.origin(key)?;
        let node = o.tree.file(path)?;
        let (parent, name) = o.tree.split(path)?;
        let name = name.to_string();
        let shared = |h: &Held| mode != MODE_READ_WRITE && matches!(h, Held::Access { mode: m, .. } if *m == mode);
        self.lock(client, key, parent, &name, shared)?;
        let o = self.origin(key)?;
        let closed = match (o.tree.node(node).map(|n| &n.kind), &o.dir) {
            (Some(Kind::File(Content::Disk { number, .. })), Some(d)) if !o.open.contains_key(number) => Some((d.clone(), *number)),
            _ => None,
        };
        // El numero de sus datos, cuando se abran.
        let handle = self.keep_handle(client, key, Held::Access { node, parent, name, mode, number: 0 });
        Ok((handle, closed))
    }

    /// `truncate` de un manejador. Acortar lleva antes a disco el archivo: si tiene mucho escrito sin
    /// llevar, eso lo hace otro hilo y se corta despues.
    fn truncate(&mut self, client: Client, request: RequestId, handle: u64, size: u64) {
        let writes = self.access_of(client, handle).is_ok_and(|a| a.3);
        let shorter = if writes && !self.full(client.host) { self.open_of(handle).filter(|f| size < f.size() && f.unflushed()) } else { None };
        match shorter.map(Sealed::sync_begin) {
            None => {
                let cut = self.change(client, handle, size, None);
                self.settle(client, request, cut)
            }
            Some(Err(e)) => self.settle(client, request, Err(disk_error(&e))),
            Some(Ok(files)) => {
                let job: Job = Box::new(move || Done::Cut { client, request, handle, size, ok: files.iter().all(|f| f.sync_data().is_ok()) });
                self.defer(client.host, job);
            }
        }
    }

    /// El manejador `handle` de `client`: su origen, su archivo, sus datos y si escribe.
    fn access_of(&mut self, client: Client, handle: u64) -> Result<(OriginKey, u64, u64, bool), FsError> {
        let h = self.handles.get(&handle).filter(|h| h.client == client).ok_or(FsError::InvalidState)?;
        match h.held {
            Held::Access { node, mode, number, .. } => Ok((h.key.clone(), node, number, mode != MODE_READ_ONLY)),
            Held::Writer { .. } => Err(FsError::InvalidState),
        }
    }

    fn size(&mut self, client: Client, handle: u64) -> Result<u64, FsError> {
        let (key, node, number, _) = self.access_of(client, handle)?;
        let o = self.origin(&key)?;
        if let Some((file, _)) = o.open.get(&number) {
            return Ok(file.size());
        }
        match o.tree.node(node).map(|n| &n.kind) {
            Some(Kind::File(c)) => Ok(c.size()),
            _ => Err(FsError::NotFound),
        }
    }

    fn read(&mut self, client: Client, handle: u64, offset: u64, len: u32) -> Result<FsAnswer, FsError> {
        let size = self.size(client, handle)?;
        let len = u64::from(len).min(size.saturating_sub(offset)).min(limits::MAX_DATA_CHUNK as u64) as usize;
        let (key, node, number, _) = self.access_of(client, handle)?;
        let mut out = vec![0; len];
        if len > 0 {
            let o = self.origin(&key)?;
            if let Some((file, _)) = o.open.get_mut(&number) {
                file.read(offset, &mut out, false).map_err(|_| FsError::NotReadable)?;
            } else {
                match o.tree.node(node).map(|n| &n.kind) {
                    Some(Kind::File(Content::Memory { data, .. })) => {
                        out.copy_from_slice(data.get(offset as usize..offset as usize + len).ok_or(FsError::NotReadable)?)
                    }
                    _ => return Err(FsError::NotReadable),
                }
            }
        }
        Ok(FsAnswer::Data { data: Bytes(out) })
    }

    /// Cambia el contenido de un manejador: hasta `size` y, si `data`, escrito en `offset`.
    fn change(&mut self, client: Client, handle: u64, size: u64, at: Option<(u64, &[u8])>) -> Result<FsAnswer, FsError> {
        let old = self.size(client, handle)?;
        let (key, node, number, writes) = self.access_of(client, handle)?;
        if !writes {
            return Err(FsError::NoModification);
        }
        let new = if at.is_some() { old.max(size) } else { size };
        if new > self.limits.file {
            return Err(FsError::Quota);
        }
        self.room(&key, new.saturating_sub(old))?;
        let o = self.origins.get_mut(&key).ok_or(FsError::InvalidState)?;
        let Some(Kind::File(content)) = o.tree.node_mut(node).map(|n| &mut n.kind) else { return Err(FsError::NotFound) };
        match content {
            Content::Memory { data, modified } => {
                // Copia solo si un `File` la esta leyendo, y deja sin ella a los que no.
                let data = Arc::make_mut(data);
                match at {
                    Some((offset, bytes)) => put(data, offset, bytes)?,
                    None => resize(data, size)?,
                }
                *modified = SystemTime::now();
            }
            Content::Disk { size: kept, modified, .. } => {
                let (file, _) = o.open.get_mut(&number).ok_or(FsError::InvalidState)?;
                match at {
                    Some((offset, bytes)) => file.write(offset, bytes),
                    None => file.set_len(size),
                }
                .map_err(|e| disk_error(&e))?;
                (*kept, *modified) = (file.size(), SystemTime::now());
            }
        }
        o.used = (o.used + new).saturating_sub(old);
        self.report(&key);
        Ok(FsAnswer::Size { size: new })
    }

    fn write_access(&mut self, client: Client, handle: u64, offset: u64, data: &[u8]) -> Result<FsAnswer, FsError> {
        let end = offset.checked_add(data.len() as u64).ok_or(FsError::Quota)?;
        // Escribir nada no alarga.
        self.change(client, handle, if data.is_empty() { 0 } else { end }, Some((offset, data)))
    }

    fn flush(&mut self, client: Client, request: RequestId, handle: u64) {
        if self.full(client.host) {
            return self.settle(client, request, Err(FsError::Quota));
        }
        let files = match self.access_of(client, handle) {
            Err(why) => return self.settle(client, request, Err(why)),
            Ok((key, _, number, _)) => self.origins.get_mut(&key).and_then(|o| o.open.get_mut(&number)).map(|f| f.0.sync_begin()),
        };
        match files {
            None => self.answer(client, request, FsAnswer::Found {}),
            Some(Err(e)) => self.settle(client, request, Err(disk_error(&e))),
            Some(Ok(files)) => {
                let job: Job = Box::new(move || Done::Flushed { client, request, handle, ok: files.iter().all(|f| f.sync_data().is_ok()) });
                self.defer(client.host, job);
            }
        }
    }

    /// Borra las carpetas `dirs`: lo nuestro que tengan, y ellas si se quedan vacias.
    fn erase_dirs(&mut self, dirs: &[String]) {
        let (Some(root), Some(erase)) = (&self.root, &mut self.erase) else { return };
        let names: Vec<String> = dirs.iter().flat_map(|d| our_files(&root.join(d)).into_iter().map(move |f| format!("{d}/{}", f.0))).collect();
        erase.remove_all(names.iter().map(String::as_str));
        for d in dirs {
            let _ = std::fs::remove_dir(root.join(d));
        }
    }

    /// Las carpetas de origen que hay y cumplen `goes`.
    fn origin_dirs(&self, goes: impl Fn(&str) -> bool) -> Vec<String> {
        let Some(root) = &self.root else { return Vec::new() };
        std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .filter(|n| origin_dir(n) && goes(n))
            .collect()
    }

    /// Borra lo del origen `key` (`Clear-Site-Data`, «borrar este sitio»): tambien lo apartado. Lo
    /// que tuviera abierto deja de valer.
    pub fn forget(&mut self, key: &OriginKey) {
        self.handles.retain(|_, h| &h.key != key);
        self.origins.remove(key);
        self.reported.remove(key);
        if let Some(sink) = &self.sink {
            sink(key, 0);
        }
        let base = base_name(key);
        let mut dirs = self.origin_dirs(|n| dir_number(n, &base).is_some());
        if let Some(root) = &self.root {
            dirs.retain(|d| disk::owner(&root.join(d), self.cipher.as_ref()).is_none_or(|o| &o == key));
        }
        self.erase_dirs(&dirs);
    }

    /// Borra los origenes que cumplen `goes` (particion, origen, segundo de su ultimo cambio).
    pub fn clear(&mut self, goes: &dyn Fn(&str, &str, i64) -> bool) {
        for o in self.origins.values_mut() {
            o.sync().iter().for_each(|p| drop(std::fs::remove_file(p)));
        }
        let mut keys: Vec<(OriginKey, i64)> = self.on_disk().into_iter().map(|(k, _, _, m)| (k, m)).collect();
        keys.extend(self.origins.iter().filter(|(_, o)| o.dir.is_none()).map(|(k, _)| (k.clone(), i64::MAX)));
        for (key, modified) in keys {
            if goes(&key.0, &key.1, modified) {
                self.forget(&key);
            }
        }
    }

    /// «Borrar todo»: tambien lo que no se sabe de quien es.
    pub fn clear_all(&mut self) {
        let keys: Vec<OriginKey> = self.reported.keys().chain(self.origins.keys()).cloned().collect();
        for key in keys {
            self.forget(&key);
        }
        self.handles.clear();
        let dirs = self.origin_dirs(|_| true);
        self.erase_dirs(&dirs);
    }
}

fn free_space(dir: &Path) -> Option<u64> {
    // La carpeta puede no existir aun: vale la de encima.
    let dir = dir.ancestors().find(|d| d.is_dir())?;
    sillar_sys::system::disk_space(dir).ok().map(|d| d.0)
}

/// Escribe `data` en `offset`, con ceros en el hueco que quede.
fn put(held: &mut Vec<u8>, offset: u64, data: &[u8]) -> Result<(), FsError> {
    let start = usize::try_from(offset).map_err(|_| FsError::Quota)?;
    let end = start.checked_add(data.len()).ok_or(FsError::Quota)?;
    if !data.is_empty() && end > held.len() {
        held.try_reserve(end - held.len()).map_err(|_| FsError::Quota)?;
        held.resize(end, 0);
    }
    if !data.is_empty() {
        held[start..end].copy_from_slice(data);
    }
    Ok(())
}

fn resize(data: &mut Vec<u8>, to: u64) -> Result<(), FsError> {
    let to = usize::try_from(to).map_err(|_| FsError::Quota)?;
    data.try_reserve(to.saturating_sub(data.len())).map_err(|_| FsError::Quota)?;
    data.resize(to, 0);
    Ok(())
}

/// Copiar en el temporal de un escritor lo que ya tenia el archivo, que va con otra clave.
struct Copy {
    from: Sealed,
    to: Box<Sealed>,
    temp: PathBuf,
}

impl Copy {
    fn job(mut self, handle: u64, request: RequestId) -> Job {
        Box::new(move || {
            let mut chunk = vec![0; 256 << 10];
            let mut at = 0;
            let mut ok = true;
            while ok && at < self.from.size() {
                let n = (self.from.size() - at).min(chunk.len() as u64) as usize;
                ok = self.from.read(at, &mut chunk[..n], true).is_ok() && self.to.write(at, &chunk[..n]).is_ok();
                at += n as u64;
            }
            Done::Copied { handle, request, temp: self.temp, file: self.to, ok }
        })
    }
}
