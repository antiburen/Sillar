//! El sistema de archivos del origen desde un worker: la peticion y su respuesta, esperandola. La
//! espera se corta con `terminate()`; lo que se abriera para quien ya no espera se cierra al
//! llegar.

use super::{LINK, WAITED, fs_answer, number, send, to_wire};
use sillar_protocol::{self as p, DocumentId, PageId, ToBrowser, limits};
use sillar_webapi::fsaccess as w;
use std::time::Duration;

// Lo que la pagina guarda va alineado a lo que el navegador cifra junto.
const _: () = assert!(w::BLOCK == limits::FS_BLOCK);

/// Cada cuanto se mira si el worker se esta cerrando.
const CHECK: Duration = Duration::from_millis(20);

pub(super) struct Wait {
    pub page: PageId,
    doc: DocumentId,
    /// Lo llegado; completo si `done`.
    got: Option<w::FsAnswer>,
    done: bool,
    /// Quien lo pidio ya no espera.
    abandoned: bool,
    /// Lo de `fs_post`: a quien se le dice como fue.
    pub(super) posted: Option<w::Posted>,
}

/// Junta los trozos de una respuesta larga; `true`: vienen mas.
fn join(got: &mut Option<w::FsAnswer>, next: w::FsAnswer) -> bool {
    use w::FsAnswer as A;
    match (got.as_mut(), next) {
        (Some(A::Entries { entries, more }), A::Entries { entries: rest, more: again }) => {
            entries.extend(rest);
            *more = again;
        }
        (_, next) => *got = Some(next),
    }
    matches!(got, Some(A::Entries { more: true, .. }))
}

pub(crate) fn fs_call_now(page: PageId, doc: DocumentId, call: w::FsCall, cancelled: &dyn Fn() -> bool) -> Option<w::FsAnswer> {
    let l = LINK.get()?;
    let call = to_wire(call)?;
    let request = number() | WAITED;
    {
        let mut s = l.lock();
        if s.closed {
            return None;
        }
        // Antes de pedirlo: la respuesta no puede llegar sin nadie apuntado.
        s.private.insert(request, Wait { page, doc, got: None, done: false, abandoned: false, posted: None });
    }
    if !send(ToBrowser::FsCall { page, doc, request, call }) {
        l.lock().private.remove(&request);
        return None;
    }
    let mut s = l.lock();
    loop {
        let closed = s.closed;
        match s.private.get_mut(&request) {
            None => return None,
            Some(w) if w.done => return s.private.remove(&request).and_then(|w| w.got),
            Some(_) if closed => {
                s.private.remove(&request);
                return None;
            }
            Some(w) if cancelled() => {
                w.abandoned = true;
                return None;
            }
            Some(_) => s = l.changed.wait_timeout(s, CHECK).unwrap_or_else(|p| p.into_inner()).0,
        }
    }
}

/// Manda una escritura de un manejador sincrono sin esperarla. Sale por el canal antes que nada de
/// lo que este proceso pida o mande despues.
pub(crate) fn fs_post(page: PageId, doc: DocumentId, call: w::FsCall, done: w::Posted) -> Result<(), w::FsCall> {
    let fits = matches!(&call, w::FsCall::AccessWrite { data, .. } if data.len() <= limits::MAX_DATA_CHUNK);
    let Some(l) = LINK.get().filter(|_| fits) else { return Err(call) };
    let request = number() | WAITED;
    {
        let mut s = l.lock();
        if s.closed {
            return Err(call);
        }
        // Un worker de un documento que ya se fue aun puede escribir: el navegador no lo
        // contestaria, y `done` no puede quedarse esperando.
        if s.documents.get(&page).is_some_and(|d| *d != Some(doc)) {
            drop(s);
            drop(done);
            return Ok(());
        }
        s.private.insert(request, Wait { page, doc, got: None, done: false, abandoned: false, posted: Some(done) });
    }
    // Lo comprobado arriba cabe en el mensaje. Si no sale, el canal esta roto: el proceso acaba.
    let sent = to_wire(call).is_some_and(|call| send(ToBrowser::FsCall { page, doc, request, call }));
    if !sent {
        let gone = l.lock().private.remove(&request);
        drop(gone);
    }
    Ok(())
}

/// Lo llama el hilo lector con la respuesta a una peticion esperada.
pub(crate) fn deliver_fs(request: u32, answer: p::FsAnswer) {
    let Some(l) = LINK.get() else { return };
    let mut s = l.lock();
    let Some(w) = s.private.get_mut(&request) else { return };
    if let Some(done) = w.posted.take() {
        s.private.remove(&request);
        drop(s);
        return done(match fs_answer(answer) {
            w::FsAnswer::Failed(why) => Some(why),
            _ => None,
        });
    }
    let more = join(&mut w.got, fs_answer(answer));
    if more {
        return;
    }
    if !w.abandoned {
        w.done = true;
        drop(s);
        l.changed.notify_all();
        return;
    }
    let (page, doc) = (w.page, w.doc);
    let release = match w.got {
        Some(w::FsAnswer::Access { handle, .. }) => Some(p::FsCall::AccessClose { handle }),
        Some(w::FsAnswer::Writer { writer, .. }) => Some(p::FsCall::Discard { writer }),
        _ => None,
    };
    s.private.remove(&request);
    drop(s);
    if let Some(call) = release {
        // Con un numero que nadie espera: la respuesta se tira.
        send(ToBrowser::FsCall { page, doc, request: number() | WAITED, call });
    }
}
