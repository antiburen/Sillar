//! Las entradas de los marcos en la sesion guardada: de cada entrada de arriba, por cuantos
//! estados pasaron sus marcos, para que al restaurar sigan como en Chrome.
//!
//! Solo va lo que puede volver a ponerse en otro documento de arriba: documentos de la red en
//! marcos escritos en el HTML, con quien los pidio. Nunca lo que llego de un POST ni lo que una
//! pagina escribio en el marco, ni nada de los sitios cuyos datos se borran al salir.

use super::{FrameItem, Subframes, run_of};
use crate::app::tab::Tab;
use crate::profile::{SessionFrame, SessionFrames};
use crate::session_store::{asked_for_disk, asked_from};
use sillar_host::frame_entries::{MAX_RESTORES, Place};
use sillar_host::frame_forms::MAX_DEPTH;
use sillar_host::{FrameShown, FrameSource};
use sillar_protocol::wire::MAX_LIST;
use sillar_protocol::{Bytes, FrameId, limits};
use sillar_url::Url;
use std::sync::Arc;

/// Estados de los marcos que se guardan a cada lado de la entrada (como Chrome).
const SAVED_STEPS: usize = 6;
/// Numeros de documento de lo restaurado: no son los de ninguna pagina.
const RESTORED: u64 = 1 << 62;
/// Columnas apartadas que puede usar lo restaurado de una entrada: las de cada una, las suyas.
const COLUMNS: usize = (2 * SAVED_STEPS + 1) * MAX_RESTORES;

/// Una entrada guardada de la que puede haber marcos que guardar.
pub(crate) struct Wanted<'a> {
    pub tab: &'a Tab,
    /// Su posicion en las de la pestana y a cuantas guardadas esta de la actual.
    pub at: usize,
    pub far: u32,
    /// Lo que se escribira, aun sin estados.
    pub saved: SessionFrames,
}

/// Lo que se guarda de los marcos sin pasar de `room` bytes: antes lo de la entrada actual de cada
/// pestana y despues lo de sus lados. Lo que no quepa se queda sin marcos; las entradas de arriba
/// no dependen de esto.
pub(crate) fn frames_for_disk(mut wanted: Vec<Wanted<'_>>, mut room: usize, forgotten: &dyn Fn(&str) -> bool) -> Vec<SessionFrames> {
    wanted.sort_by_key(|w| w.far);
    let mut out = Vec::new();
    for w in wanted {
        if out.len() == MAX_LIST {
            break;
        }
        let Some((steps, current)) = run_for_disk(w.tab, w.at, &mut room, forgotten) else { continue };
        out.push(SessionFrames { steps, current, ..w.saved });
    }
    out
}

/// Los marcos de las entradas que comparten el documento de arriba de la entrada `at`, y cual es
/// la suya; `None` si no hay nada que guardar. `room`: lo que queda del tope.
fn run_for_disk(tab: &Tab, at: usize, room: &mut usize, forgotten: &dyn Fn(&str) -> bool) -> Option<(Vec<Vec<SessionFrame>>, u32)> {
    let gone = |url: &str| Url::parse(url).ok().is_some_and(|u| u.host_str().is_some_and(forgotten));
    if tab.entries[at].url.host_str().is_some_and(forgotten) {
        return None;
    }
    let run = run_of(&tab.entries, at);
    let first = run.start.max(at.saturating_sub(SAVED_STEPS));
    let last = run.end.min(at + SAVED_STEPS + 1);
    let mut docs = Vec::new();
    let mut steps = Vec::new();
    let mut size = 0;
    // Las direcciones de un periodo borrado que siguen a la vista: tampoco van como las de quien
    // contiene a otro marco.
    let columns = tab.entries[run].iter().flat_map(|e| &e.state.subframes.0);
    let hidden: Vec<&str> = columns.filter(|(_, item)| item.memory_only).map(|(_, item)| item.url.as_str()).collect();
    for entry in &tab.entries[first..last] {
        let mut step = Vec::new();
        for (_, item) in entry.state.subframes.0.iter().take(MAX_RESTORES) {
            let (Some(place), FrameSource::Url(asked)) = (&item.place, &item.source) else { continue };
            if item.memory_only || hidden.contains(&place.parent.as_str()) || gone(&item.url) || gone(&item.origin) || gone(&place.parent) {
                continue;
            }
            let doc = docs.iter().position(|d| *d == item.doc).unwrap_or_else(|| {
                docs.push(item.doc);
                docs.len() - 1
            });
            let state = |s: &[u8]| Bytes(if item.no_store || item.origin == "null" { Vec::new() } else { s.to_vec() });
            let saved = SessionFrame {
                path: place.path.clone(),
                name: place.name.clone(),
                parent: place.parent.clone(),
                doc: doc as u32,
                url: item.url.clone(),
                origin: item.origin.clone(),
                key: item.key.clone(),
                id: item.id.clone(),
                state: state(&item.state),
                history_state: state(&item.history_state),
                asked: asked_for_disk(asked, forgotten),
                visited: item.visited,
            };
            size += size_of(&saved);
            step.push(saved);
        }
        steps.push(step);
    }
    if steps.iter().all(Vec::is_empty) || size > *room {
        return None;
    }
    *room -= size;
    Some((steps, (at - first) as u32))
}

/// Lo que ocupa en el archivo, por encima.
fn size_of(f: &SessionFrame) -> usize {
    let asked = f.asked.initiator.as_ref().map_or(0, String::len) + f.asked.referrer.as_ref().map_or(0, String::len);
    let texts = [&f.name, &f.parent, &f.url, &f.origin, &f.key, &f.id].iter().map(|t| t.len() + 4).sum::<usize>();
    32 + 4 * f.path.len() + texts + f.state.0.len() + f.history_state.0.len() + asked
}

/// Las columnas de cada uno de los estados guardados de la entrada numero `run` de la pestana: sus
/// documentos y sus columnas no son los de otra. Lo que no quepa en los topes de ahora se deja
/// fuera.
pub(crate) fn run_from_disk(steps: &[Vec<SessionFrame>], run: usize) -> Vec<Subframes> {
    let mut frames: Vec<Place> = Vec::new();
    let mut columns = Vec::new();
    for step in steps.iter().take(2 * SAVED_STEPS + 1) {
        let mut subframes = Subframes::default();
        for f in step.iter().take(MAX_RESTORES) {
            let fits = !f.path.is_empty()
                && f.path.len() <= MAX_DEPTH
                && f.name.len() <= limits::MAX_WINDOW_NAME
                && [&f.url, &f.parent, &f.origin].iter().all(|u| u.len() <= limits::MAX_URL)
                && [&f.key, &f.id].iter().all(|k| k.len() <= limits::MAX_HISTORY_KEY)
                && [&f.state, &f.history_state].iter().all(|s| s.0.len() <= limits::MAX_HISTORY_STATE);
            if !fits {
                continue;
            }
            let place = Place { path: f.path.clone(), name: f.name.clone(), parent: f.parent.clone() };
            let number = frames.iter().position(|p| *p == place).unwrap_or_else(|| {
                frames.push(place.clone());
                frames.len() - 1
            });
            let shown = FrameShown {
                doc: RESTORED | (run as u64) << 32 | u64::from(f.doc),
                url: f.url.clone(),
                origin: f.origin.clone(),
                source: FrameSource::Url(Arc::new(asked_from(&f.asked))),
                key: f.key.clone(),
                id: f.id.clone(),
                no_store: false,
                visited: f.visited,
            };
            let item = FrameItem::new(shown, f.state.0.clone(), f.history_state.0.clone(), Some(Arc::new(place)));
            subframes.set(super::volver::aside((run * COLUMNS + number) as FrameId), Arc::new(item));
        }
        columns.push(subframes);
    }
    columns
}
