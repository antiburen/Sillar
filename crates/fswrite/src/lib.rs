//! Lo que una pagina cambia en lo que el usuario abrio para escribir. Todo pasa por un hilo, en el
//! orden en que se pidio; las copias de lo que ya habia van por trozos, entre los que se atiende
//! lo demas. Un archivo se escribe en un temporal a su lado, marcado como venido de internet, que
//! lo sustituye al cerrar el escritor; lo que quede de un cierre inesperado se borra al arrancar.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_fsaccess::{Places, Refusal, WalkError};
use sillar_protocol::{DocumentId, FsAnswer, FsError, PageId};
use sillar_sys::links::{Pinned, pin};
use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

/// Escritores abiertos de un documento.
const MAX_WRITERS: usize = 16;
/// Lo que se copia de una vez de lo que ya habia.
const COPY_CHUNK: usize = 4 << 20;
/// Encargos que se atienden entre dos trozos de copia, como mucho.
const JOBS_PER_CHUNK: usize = 64;

/// Los topes de lo escrito.
#[derive(Clone, Copy)]
pub struct Caps {
    /// Lo que puede medir un archivo.
    file: u64,
    /// Sitio que se deja libre en el disco.
    free: u64,
}

impl Default for Caps {
    fn default() -> Caps {
        Caps { file: 2 << 30, free: 1 << 30 }
    }
}

/// El documento para el que se escribe.
pub type Owner = (PageId, DocumentId);
pub type Answer = Result<FsAnswer, FsError>;
/// Por donde contesta lo que no termina en el momento.
pub type Reply = Box<dyn FnOnce(Answer) + Send>;
type Job = Box<dyn FnOnce(&mut Desk) + Send>;

/// Algo por debajo de lo abierto: la ruta elegida y los nombres desde ella. Un archivo elegido
/// suelto no lleva nombres: el suyo lo eligio el usuario y no se le piden las reglas de los que
/// nombra una pagina.
pub struct Where {
    pub root: Arc<PathBuf>,
    pub path: Vec<String>,
}

pub fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

impl Where {
    pub fn resolve(&self, places: &Places, directory: bool) -> Result<PathBuf, WalkError> {
        places.resolve(&self.root, &self.path, directory)
    }
}

pub fn walk_error(e: WalkError) -> FsError {
    match e {
        WalkError::NotFound => FsError::NotFound,
        WalkError::TypeMismatch => FsError::TypeMismatch,
        WalkError::Refused => FsError::NotAllowed,
        WalkError::Name => FsError::Name,
        WalkError::NotReadable => FsError::NotReadable,
        WalkError::NotEmpty => FsError::InvalidModification,
    }
}

/// El disco no quiso: lleno, un archivo de solo lectura o abierto por otro, o sin permiso.
fn disk(e: std::io::Error) -> FsError {
    if e.kind() == std::io::ErrorKind::StorageFull { FsError::Quota } else { FsError::NoModification }
}

/// Si caben `growth` bytes mas en el disco de `dir`.
fn room(caps: Caps, dir: &Path, growth: u64) -> Result<(), FsError> {
    if growth == 0 {
        return Ok(());
    }
    let (free, _) = sillar_sys::system::disk_space(dir).map_err(disk)?;
    if free.saturating_sub(caps.free) >= growth { Ok(()) } else { Err(FsError::Quota) }
}

/// El nombre de los temporales propios. Empieza por `~`: ninguna pagina lo ve ni lo nombra.
fn own_temp(name: &str) -> bool {
    let hex = name.strip_prefix("~sillar-").and_then(|n| n.strip_suffix(".tmp"));
    hex.is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Lo que se va a crear o borrar sigue por debajo de lo abierto: la carpeta puede haber pasado a
/// ser un enlace despues de resolverla.
fn below(target: &Path, at: &Where) -> Result<(), FsError> {
    if sillar_fsaccess::inside(target, &at.root) { Ok(()) } else { Err(FsError::NotAllowed) }
}

/// La ruta, con su carpeta ya sin enlaces puestos despues de comprobarla (donde el sistema sabe).
fn pinned(path: &Path) -> Result<Pinned, FsError> {
    pin(path).map_err(disk)
}

/// Un archivo a medio escribir. Al soltarlo sin cerrar no queda nada.
pub struct Temp {
    path: PathBuf,
    /// La nota de que existe, para borrarlo si el navegador no llega a hacerlo.
    note: Option<PathBuf>,
    file: Option<File>,
}

impl Drop for Temp {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = pin(&self.path).and_then(std::fs::remove_file);
        if let Some(note) = &self.note {
            let _ = std::fs::remove_file(note);
        }
    }
}

impl Temp {
    /// Uno vacio junto a `target`, marcado como venido de internet.
    pub fn beside(target: &Path, journal: Option<&Path>) -> Result<Temp, FsError> {
        let dir = target.parent().ok_or(FsError::NotFound)?;
        let random = sillar_sys::random::u64().map_err(|_| FsError::NoModification)?;
        let name = format!("~sillar-{random:016x}.tmp");
        let path = dir.join(&name);
        let note = journal.and_then(|j| {
            let _ = sillar_sys::system::create_private_dir_all(j);
            let text = path.to_str()?;
            let note = j.join(&name);
            let mut new = OpenOptions::new();
            let file = sillar_sys::system::private(new.write(true).create(true).truncate(true)).open(&note);
            file.and_then(|mut f| f.write_all(text.as_bytes())).ok().map(|()| note)
        });
        let mut new = OpenOptions::new();
        new.write(true).create_new(true);
        // Lo que sustituye a uno que ya esta puede llevar su contenido: hasta que tome sus
        // permisos, solo para el usuario.
        if std::fs::symlink_metadata(target).is_ok() {
            sillar_sys::system::private(&mut new);
        }
        let at = pinned(&path)?;
        let file = new.open(&at).map_err(disk)?;
        if let Err(moved) = at.holds(&file) {
            // Vacio y con un nombre que nadie mas tiene: se quita de donde haya ido.
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(disk(moved));
        }
        let temp = Temp { note, file: Some(file), path };
        // Un disco sin flujos con nombre no la admite, ni un sistema sin la marca.
        let _ = sillar_sys::system::mark_from_internet(at.as_ref());
        Ok(temp)
    }

    pub fn file(&mut self) -> Result<&mut File, FsError> {
        self.file.as_mut().ok_or(FsError::InvalidState)
    }

    /// Pone el temporal en el sitio de `target`, que conserva sus permisos si ya existe.
    pub fn put(self, target: &Path) -> Result<(), FsError> {
        self.put_with(target, sillar_sys::system::replace_file)
    }

    /// `put` sustituyendo con `replace`, que puede fallar a medias: `ReplaceFileW` sin copia de
    /// seguridad puede dejar el original quitado y el temporal aun con su nombre. Lo que no se
    /// hace nunca es borrar la unica copia que queda.
    fn put_with(mut self, target: &Path, replace: impl FnOnce(&Path, &Path) -> std::io::Result<()>) -> Result<(), FsError> {
        self.file()?.sync_data().map_err(disk)?;
        drop(self.file.take());
        // Desde aqui el arranque no lo borra: si el navegador muere a medio sustituir, puede
        // ser lo unico que quede.
        if let Some(note) = self.note.take() {
            let _ = std::fs::remove_file(note);
        }
        let (from, to) = (pinned(&self.path)?, pinned(target)?);
        if std::fs::symlink_metadata(&to).is_err() {
            return std::fs::rename(&from, &to).map_err(disk);
        }
        let Err(failed) = replace(from.as_ref(), to.as_ref()) else { return Ok(()) };
        if std::fs::symlink_metadata(&to).is_ok_and(|m| m.is_file()) {
            return Err(disk(failed));
        }
        // El original ya no esta: el temporal ocupa su sitio, o se queda donde esta.
        std::fs::rename(&from, &to).map_err(|e| {
            // Sin ruta, soltarlo no borra nada.
            self.path = PathBuf::new();
            disk(e)
        })
    }
}

/// Un escritor abierto.
struct Open {
    owner: Owner,
    target: PathBuf,
    size: u64,
    temp: Temp,
}

/// Un escritor al que aun se le copia lo que habia (`keepExistingData`).
struct Copying {
    open: Open,
    source: File,
    left: u64,
    done: Reply,
}

/// Lo que tiene el hilo.
pub struct Desk {
    journal: Option<PathBuf>,
    open: HashMap<u64, Open>,
    /// Las copias a medias, por turno.
    copying: VecDeque<Copying>,
    last: u64,
    caps: Caps,
    buffer: Vec<u8>,
}

impl Desk {
    fn new(journal: Option<PathBuf>) -> Desk {
        Desk { journal, open: HashMap::new(), copying: VecDeque::new(), last: 0, caps: Caps::default(), buffer: Vec::new() }
    }

    /// Donde anotar un temporal. Lo de una ventana de incognito no se anota: la nota dejaria en
    /// el perfil la ruta de lo que se estaba escribiendo.
    fn notes(&self, private: bool) -> Option<&Path> {
        self.journal.as_deref().filter(|_| !private)
    }

    /// Borra los temporales que dejo otra ejecucion: solo archivos anotados y con nombre propio.
    pub fn clean(&mut self) {
        let Some(journal) = &self.journal else { return };
        let Ok(notes) = std::fs::read_dir(journal) else { return };
        let mine = |at: &Path| self.open.values().chain(self.copying.iter().map(|c| &c.open)).any(|o| o.temp.note.as_deref() == Some(at));
        for note in notes.flatten() {
            let name = note.file_name().to_string_lossy().into_owned();
            if !own_temp(&name) || mine(&note.path()) {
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
    pub fn drop_owner(&mut self, gone: Owner) {
        self.open.retain(|_, o| o.owner != gone);
        let (dropped, kept): (VecDeque<_>, _) = std::mem::take(&mut self.copying).into_iter().partition(|c| c.open.owner == gone);
        self.copying = kept;
        // Cada encargo se contesta: cuenta como pendiente de su renderer hasta entonces.
        for c in dropped {
            (c.done)(Err(FsError::Abort));
        }
    }

    /// Un escritor de `at`, con lo que tiene si `keep`: entonces `done` llega al acabar la copia.
    pub fn writer(&mut self, places: &Places, owner: Owner, at: &Where, keep: bool, private: bool, done: Reply) {
        match self.begin(places, owner, at, keep, private) {
            Ok((open, Some((source, left)))) if left > 0 => self.copying.push_back(Copying { open, source, left, done }),
            Ok((open, _)) => done(Ok(self.opened(open))),
            Err(why) => done(Err(why)),
        }
    }

    /// El temporal de un escritor nuevo y lo que hay que copiarle.
    fn begin(&mut self, places: &Places, owner: Owner, at: &Where, keep: bool, private: bool) -> Result<(Open, Option<(File, u64)>), FsError> {
        let writers = self.open.values().chain(self.copying.iter().map(|c| &c.open));
        if writers.filter(|o| o.owner == owner).count() >= MAX_WRITERS {
            return Err(FsError::Quota);
        }
        let target = at.resolve(places, false).map_err(walk_error)?;
        places.writable(&target, false).map_err(|_| FsError::NotAllowed)?;
        let temp = Temp::beside(&target, self.notes(private))?;
        let mut copy = None;
        if keep {
            let old = sillar_sys::links::open_resolved(&target).map_err(disk)?;
            let len = old.metadata().map_err(disk)?.len();
            if len > self.caps.file {
                return Err(FsError::Quota);
            }
            room(self.caps, target.parent().unwrap_or(&target), len)?;
            copy = Some((old, len));
        }
        Ok((Open { owner, target, size: 0, temp }, copy))
    }

    fn opened(&mut self, open: Open) -> FsAnswer {
        self.last += 1;
        let size = open.size;
        self.open.insert(self.last, open);
        FsAnswer::Writer { writer: self.last, size }
    }

    /// Un trozo de la copia a la que le toca.
    fn copy_step(&mut self) {
        let Some(mut c) = self.copying.pop_front() else { return };
        self.buffer.resize(COPY_CHUNK, 0);
        let want = c.left.min(COPY_CHUNK as u64) as usize;
        let buffer = &mut self.buffer[..want];
        let moved = c.source.read(buffer).map_err(disk).and_then(|n| {
            c.open.temp.file()?.write_all(&buffer[..n]).map_err(disk)?;
            Ok(n as u64)
        });
        match moved {
            Ok(n) => {
                c.open.size += n;
                c.left -= n;
                // Sin nada que leer, el original ha menguado: queda lo que habia.
                if n == 0 || c.left == 0 {
                    let answer = self.opened(c.open);
                    (c.done)(Ok(answer));
                } else {
                    self.copying.push_back(c);
                }
            }
            Err(why) => (c.done)(Err(why)),
        }
        if self.copying.is_empty() {
            self.buffer = Vec::new();
        }
    }

    fn writer_of(&mut self, owner: Owner, writer: u64) -> Result<&mut Open, FsError> {
        self.open.get_mut(&writer).filter(|o| o.owner == owner).ok_or(FsError::InvalidState)
    }

    pub fn write(&mut self, owner: Owner, writer: u64, offset: u64, data: &[u8]) -> Answer {
        let caps = self.caps;
        let open = self.writer_of(owner, writer)?;
        let end = offset.checked_add(data.len() as u64).filter(|&end| end <= caps.file).ok_or(FsError::Quota)?;
        room(caps, open.target.parent().unwrap_or(&open.target), end.saturating_sub(open.size))?;
        let file = open.temp.file()?;
        file.seek(SeekFrom::Start(offset)).and_then(|_| file.write_all(data)).map_err(disk)?;
        open.size = open.size.max(end);
        Ok(FsAnswer::Found {})
    }

    pub fn truncate(&mut self, owner: Owner, writer: u64, size: u64) -> Answer {
        let caps = self.caps;
        let open = self.writer_of(owner, writer)?;
        if size > caps.file {
            return Err(FsError::Quota);
        }
        room(caps, open.target.parent().unwrap_or(&open.target), size.saturating_sub(open.size))?;
        open.temp.file()?.set_len(size).map_err(disk)?;
        open.size = size;
        Ok(FsAnswer::Found {})
    }

    /// Sustituye el archivo por lo escrito, si sigue donde estaba y se puede.
    pub fn commit(&mut self, places: &Places, owner: Owner, writer: u64) -> Answer {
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

    pub fn discard(&mut self, owner: Owner, writer: u64) -> Answer {
        self.writer_of(owner, writer)?;
        self.open.remove(&writer);
        Ok(FsAnswer::Found {})
    }

    /// `name` en la carpeta `at`, creandolo vacio si no esta.
    pub fn create(&mut self, places: &Places, at: &Where, name: &str, directory: bool, private: bool) -> Answer {
        let dir = at.resolve(places, true).map_err(walk_error)?;
        let target = places.child(&dir, name, directory).map_err(walk_error)?;
        below(&target, at)?;
        if std::fs::symlink_metadata(&target).is_err() {
            if directory {
                std::fs::create_dir(pinned(&target)?).map_err(disk)?;
            } else {
                Temp::beside(&target, self.notes(private))?.put(&target)?;
            }
        }
        Ok(FsAnswer::Found {})
    }

    pub fn remove(&mut self, places: &Places, at: &Where, name: &str, recursive: bool) -> Answer {
        let dir = at.resolve(places, true).map_err(walk_error)?;
        if !sillar_fsaccess::valid_name(name) {
            return Err(FsError::Name);
        }
        let meta = std::fs::symlink_metadata(dir.join(name)).map_err(|_| FsError::NotFound)?;
        let target = places.child(&dir, name, meta.is_dir()).map_err(walk_error)?;
        below(&target, at)?;
        places.removable(&target, recursive).map_err(walk_error)?;
        let at = pinned(&target)?;
        let done = match (meta.is_dir(), recursive) {
            (true, true) => std::fs::remove_dir_all(&at),
            (true, false) => std::fs::remove_dir(&at),
            (false, _) => std::fs::remove_file(&at),
        };
        done.map_err(disk)?;
        Ok(FsAnswer::Found {})
    }

    /// Lo elegido para guardar: queda creado y vacio. Como Chrome, lo que hubiera no se le da a
    /// la pagina: el usuario eligio sustituirlo.
    pub fn save(&mut self, places: &Places, chosen: &Path, private: bool) -> Result<PathBuf, Refusal> {
        let target = places.pick_save(chosen)?;
        Temp::beside(&target, self.notes(private)).and_then(|t| t.put(&target)).map_err(|_| Refusal::NotFound)?;
        Ok(target)
    }
}

/// El hilo que escribe.
#[derive(Default)]
pub struct Writer(Option<Sender<Job>>);

impl Writer {
    /// `job` en el hilo, detras de lo ya pedido; `false` si el sistema no lo da.
    pub fn run(&mut self, journal: Option<&Path>, job: impl FnOnce(&mut Desk) + Send + 'static) -> bool {
        if self.0.is_none() {
            let (send, jobs) = channel::<Job>();
            let mut desk = Desk::new(journal.map(Path::to_path_buf));
            let thread = std::thread::Builder::new().name("sillar-fs-write".into());
            let spawned = thread.spawn(move || {
                loop {
                    if desk.copying.is_empty() {
                        let Ok(job) = jobs.recv() else { break };
                        job(&mut desk);
                    }
                    // Lo pedido mientras tanto va antes que el siguiente trozo, hasta un tope.
                    for job in jobs.try_iter().take(JOBS_PER_CHUNK) {
                        job(&mut desk);
                    }
                    desk.copy_step();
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
    use std::sync::mpsc::Receiver;

    #[test]
    fn what_a_previous_run_left_is_removed_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("sillar-fs-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("journal")).unwrap();
        let (left, other) = (dir.join("~sillar-0123456789abcdef.tmp"), dir.join("keep.txt"));
        std::fs::write(&left, "x").unwrap();
        std::fs::write(&other, "x").unwrap();
        let note = |name: &str, path: &Path| std::fs::write(dir.join("journal").join(name), path.to_str().unwrap()).unwrap();
        note("~sillar-0123456789abcdef.tmp", &left);
        // Una nota que no nombra un temporal propio no borra nada.
        note("~sillar-fedcba9876543210.tmp", &other);
        let mut desk = Desk::new(Some(dir.join("journal")));
        desk.clean();
        assert!(!left.exists() && other.exists());
        assert_eq!(std::fs::read_dir(dir.join("journal")).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    const OWNER: Owner = (1, 1);

    /// Una carpeta elegida con un diario al lado y el perfil de un usuario inventado.
    struct Scene {
        dir: PathBuf,
        root: Arc<PathBuf>,
        places: Places,
        desk: Desk,
    }

    impl Scene {
        fn new(name: &str) -> Scene {
            let dir = std::env::temp_dir().join(format!("sillar-fs-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("carpeta")).unwrap();
            let user = dir.join("usuario");
            let places = Places::from_env(|v| (v == "USERPROFILE").then(|| user.clone().into()), &[], &[]);
            let root = Arc::new(places.pick(&dir.join("carpeta"), true).unwrap());
            let desk = Desk::new(Some(dir.join("journal")));
            Scene { dir, root, places, desk }
        }

        fn file(&self, name: &str, content: &[u8]) -> PathBuf {
            let path = self.root.join(name);
            std::fs::write(&path, content).unwrap();
            path
        }

        fn ask(&mut self, owner: Owner, name: &str, keep: bool) -> Receiver<Answer> {
            let at = Where { root: self.root.clone(), path: vec![name.into()] };
            let (send, answer) = channel();
            self.desk.writer(&self.places, owner, &at, keep, false, Box::new(move |a| send.send(a).unwrap()));
            answer
        }

        /// El numero del escritor que se da en el momento, o por que no.
        fn writer(&mut self, owner: Owner, name: &str, keep: bool) -> Result<u64, FsError> {
            match self.ask(owner, name, keep).try_recv().expect("contesta en el momento") {
                Ok(FsAnswer::Writer { writer, .. }) => Ok(writer),
                Ok(other) => panic!("{other:?}"),
                Err(why) => Err(why),
            }
        }

        fn notes(&self) -> usize {
            std::fs::read_dir(self.dir.join("journal")).map_or(0, Iterator::count)
        }

        fn temps(&self) -> Vec<PathBuf> {
            let all = std::fs::read_dir(self.root.as_path()).unwrap().flatten().map(|e| e.path());
            all.filter(|p| own_temp(&name_of(p))).collect()
        }
    }

    impl Drop for Scene {
        fn drop(&mut self) {
            self.desk.open.clear();
            self.desk.copying.clear();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_replace_that_fails_never_loses_the_only_copy() {
        let mut s = Scene::new("reemplazo");
        let target = s.file("a.txt", b"viejo");
        let temp = |s: &Scene| {
            let mut t = Temp::beside(&target, s.desk.notes(false)).unwrap();
            t.file().unwrap().write_all(b"nuevo").unwrap();
            t
        };
        let failed = || Err(std::io::Error::other("a medias"));

        // Falla sin tocar nada: queda el original y el temporal se va.
        assert!(temp(&s).put_with(&target, |_, _| failed()).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"viejo");
        assert_eq!((s.temps().len(), s.notes()), (0, 0));

        // Quita el original y no mueve el nuevo (error 1176): se mueve despues.
        let gone = |_: &Path, target: &Path| std::fs::remove_file(target).and_then(|()| failed());
        assert!(temp(&s).put_with(&target, gone).is_ok());
        assert_eq!(std::fs::read(&target).unwrap(), b"nuevo");
        assert_eq!((s.temps().len(), s.notes()), (0, 0));

        // Y si tampoco se puede mover, el temporal se queda, sin nota que lo borre al arrancar.
        let blocked = |_: &Path, target: &Path| {
            std::fs::remove_file(target)?;
            std::fs::create_dir(target)?;
            std::fs::write(target.join("x"), "x")?;
            failed()
        };
        assert!(temp(&s).put_with(&target, blocked).is_err());
        s.desk.clean();
        let left = s.temps();
        assert_eq!((left.len(), s.notes()), (1, 0));
        assert_eq!(std::fs::read(&left[0]).unwrap(), b"nuevo");
    }

    #[test]
    fn writers_sizes_and_the_disk_have_their_limits() {
        let mut s = Scene::new("topes");
        s.file("a.txt", b"0123456789");
        let writers: Vec<u64> = (0..MAX_WRITERS).map(|_| s.writer(OWNER, "a.txt", false).unwrap()).collect();
        assert_eq!(s.writer(OWNER, "a.txt", false), Err(FsError::Quota));
        // Las copias a medias tambien cuentan, y el tope es de cada documento.
        assert_eq!(s.writer((2, 1), "a.txt", false), Ok(MAX_WRITERS as u64 + 1));
        s.desk.discard(OWNER, writers[0]).unwrap();
        let copy = s.ask(OWNER, "a.txt", true);
        assert_eq!(s.writer(OWNER, "a.txt", false), Err(FsError::Quota));
        s.desk.copy_step();
        assert!(matches!(copy.try_recv(), Ok(Ok(FsAnswer::Writer { size: 10, .. }))));
        s.desk.drop_owner(OWNER);
        s.desk.drop_owner((2, 1));
        assert_eq!((s.temps().len(), s.notes()), (0, 0));

        s.desk.caps.file = 10;
        let w = s.writer(OWNER, "a.txt", false).unwrap();
        assert!(s.desk.write(OWNER, w, 6, b"abcd").is_ok());
        assert_eq!(s.desk.write(OWNER, w, 7, b"abcd"), Err(FsError::Quota));
        assert_eq!(s.desk.write(OWNER, w, u64::MAX, b"a"), Err(FsError::Quota));
        assert_eq!(s.desk.truncate(OWNER, w, 11), Err(FsError::Quota));
        s.desk.caps.file = 9;
        assert_eq!(s.writer(OWNER, "a.txt", true), Err(FsError::Quota));

        // Disco lleno: no se crece, ni copiando.
        s.desk.caps = Caps { file: 100, free: u64::MAX };
        let w = s.writer(OWNER, "a.txt", false).unwrap();
        assert_eq!(s.desk.write(OWNER, w, 0, b"a"), Err(FsError::Quota));
        assert_eq!(s.desk.truncate(OWNER, w, 1), Err(FsError::Quota));
        assert_eq!(s.writer(OWNER, "a.txt", true), Err(FsError::Quota));
    }

    #[test]
    fn copies_take_turns_and_every_one_is_answered() {
        let mut s = Scene::new("turnos");
        let big: Vec<u8> = (0..COPY_CHUNK * 2 + 1).map(|i| (i % 251) as u8).collect();
        s.file("grande.bin", &big);
        s.file("pequeno.bin", b"x");
        let large = s.ask(OWNER, "grande.bin", true);
        let small = s.ask((2, 1), "pequeno.bin", true);
        // Un trozo de la grande y le toca a la pequena, pedida despues.
        s.desk.copy_step();
        s.desk.copy_step();
        assert!(large.try_recv().is_err() && matches!(small.try_recv(), Ok(Ok(FsAnswer::Writer { size: 1, .. }))));
        s.desk.copy_step();
        s.desk.copy_step();
        let Ok(Ok(FsAnswer::Writer { writer, size })) = large.try_recv() else { panic!("sin acabar") };
        assert_eq!(size, big.len() as u64);
        s.desk.commit(&s.places, OWNER, writer).unwrap();
        assert_eq!(std::fs::read(s.root.join("grande.bin")).unwrap(), big);

        let dropped = s.ask(OWNER, "grande.bin", true);
        s.desk.copy_step();
        s.desk.drop_owner(OWNER);
        assert_eq!(dropped.try_recv().unwrap().unwrap_err(), FsError::Abort);
        s.desk.drop_owner((2, 1));
        assert_eq!((s.temps().len(), s.notes()), (0, 0));
    }

    #[test]
    fn a_private_window_leaves_no_note_in_the_profile() {
        let mut s = Scene::new("incognito");
        s.file("a.txt", b"x");
        let at = Where { root: s.root.clone(), path: vec!["a.txt".into()] };
        s.desk.writer(&s.places, OWNER, &at, false, true, Box::new(drop));
        assert_eq!((s.temps().len(), s.notes()), (1, 0));
        s.desk.writer(&s.places, OWNER, &at, false, false, Box::new(drop));
        assert_eq!((s.temps().len(), s.notes()), (2, 1));
    }

    #[cfg(unix)]
    #[test]
    fn replacing_keeps_the_mode_and_the_copy_is_only_for_the_user() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let mut s = Scene::new("modo");
        let target = s.file("a.txt", b"viejo");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o750)).unwrap();
        let writer = s.writer(OWNER, "a.txt", false).unwrap();
        assert_eq!(mode(&s.temps()[0]), 0o600, "mientras se escribe");
        s.desk.write(OWNER, writer, 0, b"nuevo").unwrap();
        s.desk.commit(&s.places, OWNER, writer).unwrap();
        assert_eq!((std::fs::read(&target).unwrap(), mode(&target)), (b"nuevo".to_vec(), 0o750));
        assert_eq!((s.temps().len(), s.notes()), (0, 0));
        // Un enlace puesto donde estaba el archivo, con el escritor abierto, no se sigue.
        let outside = s.dir.join("fuera");
        std::fs::write(&outside, b"ajeno").unwrap();
        let writer = s.writer(OWNER, "a.txt", false).unwrap();
        std::fs::remove_file(&target).unwrap();
        symlink(&outside, &target).unwrap();
        assert!(s.desk.commit(&s.places, OWNER, writer).is_err());
        assert_eq!(s.writer(OWNER, "a.txt", true), Err(FsError::NotFound));
        assert_eq!(std::fs::read(&outside).unwrap(), b"ajeno");
        assert_eq!((s.temps().len(), s.notes()), (0, 0));
    }

    #[cfg(windows)]
    #[test]
    #[allow(clippy::disallowed_methods, reason = "prueba: icacls pone y lee la regla; aqui no nace ningun renderer")]
    fn replacing_keeps_the_permissions_of_the_file() {
        let mut s = Scene::new("permisos");
        let target = s.file("a.txt", b"viejo");
        let icacls = |args: &[&std::ffi::OsStr]| {
            let done = std::process::Command::new("icacls").args(args).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        // La lista de permisos en SDDL.
        let acl = |file: &Path| {
            let out = s.dir.join("acl.txt");
            icacls(&[file.as_os_str(), "/save".as_ref(), out.as_os_str()]);
            let units: Vec<u16> = std::fs::read(&out).unwrap().as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect();
            String::from_utf16_lossy(&units)
        };
        // Todos (por su SID, que no depende del idioma) pueden leerlo: regla que la carpeta no da.
        icacls(&[target.as_os_str(), "/grant".as_ref(), "*S-1-1-0:(RX)".as_ref()]);
        assert!(acl(&target).contains(";;;WD)"));
        let mut temp = Temp::beside(&target, None).unwrap();
        temp.file().unwrap().write_all(b"nuevo").unwrap();
        assert!(!acl(&temp.path).contains(";;;WD)"));
        temp.put(&target).unwrap();
        assert!(acl(&target).contains(";;;WD)"));
        assert_eq!(std::fs::read(&target).unwrap(), b"nuevo");
        s.desk.clean();
    }
}
