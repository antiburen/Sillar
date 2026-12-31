//! Los marcos de un documento que llega al volver a su entrada (atras, adelante, duplicar,
//! reabrir): como en Chrome, cada marco que puso el analizador carga lo que tenia en la entrada en
//! vez de lo que declara. Recargar no pasa por aqui, ni los marcos que inserta un script.
//!
//! Que marco es cada uno lo dice el navegador ([`Place`]); el renderer no recibe ninguna
//! direccion: el marco navega como en cualquier otro recorrido, con la peticion original, su
//! `sandbox` y la `frame-src` de ahora.

use crate::frame_forms::MAX_DEPTH;
use crate::host::Processes;
use crate::{FrameShown, FrameSource};
use sillar_protocol::{FrameId, HistoryView, PageId, limits};
use sillar_url::Url;
use std::sync::Arc;

/// Marcos de una entrada que se pueden volver a poner.
pub const MAX_RESTORES: usize = 32;

/// El lugar de un marco en su pagina, el mismo de un documento a otro. Solo lo tienen los que puso
/// el analizador, con todos los que los contienen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Place {
    /// El numero de orden del marco en cada nivel, desde el documento de la pestana.
    pub path: Vec<u32>,
    pub name: String,
    /// Si lo contiene otro marco, la URL sin fragmento de su documento: en otro no se pone nada.
    pub parent: String,
}

impl Place {
    /// Un nombre que no sirve de destino (una creatividad entera) no se guarda con el historial. Lo
    /// guardado en el disco y lo que hay en la pagina tienen que salir de aqui para ser iguales.
    pub fn new(path: Vec<u32>, name: &str, parent: String) -> Place {
        let name = if name.len() <= limits::MAX_FRAME_NAME { name.to_owned() } else { String::new() };
        Place { path, name, parent }
    }

    /// Lo que ocupa.
    pub fn size(&self) -> usize {
        4 * self.path.len() + self.name.len() + self.parent.len()
    }
}

/// Lo que un marco tenia en la entrada a la que vuelve la pestana.
#[derive(Clone, Debug)]
pub struct SavedFrame {
    pub place: Arc<Place>,
    pub shown: FrameShown,
    /// La lista con la que empieza su documento.
    pub view: HistoryView,
}

/// Lo que el navegador lleva de esto en cada pagina.
#[derive(Default)]
pub(crate) struct State {
    /// En la de una pestana: lo que falta por poner en los marcos de su documento.
    pending: Vec<SavedFrame>,
    /// Lo mismo para su proximo documento.
    next: Vec<SavedFrame>,
}

impl State {
    /// El documento cambia: lo que nadie reclamo del anterior se tira.
    pub(crate) fn new_document(&mut self) {
        self.pending = std::mem::take(&mut self.next);
    }
}

impl Processes {
    /// Lo que tendran los marcos del proximo documento de la pestana `page`, que vuelve a la
    /// entrada en que lo tenian.
    pub fn set_frame_restores(&mut self, page: PageId, mut frames: Vec<SavedFrame>) {
        frames.truncate(MAX_RESTORES);
        if let Some(p) = self.pages.get_mut(&page) {
            p.tree.restores.next = frames;
        }
    }

    /// Se borraron datos del perfil: lo que faltaba por poner en marcos de una direccion que cumple
    /// `goes` ya no se pone.
    pub fn drop_frame_restores(&mut self, incognito: bool, goes: impl Fn(&Url) -> bool) {
        for p in self.pages.values_mut().filter(|p| p.net.incognito == incognito) {
            let kept = |f: &SavedFrame| !Url::parse(&f.shown.url).is_ok_and(|u| goes(&u));
            p.tree.restores.pending.retain(kept);
            p.tree.restores.next.retain(kept);
        }
    }

    /// El lugar del marco, y la pagina de su pestana; `None` si el o uno de los que lo contienen lo
    /// inserto un script.
    pub(crate) fn frame_spot(&self, frame: FrameId) -> Option<(PageId, Arc<Place>)> {
        let mine = self.frames.get(&frame)?;
        // En el de la pestana no hace falta: solo se pone nada si vuelve a la direccion de la
        // entrada, que puede no ser la que tenia al aparecer el marco (`pushState`).
        let parent = match self.frame_of(mine.parent) {
            Some(_) => self.pages.get(&mine.parent)?.ctx.as_ref()?.url.without_fragment().to_string(),
            None => String::new(),
        };
        let (mut at, mut path) = (mine, Vec::new());
        loop {
            if !at.parsed || path.len() == MAX_DEPTH {
                return None;
            }
            path.push(at.ordinal);
            match self.frame_of(at.parent) {
                Some((_, above)) => at = above,
                None => break,
            }
        }
        path.reverse();
        Some((at.parent, Arc::new(Place::new(path, &mine.name, parent))))
    }

    /// El marco recien creado tenia algo en la entrada a la que vuelve la pestana: carga eso, una
    /// sola vez, en vez de lo que declara. Lo que no viene de la red (`srcdoc`, `blob:`, el blanco)
    /// o llego de un POST lo pone el documento como siempre.
    pub(crate) fn restore_new_frame(&mut self, frame: FrameId) -> bool {
        let Some((top, place)) = self.frame_spot(frame) else { return false };
        let Some(p) = self.pages.get_mut(&top) else { return false };
        let Some(i) = p.tree.restores.pending.iter().position(|s| s.place == place) else { return false };
        let saved = p.tree.restores.pending.remove(i);
        if !matches!(saved.shown.source, FrameSource::Url(_)) || Url::parse(&saved.shown.url).is_err() {
            return false;
        }
        self.frame_load_entry(frame, &saved.shown, saved.view);
        true
    }
}
