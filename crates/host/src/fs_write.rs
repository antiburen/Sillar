//! Lo que una pagina cambia en lo que el usuario abrio para escribir. Todo pasa por un hilo, en el
//! orden en que se pidio. Un archivo se escribe en un temporal a su lado, marcado como venido de
//! internet, que lo sustituye al cerrar el escritor; lo que quede de un cierre inesperado se borra
//! al arrancar.

use rsm_fsaccess::{Places, Refusal, WalkError};
use rsm_protocol::{DocumentId, FsAnswer, FsError, PageId};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

/// Lo que puede medir un archivo escrito.
const MAX_FILE: u64 = 2 << 30;
/// Sitio que se deja libre en el disco.
const FREE_KEPT: u64 = 1 << 30;
/// Escritores abiertos de un documento.
const MAX_WRITERS: usize = 16;

/// El documento para el que se escribe.
pub(crate) type Owner = (PageId, DocumentId);
pub(crate) type Answer = Result<FsAnswer, FsError>;
type Job = Box<dyn FnOnce(&mut Desk) + Send>;

/// Algo por debajo de lo abierto: la ruta elegida y los nombres desde ella. Un archivo elegido
/// suelto no lleva nombres: el suyo lo eligio el usuario y no se le piden las reglas de los que
/// nombra una pagina.
pub(crate) struct Where {
    pub root: Arc<PathBuf>,
    pub path: Vec<String>,
}

pub(crate) fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

impl Where {
    pub(crate) fn resolve(&self, places: &Places, directory: bool) -> Result<PathBuf, WalkError> {
        places.resolve(&self.root, &self.path, directory)
    }
}

pub(crate) fn walk_error(e: WalkError) -> FsError {
    match e {
        WalkError::NotFound => FsError::NotFound,
        WalkError::TypeMismatch => FsError::TypeMismatch,
        WalkError::Refused => FsError::NotAllowed,
        WalkError::Name => FsError::Name,
        WalkError::NotReadable => FsError::NotReadable,
        WalkError::NotEmpty => FsError::InvalidModification,
    }
}

/// El disco no quiso: un archivo de solo lectura o abierto por otro, o sin permiso.
fn disk(_: std::io::Error) -> FsError {
    FsError::NoModification
}

/// Si caben `growth` bytes mas en el disco de `dir`.
fn room(dir: &Path, growth: u64) -> Result<(), FsError> {
    if growth == 0 {
        return Ok(());
    }
    let (free, _) = rsm_sys::system::disk_space(dir).map_err(disk)?;
    if free.saturating_sub(FREE_KEPT) >= growth { Ok(()) } else { Err(FsError::Quota) }
}

/// El nombre de los temporales propios. Empieza por `~`: ninguna pagina lo ve ni lo nombra.
fn own_temp(name: &str) -> bool {
    let hex = name.strip_prefix("~rsm-").and_then(|n| n.strip_suffix(".tmp"));
    hex.is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Un archivo a medio escribir. Al soltarlo sin cerrar no queda nada.
struct Temp {
    path: PathBuf,
    /// La nota de que existe, para borrarlo si el navegador no llega a hacerlo.
    note: Option<PathBuf>,
    file: Option<File>,
}

impl Drop for Temp {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = std::fs::remove_file(&self.path);
        if let Some(note) = &self.note {
            let _ = std::fs::remove_file(note);
        }
    }
}

impl Temp {
    /// Uno vacio junto a `target`, marcado como venido de internet.
    fn beside(target: &Path, journal: Option<&Path>) -> Result<Temp, FsError> {
        let dir = target.parent().ok_or(FsError::NotFound)?;
        let random = rsm_sys::crypto::random_u64().map_err(|_| FsError::NoModification)?;
        let name = format!("~rsm-{random:016x}.tmp");
        let path = dir.join(&name);
        let note = journal.and_then(|j| {
            let _ = std::fs::create_dir_all(j);
            let note = j.join(&name);
            std::fs::write(&note, path.to_str()?).ok().map(|()| note)
        });
        let file = OpenOptions::new().write(true).create_new(true).open(&path);
        let temp = Temp { note, file: Some(file.map_err(disk)?), path };
        // Un disco sin flujos con nombre no la admite.
        let _ = rsm_profile::downloads::mark_of_the_web(&temp.path);
        Ok(temp)
    }

    fn file(&mut self) -> Result<&mut File, FsError> {
        self.file.as_mut().ok_or(FsError::InvalidState)
    }

    /// Pone el temporal en el sitio de `target`, que conserva sus permisos si ya existe.
    fn put(mut self, target: &Path) -> Result<(), FsError> {
        self.file()?.sync_data().map_err(disk)?;
        drop(self.file.take());
        let done = match std::fs::symlink_metadata(target) {
            Ok(_) => rsm_sys::system::replace_file(&self.path, target),
            Err(_) => std::fs::rename(&self.path, target),
        };
        done.map_err(disk)
    }
}

/// Un escritor abierto.
struct Open {
    owner: Owner,
    target: PathBuf,
    size: u64,
    temp: Temp,
}

/// Lo que tiene el hilo.
pub(crate) struct Desk {
    journal: Option<PathBuf>,
    open: HashMap<u64, Open>,
    last: u64,
}

impl Desk {
    /// Borra los temporales que dejo otra ejecucion: solo archivos anotados y con nombre propio.
    pub(crate) fn clean(&mut self) {
        let Some(journal) = &self.journal else { return };
        let Ok(notes) = std::fs::read_dir(journal) else { return };
        for note in notes.flatten() {
            let name = note.file_name().to_string_lossy().into_owned();
            if !own_temp(&name) || self.open.values().any(|o| o.temp.note.as_deref() == Some(&note.path())) {
                continue;
            }
            let mut path = String::new();
            let read = File::open(note.path()).and_then(|f| f.take(1 << 16).read_to_string(&mut path));
            let path = Path::new(&path);
            if read.is_ok() && name_of(path) == name && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
                let _ = std::fs::remove_file(path);
            }
            let _ = std::fs::remove_file(note.path());
        }
    }

    /// Fuera los escritores de los documentos que ya no estan.
    pub(crate) fn drop_owner(&mut self, gone: Owner) {
        self.open.retain(|_, o| o.owner != gone);
    }

    /// Un escritor de `at`, con lo que tiene si `keep`.
    pub(crate) fn writer(&mut self, places: &Places, owner: Owner, at: &Where, keep: bool) -> Answer {
        if self.open.values().filter(|o| o.owner == owner).count() >= MAX_WRITERS {
            return Err(FsError::Quota);
        }
        let target = at.resolve(places, false).map_err(walk_error)?;
        places.writable(&target, false).map_err(|_| FsError::NotAllowed)?;
        let mut temp = Temp::beside(&target, self.journal.as_deref())?;
        let mut size = 0;
        if keep {
            let mut old = File::open(&target).map_err(disk)?;
            let len = old.metadata().map_err(disk)?.len();
            if len > MAX_FILE {
                return Err(FsError::Quota);
            }
            room(target.parent().unwrap_or(&target), len)?;
            size = std::io::copy(&mut (&mut old).take(len), temp.file()?).map_err(disk)?;
        }
        self.last += 1;
        self.open.insert(self.last, Open { owner, target, size, temp });
        Ok(FsAnswer::Writer { writer: self.last, size })
    }

    fn writer_of(&mut self, owner: Owner, writer: u64) -> Result<&mut Open, FsError> {
        self.open.get_mut(&writer).filter(|o| o.owner == owner).ok_or(FsError::InvalidState)
    }

    pub(crate) fn write(&mut self, owner: Owner, writer: u64, offset: u64, data: &[u8]) -> Answer {
        let open = self.writer_of(owner, writer)?;
        let end = offset.checked_add(data.len() as u64).filter(|&end| end <= MAX_FILE).ok_or(FsError::Quota)?;
        room(open.target.parent().unwrap_or(&open.target), end.saturating_sub(open.size))?;
        let file = open.temp.file()?;
        file.seek(SeekFrom::Start(offset)).and_then(|_| file.write_all(data)).map_err(disk)?;
        open.size = open.size.max(end);
        Ok(FsAnswer::Found {})
    }

    pub(crate) fn truncate(&mut self, owner: Owner, writer: u64, size: u64) -> Answer {
        let open = self.writer_of(owner, writer)?;
        if size > MAX_FILE {
            return Err(FsError::Quota);
        }
        room(open.target.parent().unwrap_or(&open.target), size.saturating_sub(open.size))?;
        open.temp.file()?.set_len(size).map_err(disk)?;
        open.size = size;
        Ok(FsAnswer::Found {})
    }

    /// Sustituye el archivo por lo escrito, si sigue donde estaba y se puede.
    pub(crate) fn commit(&mut self, places: &Places, owner: Owner, writer: u64) -> Answer {
        self.writer_of(owner, writer)?;
        let Some(open) = self.open.remove(&writer) else { return Err(FsError::InvalidState) };
        let dir = open.target.parent().ok_or(FsError::InvalidState)?;
        // Otra vez: entre abrirlo y cerrarlo pueden haber puesto un enlace en el camino.
        let now = places.child(dir, &name_of(&open.target), false).map_err(walk_error)?;
        if now != open.target {
            return Err(FsError::InvalidState);
        }
        open.temp.put(&now)?;
        Ok(FsAnswer::Found {})
    }

    pub(crate) fn discard(&mut self, owner: Owner, writer: u64) -> Answer {
        self.writer_of(owner, writer)?;
        self.open.remove(&writer);
        Ok(FsAnswer::Found {})
    }

    /// `name` en la carpeta `at`, creandolo vacio si no esta.
    pub(crate) fn create(&mut self, places: &Places, at: &Where, name: &str, directory: bool) -> Answer {
        let dir = at.resolve(places, true).map_err(walk_error)?;
        let target = places.child(&dir, name, directory).map_err(walk_error)?;
        if std::fs::symlink_metadata(&target).is_err() {
            if directory {
                std::fs::create_dir(&target).map_err(disk)?;
            } else {
                Temp::beside(&target, self.journal.as_deref())?.put(&target)?;
            }
        }
        Ok(FsAnswer::Found {})
    }

    pub(crate) fn remove(&mut self, places: &Places, at: &Where, name: &str, recursive: bool) -> Answer {
        let dir = at.resolve(places, true).map_err(walk_error)?;
        if !rsm_fsaccess::valid_name(name) {
            return Err(FsError::Name);
        }
        let meta = std::fs::symlink_metadata(dir.join(name)).map_err(|_| FsError::NotFound)?;
        let target = places.child(&dir, name, meta.is_dir()).map_err(walk_error)?;
        places.removable(&target, recursive).map_err(walk_error)?;
        let done = match (meta.is_dir(), recursive) {
            (true, true) => std::fs::remove_dir_all(&target),
            (true, false) => std::fs::remove_dir(&target),
            (false, _) => std::fs::remove_file(&target),
        };
        done.map_err(disk)?;
        Ok(FsAnswer::Found {})
    }

    /// Lo elegido para guardar: queda creado y vacio. Como Chrome, lo que hubiera no se le da a
    /// la pagina: el usuario eligio sustituirlo.
    pub(crate) fn save(&mut self, places: &Places, chosen: &Path) -> Result<PathBuf, Refusal> {
        let target = places.pick_save(chosen)?;
        Temp::beside(&target, self.journal.as_deref()).and_then(|t| t.put(&target)).map_err(|_| Refusal::NotFound)?;
        Ok(target)
    }
}

/// El hilo que escribe.
#[derive(Default)]
pub(crate) struct Writer(Option<Sender<Job>>);

impl Writer {
    /// `job` en el hilo, detras de lo ya pedido; `false` si el sistema no lo da.
    pub(crate) fn run(&mut self, journal: Option<&Path>, job: impl FnOnce(&mut Desk) + Send + 'static) -> bool {
        if self.0.is_none() {
            let (send, jobs) = channel::<Job>();
            let mut desk = Desk { journal: journal.map(Path::to_path_buf), open: HashMap::new(), last: 0 };
            let thread = std::thread::Builder::new().name("rsm-fs-write".into());
            let spawned = thread.spawn(move || {
                for job in jobs {
                    job(&mut desk);
                }
            });
            self.0 = spawned.ok().map(|_| send);
        }
        self.0.as_ref().is_some_and(|s| s.send(Box::new(job)).is_ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_previous_run_left_is_removed_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("rsm-fs-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("journal")).unwrap();
        let (left, other) = (dir.join("~rsm-0123456789abcdef.tmp"), dir.join("keep.txt"));
        std::fs::write(&left, "x").unwrap();
        std::fs::write(&other, "x").unwrap();
        let note = |name: &str, path: &Path| std::fs::write(dir.join("journal").join(name), path.to_str().unwrap()).unwrap();
        note("~rsm-0123456789abcdef.tmp", &left);
        // Una nota que no nombra un temporal propio no borra nada.
        note("~rsm-fedcba9876543210.tmp", &other);
        let mut desk = Desk { journal: Some(dir.join("journal")), open: HashMap::new(), last: 0 };
        desk.clean();
        assert!(!left.exists() && other.exists());
        assert_eq!(std::fs::read_dir(dir.join("journal")).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
