//! Archivos elegidos: las peticiones al navegador y la espera de quien lee sin poder seguir
//! (`FileReaderSync`, XHR sincrono, un worker o un mensaje que sale del proceso). El navegador
//! contesta toda lectura; la espera acaba tambien si la pagina se cierra, si le llega otro
//! documento o si se corta el canal.

mod fetch;
pub(crate) use fetch::{Answer, Ask};
mod opfs;
pub(crate) use opfs::{deliver_fs, fs_call_now, fs_post};

use sillar_protocol::{self as p, DocumentId, PageId, ToBrowser, ToRenderer, limits};
use sillar_sys::ipc::Channel;
use sillar_webapi::fsaccess as w;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

/// Las peticiones cuya respuesta espera un hilo llevan este bit.
const WAITED: u32 = 1 << 31;

static NEXT: AtomicU32 = AtomicU32::new(1);
static LINK: OnceLock<Link> = OnceLock::new();

struct Link {
    chan: Arc<Channel>,
    state: Mutex<State>,
    changed: Condvar,
    /// Las peticiones de red que un hilo espera (ver `fetch`).
    fetches: fetch::Waits,
}

/// La pagina que lee y, al llegar, lo leido (`None` dentro: no se pudo).
type Waiting = (PageId, Option<Option<Vec<u8>>>);

#[derive(Default)]
struct State {
    /// Lecturas con un hilo esperando: de que pagina y, al llegar, lo leido.
    waiting: HashMap<u32, Waiting>,
    /// Peticiones del sistema de archivos del origen que un worker espera.
    private: HashMap<u32, opfs::Wait>,
    /// El documento que tiene cada pagina que ha cargado otro o se ha cerrado (`None`).
    documents: HashMap<PageId, Option<DocumentId>>,
    closed: bool,
}

impl Link {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Lo llama el proceso al arrancar con su canal.
pub(crate) fn install(chan: Arc<Channel>) {
    let _ = LINK.set(Link { chan, state: Mutex::default(), changed: Condvar::new(), fetches: Default::default() });
}

fn number() -> u32 {
    NEXT.fetch_add(1, Ordering::Relaxed) & !WAITED
}

fn send(m: ToBrowser) -> bool {
    LINK.get().is_some_and(|l| l.chan.send(&m.encode()).is_ok())
}

/// Pide el selector; la respuesta (`FileChosen`) lleva el numero devuelto.
pub(crate) fn choose(page: PageId, doc: DocumentId, multiple: bool, directory: bool, accept: &str) -> Option<u32> {
    let request = number();
    send(ToBrowser::FileChoose { page, doc, request, multiple, directory, accept: clip(accept) }).then_some(request)
}

/// Pide un selector para scripts o algo de lo abierto con el; la respuesta (`FsAnswer`) lleva el
/// numero devuelto. No pasa de lo que admite el mensaje.
pub(crate) fn fs_call(page: PageId, doc: DocumentId, call: w::FsCall) -> Option<u32> {
    let call = to_wire(call)?;
    let request = number();
    send(ToBrowser::FsCall { page, doc, request, call }).then_some(request)
}

/// La peticion como va en el mensaje; `None` si pasa de lo que admite.
fn to_wire(call: w::FsCall) -> Option<p::FsCall> {
    use p::FsCall as P;
    let call = match call {
        w::FsCall::OpenFile { multiple, accept } => P::OpenFile { multiple, accept: clip(&accept) },
        w::FsCall::OpenDirectory { write } => P::OpenDirectory { write },
        w::FsCall::File { root, path } => P::File { root, path },
        w::FsCall::List { root, path } => P::List { root, path },
        w::FsCall::Survey { root, path } => P::Survey { root, path },
        w::FsCall::Child { root, path, name, directory } => P::Child { root, path, name, directory },
        w::FsCall::Relate { root, path, other, other_path } => P::Relate { root, path, other, other_path },
        w::FsCall::OpenSave { suggested, accept } => P::OpenSave { suggested: clip_name(suggested), accept: clip(&accept) },
        w::FsCall::Grant { root } => P::Grant { root },
        w::FsCall::Writer { root, path, keep, exclusive } => P::Writer { root, path, keep, exclusive },
        w::FsCall::Write { writer, offset, data } => P::Write { writer, offset, data: p::Bytes(data) },
        w::FsCall::Truncate { writer, size } => P::Truncate { writer, size },
        w::FsCall::Commit { writer } => P::Commit { writer },
        w::FsCall::Discard { writer } => P::Discard { writer },
        w::FsCall::Create { root, path, name, directory } => P::Create { root, path, name, directory },
        w::FsCall::Remove { root, path, name, recursive } => P::Remove { root, path, name, recursive },
        w::FsCall::Move { root, path, to, name } => P::Move { root, path, to, name },
        w::FsCall::AccessOpen { path, mode } => P::AccessOpen { path, mode },
        w::FsCall::AccessRead { handle, offset, len } => P::AccessRead { handle, offset, len },
        w::FsCall::AccessWrite { handle, offset, data } => P::AccessWrite { handle, offset, data: p::Bytes(data) },
        w::FsCall::AccessTruncate { handle, size } => P::AccessTruncate { handle, size },
        w::FsCall::AccessSize { handle } => P::AccessSize { handle },
        w::FsCall::AccessFlush { handle } => P::AccessFlush { handle },
        w::FsCall::AccessClose { handle } => P::AccessClose { handle },
    };
    let fits = |path: &[String]| path.len() <= limits::MAX_FS_DEPTH && path.iter().all(|n| n.len() <= limits::MAX_FILE_NAME);
    let ok = match &call {
        P::OpenFile { .. } | P::OpenDirectory { .. } => true,
        P::File { path, .. } | P::List { path, .. } | P::Survey { path, .. } => fits(path),
        P::Writer { path, .. } => fits(path),
        P::Child { path, name, .. } | P::Create { path, name, .. } | P::Remove { path, name, .. } => fits(path) && name.len() <= limits::MAX_FILE_NAME,
        P::Relate { path, other_path, .. } => fits(path) && fits(other_path),
        P::Write { data, .. } | P::AccessWrite { data, .. } => data.0.len() <= limits::MAX_DATA_CHUNK,
        P::Move { path, to, name, .. } => fits(path) && fits(to) && name.len() <= limits::MAX_FILE_NAME,
        P::AccessOpen { path, mode } => fits(path) && *mode <= 2,
        P::AccessRead { len, .. } => *len as usize <= limits::MAX_DATA_CHUNK,
        P::OpenSave { .. } | P::Grant { .. } | P::Truncate { .. } | P::Commit { .. } | P::Discard { .. } => true,
        P::AccessTruncate { .. } | P::AccessSize { .. } | P::AccessFlush { .. } | P::AccessClose { .. } => true,
    };
    ok.then_some(call)
}

/// La respuesta del navegador, como la entiende la pagina.
pub(crate) fn fs_answer(answer: p::FsAnswer) -> w::FsAnswer {
    let entries = |list: Vec<p::FsEntry>| {
        list.into_iter().map(|e| w::FsEntry { id: e.id, name: e.name, directory: e.directory, size: e.size, modified: e.modified }).collect()
    };
    match answer {
        p::FsAnswer::Picked { entries: list } => w::FsAnswer::Picked(entries(list)),
        p::FsAnswer::File { info: f } => w::FsAnswer::File(sillar_webapi::ChosenFile {
            id: f.id,
            name: f.name,
            relative: f.relative,
            size: f.size,
            modified: f.modified as f64,
            mime: f.mime,
        }),
        p::FsAnswer::Entries { entries: list, more } => w::FsAnswer::Entries { entries: entries(list), more },
        p::FsAnswer::Found {} => w::FsAnswer::Found,
        p::FsAnswer::Relation { path } => w::FsAnswer::Relation(path),
        p::FsAnswer::Failed { why } => w::FsAnswer::Failed(match why {
            p::FsError::Abort => w::FsError::Abort,
            p::FsError::NotFound => w::FsError::NotFound,
            p::FsError::TypeMismatch => w::FsError::TypeMismatch,
            p::FsError::NotAllowed => w::FsError::NotAllowed,
            p::FsError::NotReadable => w::FsError::NotReadable,
            p::FsError::Security => w::FsError::Security,
            p::FsError::Name => w::FsError::Name,
            p::FsError::Busy => w::FsError::Busy,
            p::FsError::Quota => w::FsError::Quota,
            p::FsError::NoModification => w::FsError::NoModification,
            p::FsError::InvalidModification => w::FsError::InvalidModification,
            p::FsError::InvalidState => w::FsError::InvalidState,
        }),
        p::FsAnswer::Writer { writer, size } => w::FsAnswer::Writer { writer, size },
        p::FsAnswer::Access { handle, size } => w::FsAnswer::Access { handle, size },
        p::FsAnswer::Size { size } => w::FsAnswer::Size(size),
        p::FsAnswer::Data { data } => w::FsAnswer::Data(data.0),
    }
}

/// Un nombre sugerido que no cabe en el mensaje no se sugiere.
fn clip_name(name: String) -> String {
    if name.len() <= limits::MAX_FILE_NAME { name } else { String::new() }
}

/// `accept` sin pasar del tope del mensaje.
fn clip(accept: &str) -> String {
    let mut end = accept.len().min(limits::MAX_ACCEPT);
    while !accept.is_char_boundary(end) {
        end -= 1;
    }
    accept[..end].to_string()
}

/// Pide un trozo sin esperar; la respuesta (`FileData`) lleva el numero devuelto.
pub(crate) fn read(page: PageId, doc: DocumentId, file: u64, offset: u64, len: u32) -> Option<u32> {
    let request = number();
    send(ToBrowser::FileRead { page, doc, request, file, offset, len }).then_some(request)
}

/// Pide un trozo y espera. Desde cualquier hilo menos el que lee el canal.
pub(crate) fn read_now(page: PageId, doc: DocumentId, file: u64, offset: u64, len: u32) -> Option<Vec<u8>> {
    let l = LINK.get()?;
    let request = number() | WAITED;
    {
        let mut s = l.lock();
        if s.closed {
            return None;
        }
        // Antes de pedirlo: la respuesta no puede llegar sin nadie apuntado.
        s.waiting.insert(request, (page, None));
    }
    if !send(ToBrowser::FileRead { page, doc, request, file, offset, len }) {
        l.lock().waiting.remove(&request);
        return None;
    }
    let mut s = l.lock();
    loop {
        match s.waiting.get(&request) {
            None => return None,
            Some((_, Some(_))) => return s.waiting.remove(&request).and_then(|w| w.1).flatten(),
            Some(_) if s.closed => {
                s.waiting.remove(&request);
                return None;
            }
            Some(_) => s = l.changed.wait(s).unwrap_or_else(|p| p.into_inner()),
        }
    }
}

/// La respuesta `request` la espera un hilo (y no el principal).
pub(crate) fn waited(request: u32) -> bool {
    request & WAITED != 0
}

/// Lo llama el hilo lector con lo leido para quien espera.
pub(crate) fn deliver(request: u32, data: Option<Vec<u8>>) {
    let Some(l) = LINK.get() else { return };
    if let Some(w) = l.lock().waiting.get_mut(&request) {
        w.1 = Some(data);
    }
    l.changed.notify_all();
}

/// Lo llama el hilo lector con cada mensaje: una pagina cerrada o con otro documento deja de
/// esperar.
pub(crate) fn page_message(m: &ToRenderer) {
    let (page, doc) = match m {
        ToRenderer::ClosePage { page } => (page, None),
        ToRenderer::LoadDocument { page, doc, .. } => (page, Some(*doc)),
        _ => return,
    };
    let Some(l) = LINK.get() else { return };
    let mut s = l.lock();
    s.documents.insert(*page, doc);
    s.waiting.retain(|_, w| w.0 != *page);
    let gone = s.private.extract_if(|_, w| w.page == *page).collect::<Vec<_>>();
    drop(s);
    // Fuera del cerrojo: soltar lo que se iba a llamar toca lo que guarda quien lo mando.
    drop(gone);
    l.changed.notify_all();
}

/// Numero para una peticion de red que un hilo va a esperar.
pub(crate) fn waited_request() -> u32 {
    number() | WAITED
}

/// Manda la peticion de `ask` y espera su respuesta. Desde cualquier hilo menos el que lee el canal.
pub(crate) fn fetch_now(ask: Ask) -> Answer {
    LINK.get().map(|l| l.fetches.wait(ask, send)).unwrap_or_default()
}

/// Lo llama el hilo lector con cada mensaje: se queda con lo de las peticiones esperadas y devuelve
/// los demas.
pub(crate) fn deliver_fetch(m: ToRenderer) -> Option<ToRenderer> {
    match LINK.get() {
        Some(l) => l.fetches.deliver(m),
        None => Some(m),
    }
}

/// El canal se corto.
pub(crate) fn disconnected() {
    let Some(l) = LINK.get() else { return };
    l.fetches.close();
    let mut s = l.lock();
    s.closed = true;
    let unanswered = s.private.extract_if(|_, w| w.posted.is_some()).collect::<Vec<_>>();
    drop(s);
    drop(unanswered);
    l.changed.notify_all();
}
