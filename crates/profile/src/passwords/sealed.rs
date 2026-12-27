//! Un archivo cifrado del perfil con lo que guarda el gestor: no se escribe encima de lo que no se
//! ha podido leer (lo nuevo va al lado hasta poder juntarlo) y lo que no se entiende se aparta.

use crate::pending::{self, Backoff, Note, Notes};
use crate::profile;
use sillar_protocol::wire::{DecodeError, Reader, Wire, Writer};
use sillar_sys::replace::Stored;
use std::path::{Path, PathBuf};

/// Lo que va en un archivo.
pub(super) trait Kept: Default {
    const FILE: &'static str;
    const ENTROPY: &'static [u8];
    /// Lo que se lee de el.
    type Saved;
    /// `None` si no se entiende o sobra algo.
    fn decode(data: &[u8]) -> Option<Self::Saved>;
    fn encode(&self, w: &mut Writer);
    /// Lo que quedo al lado, leido al abrir.
    fn take(&mut self, saved: Self::Saved);
    /// Junta lo leido, menos lo que se ha quitado desde entonces, con lo de ahora, que manda.
    fn join(&mut self, saved: Self::Saved, gone: &[Note]);
    /// Lo que se quita al borrarlo todo.
    fn wipe(&mut self);
}

pub(super) struct Sealed<T> {
    pub data: T,
    pub dirty: bool,
    dir: Option<PathBuf>,
    /// Con `Some`, lo guardado esta y no se ha podido leer: no se escribe encima, y lo nuevo se
    /// guarda al lado hasta poder juntarlo.
    unread: Option<Notes>,
    /// Hay algo guardado al lado.
    beside: bool,
    /// Lo de al lado esta y tampoco se puede leer: no se ofrece nada ni se guarda.
    blocked: bool,
    retry: Backoff,
}

impl<T: Kept> Default for Sealed<T> {
    fn default() -> Sealed<T> {
        Sealed { data: T::default(), dirty: false, dir: None, unread: None, beside: false, blocked: false, retry: Backoff::default() }
    }
}

impl<T: Kept> Sealed<T> {
    /// Lee el archivo del perfil; si falta, empieza vacio; si esta danado, lo aparta.
    pub fn open(dir: Option<&Path>) -> Sealed<T> {
        let mut s = Sealed { dir: dir.map(Path::to_path_buf), ..Sealed::default() };
        s.read_beside();
        s.read(true);
        s
    }

    fn path(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(T::FILE))
    }

    /// Lo guardado no se ha podido leer (todavia).
    pub fn unread(&self) -> bool {
        self.unread.is_some()
    }

    /// No se puede leer ni guardar nada: tampoco lo de al lado.
    pub fn blocked(&self) -> bool {
        self.unread.is_some() && self.blocked
    }

    /// Apunta que se ha quitado algo que puede estar en lo que no se ha leido.
    pub fn forget(&mut self, kind: u8, what: String) {
        if let Some(notes) = &mut self.unread {
            notes.add(Note { kind, what, since: 0 });
        }
    }

    fn read_beside(&mut self) {
        let Some(path) = self.path() else { return };
        let (saved, blocked) = pending::read_beside(&path, T::ENTROPY, T::decode);
        self.blocked = blocked;
        if let Some(saved) = saved {
            self.data.take(saved);
            self.beside = true;
        }
    }

    /// Lee lo guardado (`patient`: esperando a quien lo tenga); lo que se mando borrar entero no se
    /// lee, se borra.
    fn read(&mut self, patient: bool) {
        let Some(path) = self.path() else { return };
        let mut notes = self.unread.take().unwrap_or_else(|| Notes::open(&path));
        if !notes.ready(patient) {
            self.unread = Some(notes);
            return;
        }
        if notes.all() {
            if notes.erase(&path) {
                notes.done();
                // Lo anadido despues de borrar se ha ido con lo de al lado.
                self.dirty |= self.beside;
            } else {
                self.unread = Some(notes);
            }
            return;
        }
        let read = if patient { profile::read_file } else { profile::read_file_now };
        let damaged = match read(&path, Some(T::ENTROPY)) {
            Stored::Unread => {
                self.unread = Some(notes);
                return;
            }
            Stored::Value(data) => match T::decode(&data) {
                Some(saved) => {
                    self.data.join(saved, notes.list());
                    self.dirty |= !notes.list().is_empty();
                    false
                }
                None => true,
            },
            Stored::Damaged => true,
            Stored::Missing => false,
        };
        if damaged && !pending::set_aside(&path) {
            self.unread = Some(notes);
            return;
        }
        notes.done();
        self.dirty |= self.beside;
    }

    /// Escribe si hubo cambios; sin haber leido lo que habia, vuelve a intentarlo. `false` si
    /// queda algo sin escribir.
    pub fn save(&mut self) -> bool {
        if self.unread.is_some() && self.retry.ready() {
            self.read(false);
        }
        if !self.dirty || self.blocked() {
            return !self.dirty;
        }
        let Some(d) = self.dir.clone() else {
            self.dirty = false;
            return true;
        };
        let mut w = Writer::new();
        self.data.encode(&mut w);
        let file = d.join(T::FILE);
        let side = sillar_sys::replace::beside(&file);
        let target = if self.unread.is_some() { &side } else { &file };
        if std::fs::create_dir_all(&d).is_ok() && profile::save_file(target, Some(T::ENTROPY), &w.buf).is_ok() {
            self.dirty = false;
            if self.unread.is_some() {
                self.beside = true;
            } else if !self.blocked && sillar_sys::replace::remove(&side).is_ok() {
                self.beside = false;
            }
        }
        !self.dirty
    }

    /// Lo apartado puede tener lo que se esta borrando.
    pub fn purge(&self) {
        if let Some(path) = self.path() {
            sillar_sys::replace::purge(&path);
        }
    }

    /// Borra todo, tambien lo que no se ha leido.
    pub fn clear(&mut self) {
        self.purge();
        if let Some(path) = self.path()
            && let Some(mut notes) = self.unread.take()
        {
            if notes.erase(&path) {
                notes.done();
            } else {
                self.unread = Some(notes);
            }
        }
        self.data.wipe();
        self.dirty = true;
    }
}

/// Una lista por trozos: las del cable tienen un maximo.
pub(super) fn put_list<T: Wire + Clone>(w: &mut Writer, items: &[T]) {
    let chunks: Vec<&[T]> = items.chunks(sillar_protocol::wire::MAX_LIST).collect();
    w.u32(chunks.len() as u32);
    for c in chunks {
        c.to_vec().put(w);
    }
}

/// Lo que escribio [`put_list`], con `max` elementos como mucho.
pub(super) fn get_list<T: Wire>(r: &mut Reader<'_>, max: usize) -> Result<Vec<T>, DecodeError> {
    let mut items = Vec::new();
    let n = r.u32()? as usize;
    for _ in 0..n.min(max / sillar_protocol::wire::MAX_LIST + 1) {
        items.append(&mut Vec::<T>::get(r)?);
    }
    Ok(items)
}
