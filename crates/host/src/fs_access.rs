//! `showOpenFilePicker`, `showDirectoryPicker` y lo que se hace con lo abierto, del lado del
//! navegador. El renderer tiene un numero de cada cosa elegida y nombra lo de dentro; las rutas,
//! lo vetado ([`rsm_fsaccess`]) y el disco se quedan aqui, y el disco en los hilos de lectura.

use crate::files::{Chooser, FilesDone, Found, info};
use crate::host::{HostMsg, PageEvent, Processes};
use rsm_files::{Chosen, Source};
use rsm_fsaccess::{Entry, Places, Refusal, WalkError};
use rsm_protocol::{DocumentId, FsAnswer, FsCall, FsEntry, FsError, PageId, RequestId, ToBrowser, ToRenderer, limits};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Algo que el usuario abrio para un documento.
struct Root {
    owner: (PageId, DocumentId),
    path: Arc<PathBuf>,
    directory: bool,
}

#[derive(Default)]
pub(crate) struct FsAccess {
    /// Lo vetado; se calcula la primera vez.
    places: Option<Arc<Places>>,
    roots: HashMap<u64, Root>,
    last: u64,
    /// El permiso de lectura ya dado de cada archivo: pedirlo otra vez sin que cambie da el mismo.
    reads: HashMap<(u64, Vec<String>), (u64, Arc<Source>)>,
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
    Entries(Vec<Entry>),
    Found,
    Failed(FsError),
}

fn walk_error(e: WalkError) -> FsError {
    match e {
        WalkError::NotFound => FsError::NotFound,
        WalkError::TypeMismatch => FsError::TypeMismatch,
        WalkError::Refused => FsError::NotAllowed,
        WalkError::Name => FsError::Name,
        WalkError::NotReadable => FsError::NotReadable,
    }
}

fn name_of(path: &std::path::Path) -> String {
    path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

impl Processes {
    pub(crate) fn places(&mut self) -> Arc<Places> {
        let (own, user) = (&self.cfg.own_dirs, &self.cfg.user_dir);
        let var = |name: &str| match (user, name) {
            (Some(u), "USERPROFILE") => Some(u.clone().into()),
            (Some(u), "APPDATA") => Some(u.join("AppData").join("Roaming").into()),
            (Some(u), "LOCALAPPDATA") => Some(u.join("AppData").join("Local").into()),
            (Some(_), "OneDrive") => None,
            _ => std::env::var_os(name),
        };
        self.fs.places.get_or_insert_with(|| Arc::new(Places::from_env(var, own))).clone()
    }

    fn fs_reply(&mut self, a: Asker, answer: FsAnswer) {
        if self.pages.get(&a.page).is_some_and(|p| p.doc == a.doc) {
            self.send_page(a.page, ToRenderer::FsAnswer { page: a.page, doc: a.doc, request: a.request, answer });
        }
    }

    /// El permiso `root` si es del documento que pregunta.
    fn root(&self, a: Asker, root: u64) -> Option<(Arc<PathBuf>, bool)> {
        self.fs.roots.get(&root).filter(|r| r.owner == (a.page, a.doc)).map(|r| (r.path.clone(), r.directory))
    }

    pub(crate) fn on_fs_call(&mut self, host: u32, m: ToBrowser, out: &mut Vec<PageEvent>) {
        let ToBrowser::FsCall { page, doc, request, call } = m else { return };
        let a = Asker { page, doc, request };
        match call {
            FsCall::OpenFile { multiple, accept } => self.fs_pick(a, multiple, false, false, accept, out),
            FsCall::OpenDirectory { write } => self.fs_pick(a, false, true, write, String::new(), out),
            FsCall::Relate { root, path, other, other_path } => self.fs_relate(a, (root, path), (other, other_path)),
            FsCall::File { root, path } => {
                let key = (root, path.clone());
                self.fs_run(host, a, root, path, move |places, at, path| {
                    let found = places.resolve(at, path, false).map_err(walk_error);
                    let chosen = found.and_then(|f| rsm_files::describe(&f).ok_or(FsError::NotFound));
                    chosen.map_or_else(Outcome::Failed, |chosen| Outcome::File { key, chosen })
                });
            }
            FsCall::List { root, path } => self.fs_run(host, a, root, path, |places, at, path| {
                let list = places.resolve(at, path, true).and_then(|d| places.list(&d));
                list.map_or_else(|e| Outcome::Failed(walk_error(e)), Outcome::Entries)
            }),
            FsCall::Child { root, mut path, name, directory } => {
                path.push(name);
                self.fs_run(host, a, root, path, move |places, at, path| {
                    places.resolve(at, path, directory).map_or_else(|e| Outcome::Failed(walk_error(e)), |_| Outcome::Found)
                });
            }
        }
    }

    /// Los nombres de `inner` por debajo de `base`, si esta dentro.
    fn fs_relate(&mut self, a: Asker, base: (u64, Vec<String>), inner: (u64, Vec<String>)) {
        let joined = |(root, names): (u64, Vec<String>)| {
            let (path, _) = self.root(a, root)?;
            names.iter().all(|n| rsm_fsaccess::valid_name(n)).then(|| names.iter().fold(path.to_path_buf(), |p, n| p.join(n)))
        };
        let answer = match (joined(base), joined(inner)) {
            (Some(base), Some(inner)) => FsAnswer::Relation { path: rsm_fsaccess::relative(&base, &inner) },
            _ => FsAnswer::Failed { why: FsError::NotAllowed },
        };
        self.fs_reply(a, answer);
    }

    /// Hace `job` en un hilo de lectura sobre lo abierto `root`.
    fn fs_run(
        &mut self,
        host: u32,
        asker: Asker,
        root: u64,
        path: Vec<String>,
        job: impl FnOnce(&Places, &std::path::Path, &[String]) -> Outcome + Send + 'static,
    ) {
        let Some((at, directory)) = self.root(asker, root).filter(|&(_, directory)| directory || path.is_empty()) else {
            return self.fs_reply(asker, FsAnswer::Failed { why: FsError::NotAllowed });
        };
        if !self.files.readers.available() || !self.file_job(host) {
            return self.fs_reply(asker, FsAnswer::Failed { why: FsError::NotReadable });
        }
        let places = self.places();
        let inbox = self.inbox.clone();
        self.files.readers.run(host, move || {
            // Un archivo elegido suelto se llega sin nombres: su ruta es la elegida.
            let outcome = match (directory, at.parent()) {
                (false, Some(parent)) => job(&places, parent, &[name_of(&at)]),
                _ => job(&places, &at, &path),
            };
            inbox.push(HostMsg::Files(FilesDone::Fs(FsDone::Run { host, asker, outcome })));
        });
    }

    /// El selector que pide un script. Como Chrome: con una pulsacion, en la pestana a la vista y
    /// nunca desde un marco de otro origen ni un documento sin origen o sin contexto seguro.
    fn fs_pick(&mut self, a: Asker, multiple: bool, directory: bool, write: bool, accept: String, out: &mut Vec<PageEvent>) {
        let Asker { page, doc, request } = a;
        let top = self.top_of(page);
        let secure =
            |id| self.pages.get(&id).and_then(|p| p.ctx.as_ref()).is_some_and(|c| !c.origin.is_opaque() && c.url.origin().is_potentially_trustworthy());
        let same = || {
            let origin = |id| self.pages.get(&id).and_then(|p| p.ctx.as_ref()).map(|c| &c.origin);
            origin(page).zip(origin(top)).is_some_and(|(p, t)| p.same_origin(t))
        };
        if !secure(page) || !secure(top) || (page != top && !same()) {
            return self.fs_reply(a, FsAnswer::Failed { why: FsError::Security });
        }
        let busy = self.files.choosers.contains_key(&top);
        let Some((origin, embedded)) = self.chooser_gate(page) else {
            let why = if busy { FsError::Busy } else { FsError::NotAllowed };
            return self.fs_reply(a, FsAnswer::Failed { why });
        };
        let id = self.files.next_chooser();
        let chooser = Chooser::new(id, (page, doc, request), (multiple, directory), origin.clone(), Some(write));
        self.files.choosers.insert(top, chooser);
        out.push(PageEvent::FileChooser { page: top, chooser: id, multiple, directory, accept, origin, embedded });
    }

    /// El usuario eligio `paths` en el selector `chooser`: se comprueban en un hilo.
    pub(crate) fn fs_check(&mut self, host: u32, chooser: u32, paths: Vec<PathBuf>, directory: bool, write: bool) {
        let places = self.places();
        let inbox = self.inbox.clone();
        self.files.readers.run(host, move || {
            let result = paths.iter().map(|p| places.pick(p, directory, write).map(|real| (real, directory))).collect();
            inbox.push(HostMsg::Files(FilesDone::Fs(FsDone::Picked { chooser, result })));
        });
    }

    /// Da al documento lo elegido; `None`: se cerro sin elegir.
    pub(crate) fn fs_grant(&mut self, a: (PageId, DocumentId, RequestId), picked: Option<Vec<(PathBuf, bool)>>) {
        let (page, doc, request) = a;
        let a = Asker { page, doc, request };
        let Some(picked) = picked else {
            return self.fs_reply(a, FsAnswer::Failed { why: FsError::Abort });
        };
        // Lo de documentos que ya no estan se suelta.
        let pages = &self.pages;
        self.fs.roots.retain(|_, r| pages.get(&r.owner.0).is_some_and(|p| p.doc == r.owner.1));
        let roots = &self.fs.roots;
        self.fs.reads.retain(|(root, _), _| roots.contains_key(root));
        let mut entries = Vec::new();
        for (path, directory) in picked.into_iter().take(limits::MAX_CHOSEN_BATCH) {
            let name = name_of(&path);
            if name.len() > limits::MAX_FILE_NAME {
                continue;
            }
            self.fs.last += 1;
            self.fs.roots.insert(self.fs.last, Root { owner: (page, doc), path: Arc::new(path), directory });
            entries.push(FsEntry { id: self.fs.last, name, directory });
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
                        out.push(PageEvent::FolderConfirm { page: top, chooser, count: 0, origin, view: Some(name) });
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
                    Outcome::Entries(list) => self.fs_entries(asker, list),
                    Outcome::Found => self.fs_reply(asker, FsAnswer::Found {}),
                    Outcome::Failed(why) => self.fs_reply(asker, FsAnswer::Failed { why }),
                }
            }
        }
    }

    fn fs_file(&mut self, a: Asker, key: (u64, Vec<String>), chosen: &Chosen) {
        if self.root(a, key.0).is_none() || chosen.name.len() > limits::MAX_FILE_NAME {
            return self.fs_reply(a, FsAnswer::Failed { why: FsError::NotReadable });
        }
        let id = match self.fs.reads.get(&key).filter(|(_, source)| *source == chosen.source) {
            Some(&(id, _)) => id,
            None => {
                let id = self.files.grants.add((a.page, a.doc), chosen);
                self.fs.reads.insert(key, (id, chosen.source.clone()));
                id
            }
        };
        self.fs_reply(a, FsAnswer::File { info: info(id, chosen) });
    }

    fn fs_entries(&mut self, a: Asker, list: Vec<Entry>) {
        let mut left: Vec<FsEntry> =
            list.into_iter().filter(|e| e.name.len() <= limits::MAX_FILE_NAME).map(|e| FsEntry { id: 0, name: e.name, directory: e.directory }).collect();
        loop {
            let rest = left.split_off(left.len().min(limits::MAX_CHOSEN_BATCH));
            let more = !rest.is_empty();
            self.fs_reply(a, FsAnswer::Entries { entries: left, more });
            if !more {
                return;
            }
            left = rest;
        }
    }
}
