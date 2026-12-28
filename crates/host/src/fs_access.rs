//! `showOpenFilePicker`, `showSaveFilePicker`, `showDirectoryPicker` y lo que se hace con lo
//! abierto, del lado del navegador. El renderer tiene un numero de cada cosa elegida y nombra lo
//! de dentro; las rutas, lo vetado ([`sillar_fsaccess`]) y el disco se quedan aqui: leer en los
//! hilos de lectura y cambiar en el de escritura ([`sillar_fswrite`]).

use crate::delivery::Payer;
use crate::files::{Chooser, FilesDone, Found, Unsent, info};
use crate::host::{HostMsg, PageEvent, Processes};
use sillar_files::{Chosen, Source};
use sillar_fsaccess::{Entry, Places, Refusal};
use sillar_fswrite::{Answer, Desk, Reply, Where, Writer, name_of, walk_error};
use sillar_protocol::{DocumentId, FsAnswer, FsCall, FsEntry, FsError, PageId, RequestId, ToBrowser, ToRenderer, limits};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Carpetas de un renderer esperando a listarse, como mucho.
const MAX_LISTS_WAITING: usize = 1024;
/// Con tantos bytes listados sin salir hacia el renderer no se lista otra carpeta.
const MAX_UNSENT_LISTED: usize = 1 << 20;
/// Bytes por escribir de un renderer, como mucho. Una pagina manda un trozo por escritor y
/// espera; esto es para un renderer que no espera.
const MAX_UNWRITTEN: usize = 32 << 20;

/// Donde estan las cosas para decidir que se da y para escribir.
#[derive(Clone, Debug, Default)]
pub struct FsConfig {
    /// Carpetas y archivos del navegador que no se dan a ninguna pagina: su perfil y su
    /// ejecutable.
    pub own_dirs: Vec<PathBuf>,
    /// Las de datos del navegador: un documento del disco no las lee ni con todo el disco.
    pub data_dirs: Vec<PathBuf>,
    /// La carpeta del usuario, si no es la del entorno (pruebas).
    pub user_dir: Option<PathBuf>,
    /// Donde se anotan los temporales a medio escribir, para borrar los que queden.
    pub journal: Option<PathBuf>,
    /// Escritorio, documentos y descargas donde el sistema diga que estan, que no se dan
    /// enteros.
    pub user_folders: Vec<PathBuf>,
}

/// Que pidio el script que abrio un selector.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pick {
    Open,
    /// Una carpeta para escribir en ella.
    Edit,
    Save,
    /// No elige nada: confirma que se pueda escribir en lo ya abierto.
    Grant(u64),
}

/// Algo que el usuario abrio para un documento.
struct Root {
    owner: (PageId, DocumentId),
    path: Arc<PathBuf>,
    directory: bool,
    /// El usuario dejo cambiarlo.
    write: bool,
}

/// Las carpetas que lista un renderer: una cada vez.
#[derive(Default)]
struct Listing {
    busy: bool,
    /// Bytes listados y aun sin salir hacia el.
    unsent: Arc<AtomicUsize>,
    waiting: VecDeque<(Asker, u64, Vec<String>)>,
}

#[derive(Default)]
pub(crate) struct FsAccess {
    /// Lo vetado; se calcula la primera vez.
    places: Option<Arc<Places>>,
    /// El ajuste de que los archivos locales lean todo el disco (ver `crate::local_files`).
    pub(crate) all_disk: Arc<std::sync::atomic::AtomicBool>,
    roots: HashMap<u64, Root>,
    last: u64,
    /// El permiso de lectura ya dado de cada archivo: pedirlo otra vez sin que cambie da el mismo.
    reads: HashMap<(u64, Vec<String>), (u64, Arc<Source>)>,
    /// Cuantos hay de cada documento.
    read_count: HashMap<(PageId, DocumentId), usize>,
    lists: HashMap<u32, Listing>,
    pub(crate) writer: Writer,
    /// Documentos que han pedido un escritor.
    writing: HashSet<(PageId, DocumentId)>,
    /// Bytes de cada renderer esperando escribirse.
    unwritten: HashMap<u32, Arc<AtomicUsize>>,
    /// Si ya se miro lo que dejo otra ejecucion.
    cleaned: bool,
}

/// Quien espera la respuesta.
#[derive(Clone, Copy)]
pub(crate) struct Asker {
    page: PageId,
    doc: DocumentId,
    request: RequestId,
}

/// Lo que un hilo termino para un documento.
pub(crate) enum FsDone {
    /// Lo elegido en el selector `chooser`, comprobado: cada ruta y si es una carpeta.
    Picked {
        chooser: u32,
        result: Result<Vec<(PathBuf, bool)>, Refusal>,
    },
    Run {
        host: u32,
        asker: Asker,
        outcome: Outcome,
    },
}

pub(crate) enum Outcome {
    File { key: (u64, Vec<String>), chosen: Chosen },
    Entries(Result<Vec<Entry>, FsError>),
    Answer(FsAnswer),
}

fn answer(result: Answer) -> Outcome {
    Outcome::Answer(result.unwrap_or_else(|why| FsAnswer::Failed { why }))
}

impl Processes {
    pub(crate) fn places(&mut self) -> Arc<Places> {
        let (own, user) = (&self.cfg.fs.own_dirs, &self.cfg.fs.user_dir);
        let var = |name: &str| match (user, name) {
            (Some(u), "USERPROFILE") => Some(u.clone().into()),
            (Some(u), "APPDATA") => Some(u.join("AppData").join("Roaming").into()),
            (Some(u), "LOCALAPPDATA") => Some(u.join("AppData").join("Local").into()),
            (Some(_), "OneDrive") => None,
            _ => std::env::var_os(name),
        };
        let (folders, data) = (&self.cfg.fs.user_folders, &self.cfg.fs.data_dirs);
        self.fs.places.get_or_insert_with(|| Arc::new(Places::from_env(var, own, folders).with_data(data))).clone()
    }

    fn fs_reply(&mut self, a: Asker, answer: FsAnswer) {
        if self.pages.get(&a.page).is_some_and(|p| p.doc == a.doc) {
            self.send_page(a.page, ToRenderer::FsAnswer { page: a.page, doc: a.doc, request: a.request, answer });
        }
    }

    fn fs_fail(&mut self, a: Asker, why: FsError) {
        self.fs_reply(a, FsAnswer::Failed { why });
    }

    /// El permiso `root` si es del documento que pregunta.
    fn root(&self, a: Asker, root: u64) -> Option<&Root> {
        self.fs.roots.get(&root).filter(|r| r.owner == (a.page, a.doc))
    }

    /// Lo que nombran `root` y `path`, si es del documento y, con `write`, si se puede cambiar.
    fn place_of(&self, a: Asker, root: u64, path: Vec<String>, write: bool) -> Option<Where> {
        let r = self.root(a, root).filter(|r| (r.directory || path.is_empty()) && (r.write || !write))?;
        Some(Where { root: r.path.clone(), path })
    }

    pub(crate) fn on_fs_call(&mut self, host: u32, m: ToBrowser, out: &mut Vec<PageEvent>) {
        let ToBrowser::FsCall { page, doc, request, call } = m else { return };
        let a = Asker { page, doc, request };
        if sillar_opfs::is_origin_call(&call) {
            return self.on_opfs(host, (page, doc, request), call);
        }
        match call {
            FsCall::OpenFile { multiple, accept } => self.fs_pick(a, Pick::Open, (multiple, false), accept, None, out),
            FsCall::OpenDirectory { write } => {
                let pick = if write { Pick::Edit } else { Pick::Open };
                self.fs_pick(a, pick, (false, true), String::new(), None, out)
            }
            FsCall::OpenSave { suggested, accept } => self.fs_pick(a, Pick::Save, (false, false), accept, Some(suggested), out),
            FsCall::Grant { root } => self.fs_ask_write(a, root, out),
            FsCall::Relate { root, path, other, other_path } => self.fs_relate(a, (root, path), (other, other_path)),
            FsCall::File { root, path } => {
                let key = (root, path.clone());
                self.fs_run(host, a, root, path, move |places, at| {
                    let found = at.resolve(places, false).map_err(walk_error);
                    let chosen = found.and_then(|f| sillar_files::describe(&f).ok_or(FsError::NotFound));
                    chosen.map_or_else(|e| answer(Err(e)), |chosen| Outcome::File { key, chosen })
                });
            }
            FsCall::List { root, path } | FsCall::Survey { root, path } => {
                let list = self.fs.lists.entry(host).or_default();
                if list.waiting.len() >= MAX_LISTS_WAITING {
                    return self.fs_fail(a, FsError::Busy);
                }
                list.waiting.push_back((a, root, path));
                self.start_lists(host);
            }
            FsCall::Child { root, mut path, name, directory } => {
                path.push(name);
                self.fs_run(host, a, root, path, move |places, at| answer(at.resolve(places, directory).map(|_| FsAnswer::Found {}).map_err(walk_error)));
            }
            // Solo en el origen.
            FsCall::Move { .. }
            | FsCall::AccessOpen { .. }
            | FsCall::AccessRead { .. }
            | FsCall::AccessWrite { .. }
            | FsCall::AccessTruncate { .. }
            | FsCall::AccessSize { .. }
            | FsCall::AccessFlush { .. }
            | FsCall::AccessClose { .. } => self.fs_fail(a, FsError::NotAllowed),
            FsCall::Writer { root, path, keep, .. } => {
                let Some(at) = self.place_of(a, root, path, true) else { return self.fs_fail(a, FsError::NotAllowed) };
                self.files.holders.insert((page, doc));
                self.fs.writing.insert((page, doc));
                let private = self.private(page);
                self.fs_change_later(host, a, move |desk, places, done| desk.writer(places, (page, doc), &at, keep, private, done));
            }
            FsCall::Write { writer, offset, data } => {
                let unwritten = self.fs.unwritten.entry(host).or_default().clone();
                let len = data.0.len();
                if unwritten.load(Ordering::Relaxed).saturating_add(len) > MAX_UNWRITTEN {
                    return self.fs_fail(a, FsError::Quota);
                }
                unwritten.fetch_add(len, Ordering::Relaxed);
                self.fs_change(host, a, move |desk, _| {
                    let done = desk.write((page, doc), writer, offset, &data.0);
                    unwritten.fetch_sub(len, Ordering::Relaxed);
                    done
                });
            }
            FsCall::Truncate { writer, size } => self.fs_change(host, a, move |desk, _| desk.truncate((page, doc), writer, size)),
            FsCall::Commit { writer } => self.fs_change(host, a, move |desk, places| desk.commit(places, (page, doc), writer)),
            FsCall::Discard { writer } => self.fs_change(host, a, move |desk, _| desk.discard((page, doc), writer)),
            FsCall::Create { root, path, name, directory } => {
                // En un archivo suelto no hay carpeta: `resolve` lo dice.
                let Some(at) = self.place_of(a, root, path, true) else { return self.fs_fail(a, FsError::NotAllowed) };
                let private = self.private(page);
                self.fs_change(host, a, move |desk, places| desk.create(places, &at, &name, directory, private));
            }
            FsCall::Remove { root, path, name, recursive } => {
                let Some(at) = self.place_of(a, root, path, true) else { return self.fs_fail(a, FsError::NotAllowed) };
                self.fs_change(host, a, move |desk, places| desk.remove(places, &at, &name, recursive));
            }
        }
    }

    /// Los nombres de `inner` por debajo de `base`, si esta dentro.
    fn fs_relate(&mut self, a: Asker, base: (u64, Vec<String>), inner: (u64, Vec<String>)) {
        let joined = |(root, names): (u64, Vec<String>)| {
            let r = self.root(a, root)?;
            names.iter().all(|n| sillar_fsaccess::valid_name(n)).then(|| names.iter().fold(r.path.to_path_buf(), |p, n| p.join(n)))
        };
        let answer = match (joined(base), joined(inner)) {
            (Some(base), Some(inner)) => FsAnswer::Relation { path: sillar_fsaccess::relative(&base, &inner) },
            _ => FsAnswer::Failed { why: FsError::NotAllowed },
        };
        self.fs_reply(a, answer);
    }

    /// Hace `job` en un hilo de lectura sobre lo abierto `root`; `false` si ya se contesto.
    fn fs_run(&mut self, host: u32, asker: Asker, root: u64, path: Vec<String>, job: impl FnOnce(&Places, &Where) -> Outcome + Send + 'static) -> bool {
        let Some(at) = self.place_of(asker, root, path, false) else {
            self.fs_fail(asker, FsError::NotAllowed);
            return false;
        };
        if !self.files.readers.available() || !self.file_job(host) {
            self.fs_fail(asker, FsError::NotReadable);
            return false;
        }
        let places = self.places();
        let inbox = self.inbox.clone();
        self.files.readers.run(host, move || {
            let outcome = job(&places, &at);
            inbox.push(HostMsg::Files(FilesDone::Fs(FsDone::Run { host, asker, outcome })));
        });
        true
    }

    /// Si la pagina es de una ventana de incognito (o ya no esta).
    fn private(&self, page: PageId) -> bool {
        self.pages.get(&page).is_none_or(|p| p.net.incognito)
    }

    /// Hace `job` en el hilo de escritura, detras de lo ya pedido.
    fn fs_change(&mut self, host: u32, asker: Asker, job: impl FnOnce(&mut Desk, &Places) -> Answer + Send + 'static) {
        self.fs_change_later(host, asker, move |desk, places, done| done(job(desk, places)));
    }

    /// `fs_change` de algo que puede contestar mas tarde.
    fn fs_change_later(&mut self, host: u32, asker: Asker, job: impl FnOnce(&mut Desk, &Places, Reply) + Send + 'static) {
        if !self.file_job(host) {
            return self.fs_fail(asker, FsError::Busy);
        }
        let places = self.places();
        let inbox = self.inbox.clone();
        let done: Reply = Box::new(move |result| {
            inbox.push(HostMsg::Files(FilesDone::Fs(FsDone::Run { host, asker, outcome: answer(result) })));
        });
        let sent = self.fs.writer.run(self.cfg.fs.journal.as_deref(), move |desk| job(desk, &places, done));
        if !sent {
            self.file_job_done(host);
            self.fs_fail(asker, FsError::NoModification);
        }
    }

    /// Lista las carpetas que esperan mientras lo ya listado vaya saliendo.
    fn start_lists(&mut self, host: u32) {
        loop {
            let Some(list) = self.fs.lists.get_mut(&host) else { return };
            if list.busy || list.unsent.load(Ordering::Relaxed) >= MAX_UNSENT_LISTED {
                return;
            }
            let Some((a, root, path)) = list.waiting.pop_front() else { return };
            // De un documento que ya se fue no se toca el disco.
            if self.pages.get(&a.page).is_none_or(|p| p.doc != a.doc) {
                continue;
            }
            let started = self.fs_run(host, a, root, path, |places, at| {
                let list = at.resolve(places, true).and_then(|d| places.list(&d));
                Outcome::Entries(list.map_err(walk_error))
            });
            if let Some(list) = self.fs.lists.get_mut(&host) {
                list.busy = started;
            }
        }
    }

    /// El selector que pide un script. Como Chrome: con una pulsacion, en la pestana a la vista y
    /// nunca desde un marco de otro origen ni un documento sin origen o sin contexto seguro.
    fn fs_pick(&mut self, a: Asker, pick: Pick, (multiple, directory): (bool, bool), accept: String, save: Option<String>, out: &mut Vec<PageEvent>) {
        let Some((top, id, origin, embedded)) = self.fs_chooser(a, pick, (multiple, directory)) else { return };
        out.push(PageEvent::FileChooser { page: top, chooser: id, multiple, directory, accept, origin, embedded, save });
    }

    /// Abre un selector para un script, o contesta por que no.
    fn fs_chooser(&mut self, a: Asker, pick: Pick, kind: (bool, bool)) -> Option<(PageId, u32, String, bool)> {
        let Asker { page, doc, request } = a;
        let top = self.top_of(page);
        let secure =
            |id| self.pages.get(&id).and_then(|p| p.ctx.as_ref()).is_some_and(|c| !c.origin.is_opaque() && c.url.origin().is_potentially_trustworthy());
        let same = || {
            let origin = |id| self.pages.get(&id).and_then(|p| p.ctx.as_ref()).map(|c| &c.origin);
            origin(page).zip(origin(top)).is_some_and(|(p, t)| p.same_origin(t))
        };
        if !secure(page) || !secure(top) || (page != top && !same()) {
            self.fs_fail(a, FsError::Security);
            return None;
        }
        let busy = self.files.choosers.contains_key(&top);
        let Some((origin, embedded)) = self.chooser_gate(page) else {
            self.fs_fail(a, if busy { FsError::Busy } else { FsError::NotAllowed });
            return None;
        };
        let id = self.files.next_chooser();
        let chooser = Chooser::new(id, (page, doc, request), kind, origin.clone(), Some(pick));
        self.files.choosers.insert(top, chooser);
        Some((top, id, origin, embedded))
    }

    /// `requestPermission` para escribir en algo abierto para leer: se le pregunta al usuario.
    fn fs_ask_write(&mut self, a: Asker, root: u64, out: &mut Vec<PageEvent>) {
        let Some(r) = self.root(a, root) else { return self.fs_fail(a, FsError::NotAllowed) };
        if r.write {
            return self.fs_reply(a, FsAnswer::Found {});
        }
        let (name, directory) = (name_of(&r.path), r.directory);
        let Some((top, chooser, origin, _)) = self.fs_chooser(a, Pick::Grant(root), (false, directory)) else { return };
        self.hold_chooser(top, Found::Paths(Vec::new()));
        out.push(PageEvent::FolderConfirm { page: top, chooser, count: 0, origin, view: Some(name), edit: true });
    }

    /// El usuario eligio `paths` en el selector `chooser`: se comprueban en un hilo (el de
    /// escritura si es para guardar, que crea el archivo).
    pub(crate) fn fs_check(&mut self, host: u32, chooser: u32, paths: Vec<PathBuf>, directory: bool, pick: Pick) {
        let places = self.places();
        let inbox = self.inbox.clone();
        let reply = move |result| inbox.push(HostMsg::Files(FilesDone::Fs(FsDone::Picked { chooser, result })));
        if pick != Pick::Save {
            return self.files.readers.run(host, move || {
                reply(paths.iter().map(|p| places.pick(p, directory).map(|real| (real, directory))).collect());
            });
        }
        let private = self.chooser_of(chooser).is_none_or(|(top, _, _)| self.private(top));
        let sent = self.fs.writer.run(self.cfg.fs.journal.as_deref(), move |desk| {
            reply(paths.iter().map(|p| desk.save(&places, p, private).map(|real| (real, false))).collect());
        });
        if !sent && let Some((top, _, _)) = self.chooser_of(chooser) {
            self.close_chooser(top, None);
        }
    }

    /// Cierra el selector de un script: da al documento lo elegido (`None`: se cerro sin elegir
    /// o dijo que no).
    pub(crate) fn fs_grant(&mut self, a: (PageId, DocumentId, RequestId), pick: Pick, picked: Option<Vec<(PathBuf, bool)>>) {
        let (page, doc, request) = a;
        let a = Asker { page, doc, request };
        if let Pick::Grant(root) = pick {
            let granted = picked.is_some();
            let answer = match self.fs.roots.get_mut(&root).filter(|r| r.owner == (page, doc) && granted) {
                Some(r) => {
                    r.write = true;
                    FsAnswer::Found {}
                }
                None => FsAnswer::Failed { why: FsError::NotAllowed },
            };
            return self.fs_reply(a, answer);
        }
        let Some(picked) = picked else {
            return self.fs_fail(a, FsError::Abort);
        };
        let mut entries = Vec::new();
        for (path, directory) in picked.into_iter().take(limits::MAX_CHOSEN_BATCH) {
            let name = name_of(&path);
            if name.len() > limits::MAX_FILE_NAME {
                continue;
            }
            self.fs.last += 1;
            let write = matches!(pick, Pick::Edit | Pick::Save);
            self.files.holders.insert((page, doc));
            self.fs.roots.insert(self.fs.last, Root { owner: (page, doc), path: Arc::new(path), directory, write });
            entries.push(FsEntry { id: self.fs.last, name, directory, size: 0, modified: 0 });
        }
        self.fs_reply(a, FsAnswer::Picked { entries });
    }

    pub(crate) fn fs_done(&mut self, done: FsDone, out: &mut Vec<PageEvent>) {
        match done {
            FsDone::Picked { chooser, result } => {
                let Some((top, origin, directory)) = self.chooser_of(chooser) else { return };
                match result {
                    // Una carpeta se confirma antes de darla.
                    Ok(picked) if directory => {
                        let name = picked.first().map_or_else(String::new, |(p, _)| name_of(p));
                        let edit = self.chooser_pick(chooser) == Some(Pick::Edit);
                        out.push(PageEvent::FolderConfirm { page: top, chooser, count: 0, origin, view: Some(name), edit });
                        self.hold_chooser(top, Found::Paths(picked));
                    }
                    Ok(picked) => self.close_chooser(top, Some(Found::Paths(picked))),
                    Err(reason) => {
                        out.push(PageEvent::FsRefused { page: top, reason, origin });
                        self.close_chooser(top, None);
                    }
                }
            }
            FsDone::Run { host, asker, outcome } => {
                self.file_job_done(host);
                match outcome {
                    Outcome::File { key, chosen } => self.fs_file(asker, key, &chosen),
                    Outcome::Entries(list) => {
                        if let Some(l) = self.fs.lists.get_mut(&host) {
                            l.busy = false;
                        }
                        match list {
                            Ok(list) => self.fs_entries(host, asker, list),
                            Err(why) => self.fs_fail(asker, why),
                        }
                        self.start_lists(host);
                    }
                    Outcome::Answer(answer) => self.fs_reply(asker, answer),
                }
            }
        }
    }

    fn fs_file(&mut self, a: Asker, key: (u64, Vec<String>), chosen: &Chosen) {
        if self.root(a, key.0).is_none() || chosen.name.len() > limits::MAX_FILE_NAME {
            return self.fs_fail(a, FsError::NotReadable);
        }
        let old = self.fs.reads.get(&key).map(|(id, source)| (*id, *source == chosen.source));
        let id = match old {
            Some((id, true)) => id,
            _ => {
                let count = self.fs.read_count.entry((a.page, a.doc)).or_default();
                match old {
                    // El archivo cambio: su permiso de antes ya no lee nada.
                    Some((id, _)) => self.files.grants.remove(id),
                    None if *count >= sillar_files::MAX_FILES => return self.fs_fail(a, FsError::NotReadable),
                    None => *count += 1,
                }
                self.files.holders.insert((a.page, a.doc));
                let id = self.files.grants.add((a.page, a.doc), chosen);
                self.fs.reads.insert(key, (id, chosen.source.clone()));
                id
            }
        };
        self.fs_reply(a, FsAnswer::File { info: info(id, chosen) });
    }

    /// Lo listado, en lotes que cuentan como sin entregar mientras esperan al renderer.
    fn fs_entries(&mut self, host: u32, a: Asker, list: Vec<Entry>) {
        let mut left: Vec<FsEntry> = list
            .into_iter()
            .filter(|e| e.name.len() <= limits::MAX_FILE_NAME)
            .map(|e| FsEntry { id: 0, name: e.name, directory: e.directory, size: e.size, modified: e.modified })
            .collect();
        loop {
            let rest = left.split_off(left.len().min(limits::MAX_CHOSEN_BATCH));
            let more = !rest.is_empty();
            if self.pages.get(&a.page).is_none_or(|p| p.doc != a.doc) {
                return;
            }
            let Some(list) = self.fs.lists.get(&host) else { return };
            let bytes = left.iter().map(|e| e.name.len() + size_of::<FsEntry>()).sum();
            let wake = self.inbox.clone();
            let room = Unsent::new(list.unsent.clone(), bytes, move || wake.wake());
            let answer = FsAnswer::Entries { entries: left, more };
            let message = ToRenderer::FsAnswer { page: a.page, doc: a.doc, request: a.request, answer };
            self.deliver_credited(host, &message, Payer::Receiver(host), Some(Arc::new(room)));
            if !more {
                return;
            }
            left = rest;
        }
    }

    /// Se ha ido un documento que tenia algo: fuera lo suyo.
    pub(crate) fn fs_forget_gone(&mut self) {
        let pages = &self.pages;
        let live = |(page, doc): &(PageId, DocumentId)| pages.get(page).is_some_and(|p| p.doc == *doc);
        self.fs.roots.retain(|_, r| live(&r.owner));
        let roots = &self.fs.roots;
        self.fs.reads.retain(|(root, _), _| roots.contains_key(root));
        self.fs.read_count.retain(|owner, _| live(owner));
        let gone: Vec<_> = self.fs.writing.iter().filter(|o| !live(o)).copied().collect();
        for owner in gone {
            self.fs.writing.remove(&owner);
            self.fs.writer.run(self.cfg.fs.journal.as_deref(), move |desk| desk.drop_owner(owner));
        }
    }

    /// En cada vuelta: adelante lo que espera.
    pub(crate) fn fs_tick(&mut self) {
        if !std::mem::replace(&mut self.fs.cleaned, true) && self.cfg.fs.journal.as_ref().is_some_and(|j| j.is_dir()) {
            self.fs.writer.run(self.cfg.fs.journal.as_deref(), Desk::clean);
        }
        let hosts = &self.hosts;
        self.fs.lists.retain(|host, _| hosts.contains_key(host));
        self.fs.unwritten.retain(|host, _| hosts.contains_key(host));
        let ready: Vec<u32> = self.fs.lists.iter().filter(|(_, l)| !l.waiting.is_empty()).map(|(host, _)| *host).collect();
        for host in ready {
            self.start_lists(host);
        }
    }
}

/// Ganchos de las pruebas de integracion.
#[cfg(feature = "pruebas")]
impl Processes {
    /// De las carpetas que lista el renderer de `page`: bytes listados que aun no han salido
    /// hacia el, y cuantas esperan turno.
    pub fn fs_listings(&self, page: PageId) -> (usize, usize) {
        let lists = self.pages.get(&page).and_then(|p| self.fs.lists.get(&p.host));
        lists.map_or((0, 0), |l| (l.unsent.load(Ordering::Relaxed), l.waiting.len()))
    }

    /// Para el hilo de escritura hasta que se suelte lo devuelto.
    pub fn fs_stall(&mut self) -> std::sync::mpsc::Sender<()> {
        let (release, held) = std::sync::mpsc::channel::<()>();
        self.fs.writer.run(self.cfg.fs.journal.as_deref(), move |_| {
            let _ = held.recv();
        });
        release
    }
}
