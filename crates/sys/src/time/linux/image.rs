//! La base de zonas en un solo bloque: el navegador la monta de la carpeta del sistema y un proceso
//! aislado, que no puede abrirla, la lee del descriptor que hereda.
//!
//! `SLZ1`, el largo de la cabecera, el nombre de la zona del equipo, cuantas entradas y cada una
//! (nombre, posicion y largo); detras, los archivos TZif. La entrada sin nombre es el archivo con
//! el que se da la hora del equipo. Lo que se lee esta acotado y comprobado: un bloque roto deja
//! sin zonas, no tira el proceso.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::Path;

const MAGIC: &[u8; 4] = b"SLZ1";
/// El bloque entero y su cabecera.
const MAX_IMAGE: usize = 16 << 20;
const MAX_HEAD: usize = 256 << 10;
/// Zonas, entradas de carpeta miradas y niveles bajo la raiz.
const MAX_ZONES: usize = 2048;
const MAX_ENTRIES: usize = 8192;
const MAX_DEPTH: usize = 4;
/// Ningun archivo de zona llega ni de lejos.
pub(super) const MAX_ZONE_FILE: u64 = 1 << 20;

/// Si es un nombre de zona: no una ruta que salga de la base ni las variantes con segundos
/// intercalares.
pub(super) fn valid_name(name: &str) -> bool {
    let part = |p: &str| !p.is_empty() && !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_+-.".contains(&b));
    name.len() <= 64 && name.split('/').all(part) && !name.starts_with("right/") && !name.starts_with("posix/")
}

/// Un archivo corriente y no desmedido; abrir otra cosa (una tuberia) podria no volver.
pub(super) fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut data = Vec::new();
    File::open(path).ok()?.take(MAX_ZONE_FILE + 1).read_to_end(&mut data).ok()?;
    (data.len() as u64 <= MAX_ZONE_FILE).then_some(data)
}

#[derive(Default)]
struct Builder {
    entries: BTreeMap<String, (usize, usize)>,
    data: Vec<u8>,
    /// Los alias (enlaces) comparten los bytes: (dispositivo, inodo) -> (posicion, largo).
    seen: HashMap<(u64, u64), (usize, usize)>,
    looked: usize,
}

impl Builder {
    fn add(&mut self, name: String, bytes: &[u8]) -> Option<(usize, usize)> {
        if self.entries.len() >= MAX_ZONES || self.data.len() + bytes.len() > MAX_IMAGE - MAX_HEAD {
            return None;
        }
        let at = (self.data.len(), bytes.len());
        self.data.extend_from_slice(bytes);
        self.entries.insert(name, at);
        Some(at)
    }

    fn walk(&mut self, dir: &Path, prefix: &str, depth: usize) {
        let Ok(read) = std::fs::read_dir(dir) else { return };
        let mut here: Vec<_> = read.flatten().take(MAX_ENTRIES.saturating_sub(self.looked)).collect();
        self.looked += here.len();
        here.sort_by_key(|e| e.file_name());
        for entry in here {
            let Ok(part) = entry.file_name().into_string() else { continue };
            let name = format!("{prefix}{part}");
            if !valid_name(&name) || (depth == 0 && (part == "posix" || part == "right")) {
                continue;
            }
            // Las carpetas enlazadas no se siguen: podrian dar vueltas.
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                if depth < MAX_DEPTH {
                    self.walk(&entry.path(), &format!("{name}/"), depth + 1);
                }
                continue;
            }
            let Ok(meta) = std::fs::metadata(entry.path()) else { continue };
            let key = (meta.dev(), meta.ino());
            if let Some(&at) = self.seen.get(&key) {
                if self.entries.len() < MAX_ZONES {
                    self.entries.insert(name, at);
                }
                continue;
            }
            let Some(bytes) = read_bounded(&entry.path()).filter(|b| b.starts_with(b"TZif")) else { continue };
            if let Some(at) = self.add(name, &bytes) {
                self.seen.insert(key, at);
            }
        }
    }
}

/// El bloque con las zonas de `dir`, el archivo `local` de la hora del equipo y su nombre.
pub(super) fn build(dir: &Path, local: Option<&[u8]>, local_name: &str) -> Vec<u8> {
    let mut b = Builder::default();
    if let Some(local) = local {
        b.add(String::new(), local);
    }
    b.walk(dir, "", 0);
    let name = if valid_name(local_name) { local_name } else { "" };
    let head = 4 + 4 + 1 + name.len() + 4 + b.entries.keys().map(|k| 1 + k.len() + 8).sum::<usize>();
    let mut out = Vec::with_capacity(head + b.data.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(head as u32).to_le_bytes());
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&(b.entries.len() as u32).to_le_bytes());
    for (name, (at, len)) in &b.entries {
        out.push(name.len() as u8);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&((head + at) as u32).to_le_bytes());
        out.extend_from_slice(&(*len as u32).to_le_bytes());
    }
    out.extend_from_slice(&b.data);
    out
}

/// Un bloque abierto. Solo se guarda el indice: cada zona se lee cuando se pide.
pub(in crate::time) struct Image {
    file: File,
    pub(super) local_name: String,
    entries: BTreeMap<String, (u32, u32)>,
}

fn take<'a>(data: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    let (head, tail) = data.split_at_checked(n)?;
    *data = tail;
    Some(head)
}

fn number(data: &mut &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(take(data, 4)?.try_into().ok()?))
}

fn text(data: &mut &[u8]) -> Option<String> {
    let len = take(data, 1)?[0];
    String::from_utf8(take(data, len.into())?.to_vec()).ok()
}

impl Image {
    /// `None` si no es un bloque entero y coherente.
    pub(super) fn open(mut file: File) -> Option<Image> {
        // El tamano, con `lseek`: `fstat` de la biblioteca de C no pasa el filtro.
        let size = usize::try_from(file.seek(SeekFrom::End(0)).ok()?).ok().filter(|&s| s <= MAX_IMAGE)?;
        let mut start = [0u8; 8];
        file.read_exact_at(&mut start, 0).ok()?;
        if &start[..4] != MAGIC {
            return None;
        }
        let head = u32::from_le_bytes([start[4], start[5], start[6], start[7]]) as usize;
        if head < 8 || head > MAX_HEAD.min(size) {
            return None;
        }
        let mut index = vec![0u8; head - 8];
        file.read_exact_at(&mut index, 8).ok()?;
        let mut rest = &index[..];
        let local_name = text(&mut rest)?;
        let count = number(&mut rest)? as usize;
        if count > MAX_ZONES {
            return None;
        }
        let mut entries = BTreeMap::new();
        for _ in 0..count {
            let name = text(&mut rest)?;
            let (at, len) = (number(&mut rest)?, number(&mut rest)?);
            if u64::from(len) > MAX_ZONE_FILE || at as usize > size || len as usize > size - at as usize {
                return None;
            }
            entries.insert(name, (at, len));
        }
        Some(Image { file, local_name, entries })
    }

    #[cfg(test)]
    pub(in crate::time) fn names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Si tiene la zona `name`.
    pub(super) fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// El archivo de la zona `name` (vacio: el de la hora del equipo).
    pub(super) fn read(&self, name: &str) -> Option<Vec<u8>> {
        let &(at, len) = self.entries.get(name)?;
        let mut data = vec![0u8; len as usize];
        self.file.read_exact_at(&mut data, at.into()).ok()?;
        Some(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn open(bytes: &[u8]) -> Option<Image> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("sillar-zonas-{}-{n}", std::process::id()));
        let mut file = File::options().read(true).write(true).create_new(true).open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        file.write_all(bytes).unwrap();
        Image::open(file)
    }

    /// Una carpeta con dos zonas, un alias, lo que no es una zona y un bucle.
    #[test]
    fn a_folder_becomes_a_block() {
        let dir = std::env::temp_dir().join(format!("sillar-zonas-carpeta-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Europa")).unwrap();
        std::fs::create_dir_all(dir.join("right")).unwrap();
        std::fs::write(dir.join("Europa/Uno"), b"TZif-uno").unwrap();
        std::fs::write(dir.join("right/Uno"), b"TZif-no").unwrap();
        std::fs::write(dir.join("zonas.tab"), b"no es una zona").unwrap();
        std::fs::write(dir.join("Grande"), [b"TZif".to_vec(), vec![0; MAX_ZONE_FILE as usize]].concat()).unwrap();
        std::os::unix::fs::symlink("Europa/Uno", dir.join("Alias")).unwrap();
        std::os::unix::fs::symlink(".", dir.join("Europa/vuelta")).unwrap();
        let block = build(&dir, Some(b"TZif-local"), "Europa/Uno");
        let image = open(&block).unwrap();
        assert_eq!(image.local_name, "Europa/Uno");
        assert_eq!(image.entries.keys().collect::<Vec<_>>(), ["", "Alias", "Europa/Uno"]);
        assert_eq!(image.read("").unwrap(), b"TZif-local");
        assert_eq!(image.read("Alias").unwrap(), b"TZif-uno");
        assert_eq!(image.entries["Alias"], image.entries["Europa/Uno"]);
        assert!(image.read("zonas.tab").is_none() && !image.has("right/Uno"));
        std::fs::remove_dir_all(&dir).unwrap();
        // Sin carpeta ni zona del equipo, un bloque vacio y valido.
        let empty = open(&build(Path::new("/no/existe"), None, "../x")).unwrap();
        assert!(empty.local_name.is_empty() && empty.entries.is_empty());
    }

    /// Roto de cualquier forma, ni cae ni lee fuera.
    #[test]
    fn a_broken_block_is_refused_or_harmless() {
        let dir = std::env::temp_dir().join(format!("sillar-zonas-rotas-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["A", "B"] {
            std::fs::write(dir.join(name), b"TZif-cualquiera").unwrap();
        }
        let good = build(&dir, Some(b"TZif-local"), "A");
        std::fs::remove_dir_all(&dir).unwrap();
        let use_all = |bytes: &[u8]| {
            if let Some(image) = open(bytes) {
                for name in image.entries.keys() {
                    let _ = image.read(name).map(|d| super::super::tzif::parse(&d).map(|z| z.at(0)));
                }
            }
        };
        for cut in 0..good.len() {
            use_all(&good[..cut]);
        }
        for at in 0..good.len() {
            for value in [0, 1, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[at] = value;
                use_all(&bad);
            }
        }
        assert!(open(b"").is_none() && open(b"SLZ1\xff\xff\xff\xff").is_none() && open(b"SLZ2\x08\0\0\0").is_none());
    }
}
