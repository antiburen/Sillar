//! El historial conjunto de la pestana: las entradas que anaden los marcos al cambiar dentro de
//! su documento (`pushState`, `replaceState`, fragmentos).
//!
//! Una entrada asi repite lo del documento de arriba y cambia en que estado esta un marco
//! ([`Subframes`]). Cada documento ve solo su columna: el de arriba, sus entradas sin las
//! repetidas; un marco, las suyas. Todo lo que dice un renderer de su marco es entrada hostil:
//! no puede hacer crecer el historial sin fin ni sacar de el las entradas del usuario.

use super::{Entries, EntryState, MAX_VIEW};
use crate::app::App;
use crate::app::tab::{Entry, Tab};
use rsm_host::{FrameChange, FrameDoc};
use rsm_protocol::{Bytes, HistoryItem, HistoryView};
use rsm_url::Url;
use std::ops::Range;
use std::sync::Arc;

/// Marcos cuyo estado se apunta en una entrada; lo que hagan los demas no crea entrada.
const MAX_SUBFRAMES: usize = 32;
/// Entradas que los marcos de un documento pueden anadir a la vez (lo que Chrome guarda en total).
const MAX_FRAME_ENTRIES: usize = 50;
/// `HistoryList::kind` de una lista mandada sin recorrido (ver `rsm-webapi-host`, `history::SYNC`).
const SYNC: u32 = 5;
/// Entradas sin nada que cambiar que un atras o adelante salta de una vez.
const MAX_SKIPPED: usize = MAX_FRAME_ENTRIES;

/// El estado de un marco en una entrada: su columna.
#[derive(Debug, Default)]
pub struct FrameItem {
    pub key: String,
    pub id: String,
    pub url: String,
    pub state: Vec<u8>,
    pub history_state: Vec<u8>,
}

impl FrameItem {
    fn same(&self, other: &FrameItem) -> bool {
        self.key == other.key && self.id == other.id
    }

    fn size(&self) -> usize {
        self.url.len() + self.state.len() + self.history_state.len()
    }

    fn view(&self) -> HistoryItem {
        let (key, id, url, state) = (self.key.clone(), self.id.clone(), self.url.clone(), Bytes(self.state.clone()));
        HistoryItem { key, id, url, same_document: true, state }
    }
}

/// Las columnas de una entrada: las de los marcos que han cambiado dentro de su documento. Las
/// entradas que no tocan un marco comparten la suya.
#[derive(Clone, Debug, Default)]
pub struct Subframes(Vec<(FrameDoc, Arc<FrameItem>)>);

impl Subframes {
    fn get(&self, frame: FrameDoc) -> Option<&Arc<FrameItem>> {
        self.0.iter().find(|(f, _)| *f == frame).map(|(_, item)| item)
    }

    /// Falso si no cabe otro marco.
    fn set(&mut self, frame: FrameDoc, item: Arc<FrameItem>) -> bool {
        match self.0.iter().position(|(f, _)| *f == frame) {
            Some(i) => self.0[i].1 = item,
            None if self.0.len() < MAX_SUBFRAMES => self.0.push((frame, item)),
            None => return false,
        }
        true
    }

    pub(super) fn size(&self) -> usize {
        self.0.iter().map(|(_, item)| item.size()).sum()
    }
}

/// Las dos entradas tienen el mismo estado del documento de arriba: solo cambian sus marcos.
pub(crate) fn same_item(a: &Entry, b: &Entry) -> bool {
    a.state.group != 0 && a.state.group == b.state.group && !a.state.key.is_empty() && a.state.key == b.state.key && a.state.id == b.state.id
}

/// Las entradas seguidas que comparten el estado de arriba de la entrada `at`.
pub(crate) fn run_of(entries: &[Entry], at: usize) -> Range<usize> {
    let (mut low, mut high) = (at, at + 1);
    while low > 0 && same_item(&entries[low - 1], &entries[at]) {
        low -= 1;
    }
    while high < entries.len() && same_item(&entries[high], &entries[at]) {
        high += 1;
    }
    low..high
}

/// Las entradas como las ve el documento de arriba: de cada tramo que solo cambia en sus marcos,
/// una (la `at`, en el suyo).
pub(crate) fn top_entries(entries: &[Entry], at: usize) -> Vec<usize> {
    let mut out: Vec<usize> = Vec::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        match out.last_mut() {
            Some(last) if same_item(&entries[*last], e) => {
                if i == at {
                    *last = i;
                }
            }
            _ => out.push(i),
        }
    }
    out
}

/// Las entradas seguidas del documento de arriba de la entrada `at`.
fn document_of(entries: &[Entry], at: usize) -> Range<usize> {
    let doc = entries[at].doc;
    let same = |e: &Entry| doc.is_some() && e.doc == doc;
    let low = at - entries[..at].iter().rev().take_while(|e| same(e)).count();
    let high = at + 1 + entries[at + 1..].iter().take_while(|e| same(e)).count();
    low..high
}

/// Las entradas de `gone` pierden las columnas de sus marcos, que ya no estan, y de cada tramo
/// que solo cambiaba en ellas queda una.
pub(super) fn collapse(entries: &mut Entries, index: &mut Option<usize>, gone: impl Fn(&Entry) -> bool) {
    let Some(at) = *index else { return };
    let mut keep = top_entries(entries, at);
    for (i, e) in entries.iter().enumerate() {
        if !gone(e) && keep.binary_search(&i).is_err() {
            keep.insert(keep.partition_point(|&k| k < i), i);
        }
    }
    for e in entries.iter_mut().filter(|e| gone(e)) {
        e.state.subframes = Subframes::default();
        e.state.frame_skip = false;
    }
    if keep.len() == entries.len() {
        return;
    }
    let mut i = 0;
    entries.retain(|_| {
        i += 1;
        keep.binary_search(&(i - 1)).is_ok()
    });
    *index = keep.binary_search(&at).ok();
}

/// Lo que hay que decirle al documento de un marco para recorrer a otra entrada.
pub struct FrameRestore {
    pub frame: FrameDoc,
    pub url: Url,
    /// La posicion de la entrada entre las de su documento.
    pub index: u32,
    pub view: HistoryView,
}

impl Tab {
    /// Un marco del documento actual cambio dentro del suyo: entrada nueva o sustituida. Falso si
    /// no es del documento actual.
    pub fn frame_changed(&mut self, frame: FrameDoc, change: FrameChange) -> Option<Vec<FrameDoc>> {
        let at = self.index.filter(|&i| i < self.entries.len())?;
        if self.entries[at].doc.is_none_or(|d| Some(d.0) != self.page) {
            return None;
        }
        let document = document_of(&self.entries, at);
        let known = self.entries[at].state.subframes.get(frame).cloned();
        let left = change.left;
        let base = known.clone().unwrap_or_else(|| {
            let (key, id, url) = (left.key, left.id, left.url);
            Arc::new(FrameItem { key, id, url, ..Default::default() })
        });
        // Las entradas del documento que aun no tenian columna de este marco estaban como el.
        for i in document.clone() {
            if self.entries[i].state.subframes.get(frame).is_none() && !self.entries[i].state.subframes.set(frame, base.clone()) {
                return None;
            }
        }
        // Sin sitio se sustituye: el marco, que anadio, recibe la lista que queda.
        let full = !change.replace && !self.may_add_frame_entry(&document, at);
        let replace = change.replace || full;
        let key = if replace { base.key.clone() } else { change.key };
        let item = Arc::new(FrameItem { key, id: change.id, url: change.url, state: change.state, history_state: change.history_state });
        if replace {
            // Las entradas que compartian el estado sustituido ven el nuevo.
            for i in document {
                if self.entries[i].state.subframes.get(frame).is_some_and(|old| old.same(&base)) {
                    self.entries[i].state.subframes.set(frame, item.clone());
                }
            }
            self.trim_states();
            return Some(full.then_some(frame).into_iter().collect());
        }
        // Los otros marcos con entradas por delante, que se cortan.
        let cut: Vec<FrameDoc> = self.frames_ahead().into_iter().filter(|&f| f != frame).collect();
        let mut entry = self.entries[at].clone();
        entry.state.subframes.set(frame, item);
        entry.state.visited = crate::profile::now();
        entry.state.frame_skip = false;
        // Una entrada no saltable por gesto del usuario: la siguiente que anada un marco sin otro
        // deja fuera de atras y adelante la que abandona, y ningun gesto posterior la devuelve.
        if !std::mem::take(&mut self.frame_gesture) {
            self.entries[at].state.frame_skip = true;
        }
        self.entries.truncate(at + 1);
        self.entries.push(entry);
        self.index = Some(at + 1);
        self.drop_frame_entries(document.start);
        self.trim_states();
        Some(cut)
    }

    /// Los marcos que estan en otra cosa en alguna entrada de delante del mismo documento: cortarlas
    /// cambia su lista.
    pub fn frames_ahead(&self) -> Vec<FrameDoc> {
        let mut frames = Vec::new();
        let Some((at, here)) = self.index.and_then(|i| Some((i, self.entries.get(i)?))) else { return frames };
        for e in self.entries.iter().skip(at + 1).take_while(|e| e.doc == here.doc) {
            for (frame, item) in &e.state.subframes.0 {
                if !frames.contains(frame) && here.state.subframes.get(*frame).is_some_and(|now| !now.same(item)) {
                    frames.push(*frame);
                }
            }
        }
        frames
    }

    /// La lista que se manda a un documento sin que haya recorrido nada: a `frame`, o al de arriba.
    /// `refused`: la clave de un recorrido que no se puede hacer. Una clave que no existe, de otro o
    /// ya quitada se contesta igual, con lo que el documento puede ver.
    pub fn sync_view(&self, frame: Option<FrameDoc>, refused: Option<String>) -> Option<HistoryView> {
        let at = self.index.filter(|&i| i < self.entries.len())?;
        let mut view = match frame {
            // Sin columna no hay entradas suyas que contarle.
            Some(f) => self.frame_view(f, at).unwrap_or_default(),
            None => self.history_view_at(at),
        };
        let (position, length) = self.joint_place()?;
        (view.position, view.length, view.kind, view.scroll) = (position, length, SYNC, None);
        view.from = refused.map(|key| HistoryItem { key, id: String::new(), url: String::new(), same_document: false, state: Bytes(Vec::new()) });
        Some(view)
    }

    /// Si un marco puede anadir una entrada sin sacar ninguna del usuario.
    fn may_add_frame_entry(&self, document: &Range<usize>, at: usize) -> bool {
        // Sin gesto no corta lo de delante si ahi hay algo mas que marcos.
        let user_ahead = (at + 1..self.entries.len()).any(|i| !same_item(&self.entries[i - 1], &self.entries[i]));
        if user_ahead && !self.frame_gesture {
            return false;
        }
        // Sin sitio, solo puede quitar entradas de marcos de este documento.
        self.entries.len() < self.max_entries || (document.start + 1..=at).any(|i| same_item(&self.entries[i - 1], &self.entries[i]))
    }

    /// Las entradas de marcos del documento que empieza en `first` que pasan del tope: antes las
    /// saltables y las mas antiguas, nunca la actual ni la que se acaba de dejar.
    fn drop_frame_entries(&mut self, first: usize) {
        loop {
            let Some(at) = self.index else { return };
            let repeats: Vec<usize> = (first + 1..=at).filter(|&i| same_item(&self.entries[i - 1], &self.entries[i])).collect();
            if repeats.len() <= MAX_FRAME_ENTRIES && self.entries.len() <= self.max_entries {
                return;
            }
            let old = || repeats.iter().copied().filter(|&i| i + 1 < at);
            let skipped = old().find(|&i| self.entries[i].state.skip || self.entries[i].state.frame_skip);
            let Some(gone) = skipped.or_else(|| old().next()) else { return };
            self.entries.remove(gone);
            self.index = Some(at - 1);
        }
    }

    /// La entrada (de las del documento actual) a la que lleva un recorrido que pide el marco por
    /// su `key`: la mas cercana que la tiene.
    pub fn frame_entry_with_key(&self, frame: FrameDoc, key: &str) -> Option<usize> {
        let at = self.index?;
        let document = document_of(&self.entries, at);
        document.filter(|&i| self.entries[i].state.subframes.get(frame).is_some_and(|item| item.key == key)).min_by_key(|&i| i.abs_diff(at))
    }

    /// Lo que ve el documento de `frame` estando en la entrada `at`; `None` si no tiene columna.
    pub(crate) fn frame_view(&self, frame: FrameDoc, at: usize) -> Option<HistoryView> {
        let current = self.entries.get(at)?.state.subframes.get(frame)?;
        let (mut items, mut used): (Vec<&Arc<FrameItem>>, usize) = (Vec::new(), 0);
        let mut now = 0;
        for i in document_of(&self.entries, at) {
            let Some(item) = self.entries[i].state.subframes.get(frame) else { continue };
            if items.last().is_none_or(|last| !last.same(item)) {
                // Lo que no quepa en el mensaje, de lo mas lejano de delante.
                used += item.size();
                if used > MAX_VIEW && i > at {
                    break;
                }
                items.push(item);
            }
            if i == at {
                now = items.len() - 1;
            }
        }
        Some(HistoryView {
            entries: items.iter().map(|item| item.view()).collect(),
            current: now as u32,
            position: at as u32,
            length: self.entries.len().clamp(1, 50) as u32,
            history_state: Bytes(current.history_state.clone()),
            kind: 3,
            ..Default::default()
        })
    }

    /// Los marcos que cambian al ir de la entrada `from` a `to`, del mismo documento. `alive`: su
    /// documento sigue en la pagina.
    pub fn frame_restores(&self, from: usize, to: usize, alive: impl Fn(FrameDoc) -> bool) -> Vec<FrameRestore> {
        let (Some(a), Some(b)) = (self.entries.get(from), self.entries.get(to)) else { return Vec::new() };
        if a.doc.is_none() || a.doc != b.doc {
            return Vec::new();
        }
        let changed = |(frame, item): &(FrameDoc, Arc<FrameItem>)| {
            let moves = a.state.subframes.get(*frame).is_some_and(|old| !old.same(item)) && alive(*frame);
            let view = moves.then(|| self.frame_view(*frame, to)).flatten()?;
            Some(FrameRestore { frame: *frame, url: Url::parse(&item.url).ok()?, index: view.current, view })
        };
        b.state.subframes.0.iter().filter_map(changed).collect()
    }

    /// Las entradas que ve la pagina (ver [`top_entries`]) a `around` como mucho de la actual.
    pub(crate) fn places_around(&self, around: usize) -> Vec<usize> {
        let Some(at) = self.index.filter(|&i| i < self.entries.len()) else { return Vec::new() };
        let places = top_entries(&self.entries, at);
        let here = places.partition_point(|&i| i < at);
        places.into_iter().skip(here.saturating_sub(around)).take(here.min(around) + 1 + around).collect()
    }

    /// Si `history.go(delta)` no deja el documento actual.
    pub fn stays_in_document(&self, delta: i32) -> bool {
        let j = self.index.and_then(|i| usize::try_from(i as i64 + i64::from(delta)).ok());
        j.filter(|_| delta != 0).is_some_and(|j| self.same_document_index(j).is_some())
    }

    /// `to`, o mas alla si ir a ella no cambia nada (su marco ya no esta). No sale del documento
    /// de arriba por ese motivo: en el ultimo caso se queda en su entrada mas lejana.
    fn past_unchanged(&self, to: usize, user: bool, alive: impl Fn(FrameDoc) -> bool) -> usize {
        let Some(from) = self.index.filter(|&i| i != to && to < self.entries.len()) else { return to };
        let step: isize = if to > from { 1 } else { -1 };
        let unchanged =
            |j: usize| self.entries[j].doc.is_some() && same_item(&self.entries[from], &self.entries[j]) && self.frame_restores(from, j, &alive).is_empty();
        let mut at = to;
        for _ in 0..MAX_SKIPPED {
            if !unchanged(at) {
                break;
            }
            let mut next = at.checked_add_signed(step);
            while let Some(n) = next
                && user
                && self.entries.get(n).is_some_and(|e| e.state.skip || e.state.frame_skip)
            {
                next = n.checked_add_signed(step);
            }
            let Some(n) = next.filter(|&n| n < self.entries.len() && self.entries[n].doc == self.entries[from].doc) else { break };
            at = n;
        }
        at
    }

    /// Recorrer entre entradas que solo cambian en marcos no cambia lo de arriba: la de destino
    /// toma lo que la pagina tiene ahora.
    fn carry_top(&mut self, from: usize, to: usize) {
        if self.entries.get(from).zip(self.entries.get(to)).is_some_and(|(a, b)| same_item(a, b)) {
            self.copy_top(from, to);
        }
    }

    /// La entrada a la que se va de verdad al pedir `to` y, si ir a ella solo cambia marcos, desde
    /// cual: entonces se pasa con [`Self::move_frames`], sin tocar el documento de arriba.
    pub fn plan_traversal(&self, to: usize, user: bool, alive: impl Fn(FrameDoc) -> bool) -> (usize, Option<usize>) {
        let to = self.past_unchanged(to, user, alive);
        let only_frames = |from: usize| same_item(&self.entries[from], &self.entries[to]) && self.same_document_index(to).is_some();
        (to, self.index.filter(|&from| to < self.entries.len() && only_frames(from)))
    }

    /// Pasa de la entrada `from` a `to`, que solo cambian en marcos (ver [`Self::frame_restores`]).
    pub fn move_frames(&mut self, from: usize, to: usize) {
        self.carry_top(from, to);
        self.index = Some(to);
    }

    /// Posicion y longitud del historial conjunto, lo que saben los documentos de la pestana.
    pub fn joint_place(&self) -> Option<(u32, u32)> {
        self.index.map(|at| (at as u32, self.entries.len().clamp(1, 50) as u32))
    }

    /// Lo del documento de arriba de la entrada `from` pasa a la `to`, que sigue con sus marcos.
    pub(crate) fn copy_top(&mut self, from: usize, to: usize) {
        let Some((a, b)) = self.entries.get(from).zip(self.entries.get(to)).filter(|_| from != to) else { return };
        let state = EntryState { subframes: b.state.subframes.clone(), skip: b.state.skip, frame_skip: b.state.frame_skip, ..a.state.clone() };
        let entry = Entry { state, ..a.clone() };
        self.entries[to] = entry;
    }
}

impl App {
    /// Antes de recorrer a la entrada `j`: si solo cambian marcos, se hace aqui. Si no, devuelve a
    /// que entrada ir.
    pub(crate) fn traverse_frames(&mut self, w: usize, t: usize, j: usize, user: bool) -> Option<usize> {
        let (j, from) = self.windows[w].tabs[t].plan_traversal(j, user, |f| self.s.procs.frame_alive(f));
        let Some(from) = from else { return Some(j) };
        self.cancel_nav(w, t);
        let tab = &mut self.windows[w].tabs[t];
        tab.move_frames(from, j);
        tab.loading = false;
        self.restore_frames(w, t, from, j, user);
        self.tell_joint_history(w, t, None);
        self.windows[w].redraw();
        None
    }

    /// Un marco de la pestana cambio dentro de su documento.
    pub(crate) fn frame_entry(&mut self, w: usize, t: usize, frame: FrameDoc, change: FrameChange) {
        if let Some(cut) = self.windows[w].tabs[t].frame_changed(frame, change) {
            self.tell_joint_history(w, t, Some(frame.page));
            cut.into_iter().for_each(|f| self.sync_history(w, t, Some(f), None));
            self.windows[w].damage_strip();
        }
    }

    /// Manda su lista a un documento de la pestana (ver [`Tab::sync_view`]).
    pub(crate) fn sync_history(&mut self, w: usize, t: usize, frame: Option<FrameDoc>, refused: Option<String>) {
        let tab = &self.windows[w].tabs[t];
        let Some(view) = tab.sync_view(frame, refused) else { return };
        let target = frame.map(|f| (f.page, f.doc)).or_else(|| tab.entry().and_then(|e| e.doc));
        if let Some((page, doc)) = target {
            self.s.procs.history_listed(page, doc, view);
        }
    }

    /// `navigation.back`, `forward` o `traverseTo` en un marco.
    pub(crate) fn frame_traverse(&mut self, w: usize, t: usize, frame: FrameDoc, key: &str) {
        let tab = &self.windows[w].tabs[t];
        match tab.index.zip(tab.frame_entry_with_key(frame, key)) {
            Some((at, to)) if to != at => self.go_history(w, t, to as i32 - at as i32, false),
            _ => self.sync_history(w, t, Some(frame), Some(key.to_string())),
        }
    }

    /// Los demas documentos de la pestana se enteran de cuantas entradas hay y en cual esta.
    pub(crate) fn tell_joint_history(&mut self, w: usize, t: usize, except: Option<rsm_protocol::PageId>) {
        let tab = &self.windows[w].tabs[t];
        let Some((page, (at, length))) = tab.page.zip(tab.joint_place()) else { return };
        self.s.procs.joint_history(page, at, length, except);
    }

    /// Los marcos que cambian con el recorrido de la entrada `from` a `to`.
    pub(crate) fn restore_frames(&mut self, w: usize, t: usize, from: usize, to: usize, user: bool) {
        let restores = self.windows[w].tabs[t].frame_restores(from, to, |f| self.s.procs.frame_alive(f));
        for r in restores {
            let by = crate::host::Traversal { user, cancelable: false };
            self.s.procs.restore_same_document(r.frame.page, r.frame.doc, &r.url, r.index, r.view, by);
        }
    }
}

#[cfg(test)]
mod tests;
