//! Registros de service workers en disco: un archivo por particion y origen, sellado como el resto
//! del perfil. Cada escritura es entera (temporal, a disco y renombrado encima), asi que el
//! archivo es el viejo o el nuevo. Uno estropeado se borra y no impide nada: la web vuelve a
//! registrar su service worker. Uno que no se puede leer (tomado, o sin descifrar) no se toca: lo
//! nuevo va a otro, y se va al borrar el sitio.
//!
//! Formato: firma, un byte de cifrado y dos registros (`u32` de longitud, `u32` de CRC-32 y
//! contenido): de que particion y origen es y cuando se escribio, y sus registros (`sillar_sw`). La
//! fecha del archivo es la de su ultimo uso: con ella se elige cual se quita al pasar de los topes.
//!
//! Abrirlo solo lista los nombres. De cada clave se lee lo suyo cuando se pide, por el principio del
//! nombre (`base_name`); el resto, despues y sin prisa ([`Store::step`]), o de golpe en cuanto algo
//! necesita saberlo todo.

use sillar_idb::disk::{Cipher, MARKED};
use sillar_idb::erase::Erase;
use sillar_idb::tlv::Item;
use sillar_sw::Key;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"SILSW\x01\x00\x00";
/// Si el principio es de un formato posterior: esta, no se entiende y no se toca.
fn newer(data: &[u8]) -> bool {
    data.strip_prefix(&MAGIC[..5]).and_then(<[u8]>::first).is_some_and(|&v| v > MAGIC[5])
}
/// Entropia de DPAPI de estos archivos.
const E_SW: &[u8] = b"sillar-serviceworkers-v1";
/// Extension de los archivos, y de los que se estan escribiendo.
const EXT: &str = "sw";
const TEMP: &str = "tmp";
/// Cabecera mas larga que se lee (dos origenes).
const MAX_HEADER: usize = 64 << 10;
/// Archivo mas grande que se lee: por encima de la cuota de un sitio.
const MAX_FILE: u64 = 1 << 30;

/// Topes de lo guardado. Chrome no cuenta sitios y deja a todo lo guardado junto el 80 % del disco;
/// al pasarse quita enteros los sitios menos usados, sin tocar los abiertos, que es lo que se hace
/// aqui con topes menores (el de bytes, el de IndexedDB).
const MAX_SITES: usize = 1000;

/// El cifrado del perfil.
pub struct Dpapi;

impl Cipher for Dpapi {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        sillar_crypto::seal::protect(plain, E_SW).ok()
    }
    fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        sillar_crypto::seal::unprotect(sealed, E_SW).ok()
    }
    fn lost(&self, path: &Path, data: &[u8]) -> bool {
        sillar_sys::replace::lost(path, data)
    }
    fn found(&self, path: &Path) {
        sillar_sys::replace::found(path);
    }
}

struct Entry {
    path: PathBuf,
    size: u64,
    /// Ultima escritura y ultimo uso, en segundos desde 1970.
    modified: i64,
    used: i64,
}

/// A quien se cuenta lo que ocupa una clave.
type Tell = Box<dyn Fn(&Key, u64) + Send>;

pub struct Store {
    dir: PathBuf,
    cipher: Option<Arc<dyn Cipher>>,
    /// Lo leido hasta ahora.
    files: HashMap<Key, Entry>,
    /// Los archivos que hay, por el principio de su nombre.
    names: HashMap<String, Vec<String>>,
    /// Los principios cuyos archivos faltan por mirar.
    unseen: BTreeSet<String>,
    /// A quien se cuenta lo que ocupa cada clave segun se lee.
    found_entry: Option<Tell>,
    /// Sitios y bytes como mucho.
    caps: (usize, u64),
    /// Las claves que no se quitan: las que dijo [`Self::keep_within`] y las leidas o guardadas
    /// desde entonces.
    open: HashSet<Key>,
    /// Falta recortar.
    trim_due: bool,
    /// Los borrados que no se han podido hacer.
    erase: Erase,
    /// Los que no se leen: no se sabe si estan borrados, o no se han podido leer al arrancar.
    hidden: Vec<PathBuf>,
    /// Las claves con un archivo que no se ha podido leer: borrar el sitio tambien va a por el.
    failed: HashSet<Key>,
}

/// Por que no se lee un archivo.
enum Bad {
    /// No ahora: tomado, o el sistema no lo descifra.
    Unread,
    /// No es un archivo entero de estos.
    Damaged,
}

/// El principio de los nombres de los archivos de `key`: `<hash>-<n>.sw`.
pub(super) fn base_name(key: &Key) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.0.bytes().chain(*b"\n").chain(key.1.bytes()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// El principio de `name`; de un nombre que no es de estos, todo el.
fn base_of(name: &str) -> &str {
    name.rsplit_once('-').map_or(name, |x| x.0)
}

/// El nombre de `path`, si es de un archivo de registros.
fn saved_name(path: &Path) -> Option<&str> {
    file_name(path).filter(|_| path.extension().is_some_and(|x| x == EXT))
}

/// Los principios de los nombres que hay en `dir`, sin abrir ningun archivo: una clave cuyo
/// principio no este no tiene nada guardado.
pub(super) fn bases(dir: &Path) -> HashSet<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return HashSet::new() };
    rd.flatten().filter_map(|e| saved_name(&e.path()).map(|n| base_of(n).to_string())).collect()
}

/// El numero de `name` entre los de `base`; `None` si no es de ellos.
fn number(name: &str, base: &str) -> Option<u32> {
    name.strip_prefix(base)?.strip_prefix('-')?.strip_suffix(EXT)?.strip_suffix('.')?.parse().ok()
}

fn file_name(path: &Path) -> Option<&str> {
    path.file_name().and_then(|n| n.to_str())
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn mtime(meta: &std::fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

/// Un registro del principio de `data`, y lo que sigue.
fn record(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let len = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    let crc = u32::from_le_bytes(data.get(4..8)?.try_into().ok()?);
    let body = data.get(8..)?.get(..len)?;
    (sillar_codec::crc32(body) == crc).then(|| (body, &data[8 + len..]))
}

impl Store {
    /// Lista lo que hay en `dir` sin abrir ningun archivo; la carpeta no se crea hasta que haya que
    /// guardar.
    pub fn open(dir: &Path, cipher: Option<Arc<dyn Cipher>>) -> Store {
        let erase = Erase::open(dir, cipher.clone());
        let mut s = Store {
            dir: dir.to_path_buf(),
            cipher,
            files: HashMap::new(),
            names: HashMap::new(),
            unseen: BTreeSet::new(),
            found_entry: None,
            caps: (MAX_SITES, sillar_idb::Quota::default().total),
            open: HashSet::new(),
            trim_due: true,
            erase,
            hidden: Vec::new(),
            failed: HashSet::new(),
        };
        let Ok(rd) = std::fs::read_dir(dir) else { return s };
        for e in rd.flatten() {
            let path = e.path();
            if path.extension().is_some_and(|x| x == TEMP) {
                // Restos de una escritura interrumpida.
                let _ = std::fs::remove_file(&path);
            }
            let Some(name) = saved_name(&path) else { continue };
            let base = base_of(name).to_string();
            s.unseen.insert(base.clone());
            s.names.entry(base).or_default().push(name.to_string());
        }
        s
    }

    /// Cuenta a `found` lo que ocupa cada clave segun se lee.
    pub fn on_entry(&mut self, found: impl Fn(&Key, u64) + Send + 'static) {
        self.found_entry = Some(Box::new(found));
    }

    /// Queda algo por mirar.
    pub fn has_unseen(&self) -> bool {
        !self.unseen.is_empty()
    }

    /// Mira lo de un principio de los que faltan.
    pub fn step(&mut self) {
        if let Some(base) = self.unseen.pop_first() {
            self.look_at(&base);
        }
    }

    /// Recorta a los topes sin quitar las claves de `open`, en cuanto todo este mirado.
    pub fn keep_within(&mut self, open: HashSet<Key>) {
        self.open = open;
        self.trim_due = true;
        self.trim();
    }

    /// Si toca y ya se sabe todo lo que hay, quita enteras las claves menos usadas que sobren.
    pub fn trim(&mut self) {
        if !self.trim_due || self.has_unseen() {
            return;
        }
        self.trim_due = false;
        let (mut sites, mut bytes) = (self.files.len(), self.files.values().map(|e| e.size).sum::<u64>());
        if sites <= self.caps.0 && bytes <= self.caps.1 {
            return;
        }
        let idle = self.files.iter().filter(|(k, _)| !self.open.contains(*k));
        let mut idle: Vec<(i64, Key, u64)> = idle.map(|(k, e)| (e.used, k.clone(), e.size)).collect();
        idle.sort_unstable();
        for (_, key, size) in idle {
            if sites <= self.caps.0 && bytes <= self.caps.1 {
                break;
            }
            self.remove(&key);
            if let Some(tell) = &self.found_entry {
                tell(&key, 0);
            }
            (sites, bytes) = (sites - 1, bytes - size);
        }
    }

    /// Mira todo lo que falta.
    fn sweep(&mut self) {
        while self.has_unseen() {
            self.step();
        }
    }

    /// Mira los archivos de `base`, si no estan mirados ya.
    fn look(&mut self, base: &str) {
        if self.unseen.remove(base) {
            self.look_at(base);
        }
    }

    /// Lee de que es cada archivo de `base`: los estropeados se borran.
    fn look_at(&mut self, base: &str) {
        for name in self.names.get(base).cloned().unwrap_or_default() {
            let path = self.dir.join(&name);
            if self.erase.hides(&name) {
                if self.erase.unread() {
                    self.hidden.push(path);
                }
                continue;
            }
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            match self.header(&path) {
                Ok((key, written)) => self.keep_newest(key, Entry { path, size: meta.len(), modified: written, used: mtime(&meta) }),
                Err(Bad::Unread) => self.hidden.push(path),
                Err(Bad::Damaged) => {
                    self.found(&path);
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }

    /// Una clave con dos archivos (se guardo mientras el primero no se podia leer): vale el ultimo
    /// que cambio. El otro queda como esta, sin leer, hasta que se borre el sitio.
    fn keep_newest(&mut self, key: Key, found: Entry) {
        let base = base_name(&key);
        // Con la misma hora, el de numero mayor se creo despues.
        let age = |e: &Entry| (std::fs::metadata(&e.path).and_then(|m| m.modified()).ok(), file_name(&e.path).and_then(|n| number(n, &base)));
        if self.files.get(&key).is_none_or(|have| age(have) < age(&found)) {
            if let Some(tell) = &self.found_entry {
                tell(&key, found.size);
            }
            self.files.insert(key, found);
        }
    }

    /// Los archivos que hay de una clave, tambien los que no se leen. El nombre los atribuye sin
    /// abrirlos; uno cuya cabecera diga otra clave no es suyo.
    fn files_of(&self, key: &Key) -> Vec<PathBuf> {
        let base = base_name(key);
        let names = self.names.get(&base).into_iter().flatten().filter(|n| number(n, &base).is_some());
        names.map(|n| self.dir.join(n)).filter(|p| p.exists() && self.header(p).ok().is_none_or(|other| other.0 == *key)).collect()
    }

    fn found(&self, path: &Path) {
        if let Some(c) = &self.cipher {
            c.found(path);
        }
    }

    /// `read`, contando lo que no se descifra: cuando ya se da por perdido es un archivo
    /// estropeado.
    fn counted<T>(&self, path: &Path, data: &[u8], read: Result<T, Bad>) -> Result<T, Bad> {
        match (read, &self.cipher) {
            (Err(Bad::Unread), Some(c)) if c.lost(path, &data[..data.len().min(MARKED)]) => Err(Bad::Damaged),
            (read, _) => read,
        }
    }

    fn delete(&mut self, path: &Path) {
        self.found(path);
        if let Some(name) = file_name(path) {
            self.erase.remove(name);
        }
    }

    /// Las claves escritas antes de `since`, tambien las que no se estan leyendo.
    pub fn older(&mut self, since: i64) -> HashSet<Key> {
        self.sweep();
        let before = |p: &PathBuf| std::fs::metadata(p).is_ok_and(|m| mtime(&m) < since);
        let hidden = self.hidden.iter().filter_map(|p| self.header(p).ok()).filter(|h| h.1 < since).map(|h| h.0);
        let failed = self.failed.iter().filter(|k| self.files_of(k).iter().all(before)).cloned();
        let seen = self.files.iter().filter(|(_, e)| e.modified < since).map(|(k, _)| k.clone());
        seen.chain(hidden).chain(failed).collect()
    }

    /// Borra, de los que no se leen, los que cumplen `pred`: saber de quien son no es usar lo que
    /// guardan. Del que no se sepa, clave vacia.
    pub fn clear_hidden(&mut self, pred: impl Fn(&Key) -> bool) {
        self.sweep();
        for key in self.failed.iter().filter(|k| pred(k)).cloned().collect::<Vec<_>>() {
            self.remove(&key);
        }
        for path in std::mem::take(&mut self.hidden) {
            if pred(&self.header(&path).map(|h| h.0).unwrap_or_default()) {
                self.delete(&path);
            } else {
                self.hidden.push(path);
            }
        }
    }

    /// Lo sellado en un registro. Que el sistema no lo descifre no quiere decir que este mal.
    fn opened(&self, flag: u8, body: &[u8]) -> Result<Item, Bad> {
        let plain = match (flag, &self.cipher) {
            (1, Some(c)) => c.open(body).ok_or(Bad::Unread)?,
            (0, None) => body.to_vec(),
            _ => return Err(Bad::Damaged),
        };
        Item::decode(&plain).ok_or(Bad::Damaged)
    }

    /// La clave de una cabecera y cuando se escribio.
    fn key_of(&self, flag: u8, body: &[u8]) -> Result<(Key, i64), Bad> {
        let it = self.opened(flag, body)?;
        let l = it.list().filter(|l| l.len() == 3).ok_or(Bad::Damaged)?;
        let s = |i: usize| l[i].as_str().and_then(|s| String::from_utf16(s).ok()).ok_or(Bad::Damaged);
        let Item::Num(written) = l[2] else { return Err(Bad::Damaged) };
        Ok(((s(0)?, s(1)?), written as i64))
    }

    fn header(&self, path: &Path) -> Result<(Key, i64), Bad> {
        // Que se acabe antes de tiempo es del archivo; lo demas, de este momento.
        let failed = |e: std::io::Error| if e.kind() == std::io::ErrorKind::UnexpectedEof { Bad::Damaged } else { Bad::Unread };
        let mut f = File::open(path).map_err(failed)?;
        let mut head = [0u8; 9 + 8];
        f.read_exact(&mut head).map_err(failed)?;
        let len = u32::from_le_bytes([head[9], head[10], head[11], head[12]]) as usize;
        if newer(&head) {
            return Err(Bad::Unread);
        }
        if &head[..8] != MAGIC || len > MAX_HEADER {
            return Err(Bad::Damaged);
        }
        let mut data = head[9..].to_vec();
        data.resize(8 + len, 0);
        f.read_exact(&mut data[8..]).map_err(failed)?;
        let key = self.key_of(head[8], record(&data).ok_or(Bad::Damaged)?.0);
        self.counted(path, &data, key)
    }

    fn read(&self, key: &Key, path: &Path) -> Result<Vec<Item>, Bad> {
        if std::fs::metadata(path).map_err(|_| Bad::Unread)?.len() > MAX_FILE {
            return Err(Bad::Damaged);
        }
        let data = std::fs::read(path).map_err(|_| Bad::Unread)?;
        if newer(&data) {
            return Err(Bad::Unread);
        }
        let flag = *data.get(8).filter(|_| data.starts_with(MAGIC)).ok_or(Bad::Damaged)?;
        let (head, rest) = record(&data[9..]).ok_or(Bad::Damaged)?;
        let (body, _) = record(rest).ok_or(Bad::Damaged)?;
        if self.counted(path, &data, self.key_of(flag, head))?.0 != *key {
            return Err(Bad::Damaged);
        }
        let items = self.counted(path, &data, self.opened(flag, body))?.list().map(<[Item]>::to_vec).ok_or(Bad::Damaged)?;
        self.found(path);
        Ok(items)
    }

    /// Lo guardado de una clave; vacio si no hay nada, no se puede leer o esta estropeado (y
    /// entonces se borra).
    pub fn load(&mut self, key: &Key) -> Vec<Item> {
        self.open.insert(key.clone());
        self.look(&base_name(key));
        let Some(e) = self.files.get(key) else {
            if !self.hidden.is_empty() && !self.files_of(key).is_empty() {
                self.failed.insert(key.clone());
            }
            return Vec::new();
        };
        let path = e.path.clone();
        match self.read(key, &path) {
            Ok(items) => {
                self.mark_used(key);
                return items;
            }
            Err(Bad::Unread) => {
                self.failed.insert(key.clone());
            }
            Err(Bad::Damaged) => self.delete(&path),
        }
        self.files.remove(key);
        Vec::new()
    }

    /// Apunta que se usa ahora, tambien para la proxima vez que se abra.
    fn mark_used(&mut self, key: &Key) {
        let Some(e) = self.files.get_mut(key) else { return };
        e.used = now();
        // Sin poder, se queda con la fecha de antes.
        let _ = File::options().write(true).open(&e.path).and_then(|f| f.set_modified(std::time::SystemTime::now()));
    }

    /// Guarda los registros de una clave, o borra su archivo si no le queda ninguno. Con mas
    /// archivos de la clave se deja el vigente vacio: quitarlo haria volver a otro.
    pub fn save(&mut self, key: &Key, items: &[Item]) {
        // Se escribe sobre el vigente: hay que saber cual es.
        self.open.insert(key.clone());
        self.look(&base_name(key));
        if items.is_empty() {
            // Sin vigente no hay nada que tocar.
            let Some(current) = self.files.get(key).map(|e| e.path.clone()) else { return };
            if self.files_of(key).iter().all(|p| *p == current || file_name(p).is_some_and(|n| self.erase.lists(n))) {
                self.files.remove(key);
                self.delete(&current);
                return;
            }
        }
        let header = Item::List(vec![Item::str(&key.0), Item::str(&key.1), Item::Num(now() as f64)]);
        let mut data = MAGIC.to_vec();
        data.push(u8::from(self.cipher.is_some()));
        for it in [header, Item::List(items.to_vec())] {
            let plain = it.to_bytes();
            let body = match &self.cipher {
                Some(c) => c.seal(&plain),
                None => Some(plain),
            };
            // Sin poder sellar no se escribe nada en claro.
            let Some(body) = body else { return };
            data.extend_from_slice(&(body.len() as u32).to_le_bytes());
            data.extend_from_slice(&sillar_codec::crc32(&body).to_le_bytes());
            data.extend_from_slice(&body);
        }
        let path = self.files.get(key).map_or_else(|| self.new_path(key), |e| e.path.clone());
        if write_atomic(&path, &data).is_ok() {
            if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
                self.erase.written(name);
            }
            if let Some(name) = file_name(&path) {
                let names = self.names.entry(base_name(key)).or_default();
                if !names.iter().any(|n| n == name) {
                    names.push(name.to_string());
                }
            }
            self.files.insert(key.clone(), Entry { path, size: data.len() as u64, modified: now(), used: now() });
        }
    }

    /// Borra la clave: el archivo vigente y los demas que haya de ella.
    pub fn remove(&mut self, key: &Key) {
        self.look(&base_name(key));
        let paths = self.files_of(key);
        for path in &paths {
            self.found(path);
        }
        self.files.remove(key);
        self.failed.remove(key);
        self.hidden.retain(|p| !paths.contains(p));
        self.erase.remove_all(paths.iter().filter_map(|p| file_name(p)));
    }

    /// Queda algun borrado por hacer.
    pub fn erasing(&self) -> bool {
        self.erase.pending()
    }

    /// Reintenta los borrados que faltan.
    pub fn retry(&mut self) {
        self.erase.retry();
    }

    /// Las claves de todo lo que hay, se lea o no; la vacia, de lo que no se sabe de quien es.
    pub fn keys(&mut self) -> Vec<Key> {
        self.sweep();
        let hidden = self.hidden.iter().map(|p| self.header(p).map(|h| h.0).unwrap_or_default());
        self.files.keys().cloned().chain(hidden).chain(self.failed.iter().cloned()).collect()
    }

    /// Las claves guardadas, con su tamano y su ultima escritura.
    pub fn listing(&mut self) -> impl Iterator<Item = (&Key, u64, i64)> {
        self.sweep();
        self.files.iter().map(|(k, e)| (k, e.size, e.modified))
    }

    fn new_path(&self, key: &Key) -> PathBuf {
        let base = base_name(key);
        let mut n = 0u32;
        loop {
            let name = format!("{base}-{n}.{EXT}");
            let path = self.dir.join(&name);
            if !path.exists() && !self.erase.lists(&name) {
                return path;
            }
            n += 1;
        }
    }
}

fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        sillar_sys::system::create_private_dir_all(dir)?;
    }
    let temp = path.with_extension(TEMP);
    let mut new = std::fs::OpenOptions::new();
    let written = sillar_sys::system::private(new.write(true).create(true).truncate(true)).open(&temp).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    let done = written.and_then(|()| std::fs::rename(&temp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_sys::system::testing;

    /// Sella dando la vuelta a los bytes (nada de DPAPI en una prueba de formato).
    struct Flip;
    impl Cipher for Flip {
        fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
            Some(plain.iter().map(|b| !b).collect())
        }
        fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
            self.seal(sealed)
        }
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sillar-sw-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn key(origin: &str) -> Key {
        ("https://a.example".into(), origin.into())
    }

    fn files(d: &Path) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        v.sort();
        v
    }

    /// No abre nada; con `true`, ademas, ya lo da por perdido.
    struct Sealed(bool);
    impl Cipher for Sealed {
        fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
            Flip.seal(plain)
        }
        fn open(&self, _: &[u8]) -> Option<Vec<u8>> {
            None
        }
        fn lost(&self, _: &Path, _: &[u8]) -> bool {
            self.0
        }
    }

    #[test]
    fn lo_que_ya_no_se_va_a_descifrar_se_quita() {
        let d = temp("perdido");
        let k = key("https://a.example");
        Store::open(&d, Some(Arc::new(Flip))).save(&k, &[Item::str("x")]);
        let mut s = Store::open(&d, Some(Arc::new(Sealed(false))));
        assert!(s.load(&k).is_empty());
        assert_eq!(files(&d).len(), 1, "sin darlo por perdido no se toca");
        drop(s);
        // Se mira con el barrido, no al abrir.
        assert_eq!(Store::open(&d, Some(Arc::new(Sealed(true)))).listing().count(), 0);
        assert!(files(&d).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// El de un formato posterior no se borra, ni al mirarlo ni al recortar, y queda como esta.
    #[test]
    fn el_de_una_version_posterior_no_se_toca() {
        let d = temp("posterior");
        let k = key("https://a.example");
        let cipher = || Some(Arc::new(Flip) as Arc<dyn Cipher>);
        Store::open(&d, cipher()).save(&k, &[Item::str("x")]);
        let file = files(&d).remove(0);
        let mut newer = std::fs::read(&file).unwrap();
        newer[5] = 2;
        std::fs::write(&file, &newer).unwrap();
        let mut s = Store::open(&d, cipher());
        assert!(s.load(&k).is_empty());
        assert_eq!(s.listing().count(), 0);
        s.keep_within(HashSet::new());
        drop(s);
        assert_eq!(files(&d), std::slice::from_ref(&file));
        // Lo que la web guarde mientras va a otro archivo.
        Store::open(&d, cipher()).save(&k, &[Item::str("de la anterior")]);
        assert_eq!(files(&d).len(), 2);
        assert_eq!(std::fs::read(&file).unwrap(), newer);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn se_guarda_sellado_y_entero() {
        let d = temp("entero");
        let cipher = || Some(Arc::new(Flip) as Arc<dyn Cipher>);
        let mut s = Store::open(&d, cipher());
        assert!(!d.exists(), "sin nada que guardar no hay carpeta");
        let items = vec![Item::str("secreto-del-script")];
        let (a, b) = (key("https://a.example"), key("https://b.example"));
        s.save(&a, &items);
        s.save(&b, &items);
        s.save(&a, &items);
        assert_eq!(files(&d).len(), 2);
        let raw = std::fs::read(&files(&d)[0]).unwrap();
        let plain = Item::str("secreto-del-script").to_bytes();
        assert!(!raw.windows(plain.len()).any(|w| w == plain), "en claro en el disco");
        let mut s = Store::open(&d, cipher());
        assert_eq!(s.listing().count(), 2);
        assert_eq!(s.load(&a), items);
        s.save(&a, &[]);
        assert_eq!(files(&d).len(), 1);
        assert!(s.load(&a).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Al pasar de los topes se quitan enteros los menos usados, nunca uno abierto.
    #[test]
    fn al_pasar_de_los_topes_se_va_lo_menos_usado() {
        use std::time::{Duration, UNIX_EPOCH};
        let d = temp("topes");
        let keys: Vec<Key> = (0..4).map(|i| key(&format!("https://s{i}.example"))).collect();
        let mut s = Store::open(&d, None);
        for k in &keys {
            s.save(k, &[Item::str("x")]);
        }
        // El ultimo uso es la fecha del archivo: el primero, el mas viejo.
        for (i, k) in keys.iter().enumerate() {
            let at = UNIX_EPOCH + Duration::from_secs(1000 + i as u64);
            File::options().write(true).open(&s.files[k].path).unwrap().set_modified(at).unwrap();
        }
        // Usarlo se apunta en disco: la vez siguiente es el ultimo.
        assert_eq!(Store::open(&d, None).load(&keys[0]), [Item::str("x")]);
        let mut s = Store::open(&d, None);
        s.caps = (2, u64::MAX);
        s.keep_within([keys[1].clone()].into());
        assert_eq!(files(&d).len(), 4, "sin haberlo mirado todo no se quita nada");
        s.sweep();
        s.trim();
        let kept = |s: &mut Store| s.keys().into_iter().collect::<BTreeSet<_>>();
        assert_eq!(kept(&mut s), [keys[0].clone(), keys[1].clone()].into(), "el usado y el abierto");
        assert_eq!(files(&d).len(), 2);
        // Por bytes, sin nada abierto.
        let one = s.files[&keys[0]].size;
        s.caps = (10, one);
        s.keep_within(HashSet::new());
        assert_eq!(kept(&mut s), [keys[0].clone()].into());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Abrir no abre ningun archivo, y pedir una clave abre solo el suyo.
    #[test]
    fn de_una_clave_se_lee_solo_lo_suyo() {
        struct Counted(Arc<std::sync::atomic::AtomicUsize>);
        impl Cipher for Counted {
            fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
                Flip.seal(plain)
            }
            fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Flip.open(sealed)
            }
        }
        let d = temp("una");
        let opened = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = || opened.load(std::sync::atomic::Ordering::Relaxed);
        let cipher = || Some(Arc::new(Counted(opened.clone())) as Arc<dyn Cipher>);
        let (a, b, c) = (key("https://a.example"), key("https://b.example"), key("https://c.example"));
        let mut s = Store::open(&d, cipher());
        for k in [&a, &b] {
            s.save(k, &[Item::str("x")]);
        }
        let mut s = Store::open(&d, cipher());
        assert_eq!(count(), 0, "abrir ha leido algo");
        assert!(s.load(&c).is_empty() && count() == 0, "de lo que no hay no se lee nada");
        assert_eq!(s.load(&a), [Item::str("x")]);
        // La cabecera al mirarlo, y la cabecera y los registros al cargarlo.
        assert_eq!(count(), 3);
        assert!(!s.files.contains_key(&b) && s.has_unseen());
        s.step();
        assert!(s.files.contains_key(&b) && !s.has_unseen() && count() == 4);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lo_danado_se_borra_y_lo_demas_sigue() {
        let d = temp("danado");
        let mut s = Store::open(&d, None);
        let (a, b, c) = (key("https://a.example"), key("https://b.example"), key("https://c.example"));
        for k in [&a, &b, &c] {
            s.save(k, &[Item::str("x")]);
        }
        let paths: HashMap<Key, PathBuf> = s.files.iter().map(|(k, e)| (k.clone(), e.path.clone())).collect();
        // Cabecera rota, datos cortados, un archivo ajeno y un temporal a medias.
        std::fs::write(&paths[&a], b"basura").unwrap();
        let whole = std::fs::read(&paths[&b]).unwrap();
        std::fs::write(&paths[&b], &whole[..whole.len() - 1]).unwrap();
        std::fs::write(d.join("medio.tmp"), b"x").unwrap();
        let mut s = Store::open(&d, None);
        assert_eq!(s.listing().count(), 2);
        assert!(s.load(&a).is_empty() && s.load(&b).is_empty());
        assert_eq!(s.load(&c), [Item::str("x")]);
        assert_eq!(files(&d), [paths[&c].clone()]);
        // Con otro cifrado no se entiende: fuera.
        let mut s = Store::open(&d, Some(Arc::new(Flip)));
        assert_eq!(s.listing().count(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un borrado que el sistema no deja hacer (otro programa tiene el archivo sin compartir el
    /// borrado) no vuelve al arrancar, y se hace cuando deja.
    #[cfg(windows)]
    #[test]
    fn lo_borrado_no_vuelve_aunque_no_se_deje_borrar() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = temp("tomado");
        let mut s = Store::open(&d, None);
        let a = key("https://a.example");
        s.save(&a, &[Item::str("x")]);
        let path = files(&d)[0].clone();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&path).unwrap();
        s.remove(&a);
        assert!(path.exists(), "no se ha podido borrar");
        let mut s = Store::open(&d, None);
        assert_eq!(s.listing().count(), 0, "vuelve al arrancar");
        assert!(s.load(&a).is_empty());
        drop(held);
        let mut s = Store::open(&d, None);
        assert_eq!(s.listing().count(), 0);
        assert!(files(&d).is_empty(), "queda algo en disco: {:?}", files(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Deja el archivo como lo tiene quien no deja ni leerlo.
    fn hold_all(path: &Path) -> testing::Unreadable {
        testing::deny_reading(path).unwrap()
    }

    /// El bueno tomado al arrancar: se registra otro, y el bueno ni se borra ni se toca, hasta que
    /// se borra el sitio (tambien tras reiniciar).
    #[test]
    fn el_archivo_que_no_se_pudo_leer_queda_hasta_borrar_su_sitio() {
        let d = temp("sombra");
        let a = key("https://a.example");
        Store::open(&d, None).save(&a, &[Item::str("bueno")]);
        let good = files(&d)[0].clone();
        let original = std::fs::read(&good).unwrap();
        let held = hold_all(&good);
        let mut s = Store::open(&d, None);
        assert!(s.load(&a).is_empty());
        s.save(&a, &[Item::str("otro")]);
        drop(held);
        assert_eq!(files(&d).len(), 2);
        for _ in 0..2 {
            let mut s = Store::open(&d, None);
            assert_eq!(s.load(&a), [Item::str("otro")]);
            assert_eq!(std::fs::read(&good).unwrap(), original, "el bueno sigue en disco");
        }
        // La web se queda sin registros: el anterior no vuelve.
        Store::open(&d, None).save(&a, &[]);
        let mut s = Store::open(&d, None);
        assert_eq!(s.load(&a), [], "ha vuelto el anterior");
        assert_eq!(files(&d).len(), 2);
        s.remove(&a);
        assert!(files(&d).is_empty(), "borrar el sitio se los lleva a los dos: {:?}", files(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sin nada nuevo que guardar, borrar el sitio alcanza igual a lo que no se pudo leer; por
    /// intervalo, solo si es de el.
    #[test]
    fn borrar_el_sitio_alcanza_al_archivo_tomado() {
        for tras_arrancar in [false, true] {
            let d = temp("tomado-sitio");
            let a = key("https://a.example");
            Store::open(&d, None).save(&a, &[Item::str("bueno")]);
            let good = files(&d)[0].clone();
            let held = (!tras_arrancar).then(|| hold_all(&good));
            let mut s = Store::open(&d, None);
            let held = held.unwrap_or_else(|| hold_all(&good));
            assert!(s.load(&a).is_empty());
            assert!(!s.older(0).contains(&a) && s.older(i64::MAX).contains(&a), "tiene su fecha");
            s.clear_hidden(|k| k.1 == "https://otro.example");
            s.clear_hidden(|k| *k == a);
            drop(held);
            let mut s = Store::open(&d, None);
            assert_eq!(s.listing().count(), 0, "tras arrancar: {tras_arrancar}");
            assert!(files(&d).iter().all(|p| p.extension().is_none_or(|x| x != EXT)), "{:?}", files(&d));
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// Lo que no se descifra ahora no se borra ni se pisa, al arrancar o al cargar.
    #[test]
    fn sin_descifrar_no_se_borra_ni_se_pisa() {
        struct Flaky(std::sync::atomic::AtomicUsize);
        impl Cipher for Flaky {
            fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
                Flip.seal(plain)
            }
            fn open(&self, sealed: &[u8]) -> Option<Vec<u8>> {
                use std::sync::atomic::Ordering::Relaxed;
                if self.0.load(Relaxed) == 0 {
                    return None;
                }
                self.0.fetch_sub(1, Relaxed);
                Flip.open(sealed)
            }
        }
        let d = temp("descifrado");
        let a = key("https://a.example");
        Store::open(&d, Some(Arc::new(Flip))).save(&a, &[Item::str("bueno")]);
        let good = files(&d)[0].clone();
        let original = std::fs::read(&good).unwrap();
        // Ni la cabecera al arrancar; despues, la cabecera al arrancar y al cargar pero no lo demas.
        for left in [0, 2] {
            let mut s = Store::open(&d, Some(Arc::new(Flaky(left.into()))));
            assert!(s.load(&a).is_empty());
            s.save(&a, &[]);
            assert_eq!(std::fs::read(&good).unwrap(), original, "{left}");
        }
        let mut s = Store::open(&d, Some(Arc::new(Flaky(2.into()))));
        s.load(&a);
        s.save(&a, &[Item::str("otro")]);
        assert_eq!((std::fs::read(&good).unwrap(), files(&d).len()), (original, 2));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Con la lista de borrados tomada no se lee nada de lo que habia, y aun asi borrarlo se cumple.
    /// Dos archivos de una clave: vale el ultimo y el otro no se toca.
    #[test]
    fn lo_que_no_se_lee_se_puede_borrar_y_de_dos_vale_el_ultimo() {
        let d = temp("oculto");
        let a = key("https://a.example");
        let mut s = Store::open(&d, None);
        s.save(&a, &[Item::str("vieja")]);
        std::fs::write(d.join("pendientes"), b"sin leer").unwrap();
        let held = hold_all(&d.join("pendientes"));
        let mut s = Store::open(&d, None);
        assert_eq!(s.listing().count(), 0);
        assert!(s.older(0).is_empty() && s.older(i64::MAX).contains(&a), "tambien tienen fecha");
        s.save(&a, &[Item::str("nueva")]);
        assert_eq!(files(&d).len(), 3);
        drop(held);
        let mut s = Store::open(&d, None);
        assert_eq!(s.load(&a), [Item::str("nueva")]);
        assert_eq!(files(&d).len(), 2, "no se borra ninguno: {:?}", files(&d));
        std::fs::write(d.join("pendientes"), b"sin leer").unwrap();
        let held = hold_all(&d.join("pendientes"));
        let mut s = Store::open(&d, None);
        s.clear_hidden(|k| k.1 == "https://otro.example");
        assert_eq!(files(&d).len(), 3);
        s.clear_hidden(|k| *k == a);
        assert_eq!(files(&d), [d.join("pendientes")], "borrar el sitio");
        drop(held);
        let _ = std::fs::remove_dir_all(&d);
    }
}
