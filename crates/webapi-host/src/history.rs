//! Historial de sesion como lo ve un documento (`history` y Navigation API): las entradas
//! contiguas de su origen y cual es la actual. La verdad la tiene el navegador; esta copia
//! sigue lo que hace el propio documento y se sustituye en cada recorrido.

/// Lo mas que ocupa serializado un estado (`history.state` o el de la Navigation API).
pub const MAX_STATE_BYTES: usize = 1 << 20;
/// Entradas que se guardan en la copia del documento.
pub const MAX_ENTRIES: usize = 200;
/// Tope de `history.length`, como Chrome.
pub const MAX_LENGTH: u32 = 50;
/// [`HistoryList::kind`] de un aviso que solo trae la longitud y la posicion: otro documento de
/// la pestana anadio o recorrio entradas.
pub const LENGTH_ONLY: u8 = 4;
/// [`HistoryList::kind`] de una lista que el navegador manda sin haber recorrido nada: quito
/// entradas, o no puede hacer el recorrido pedido (la clave de `from`).
pub const SYNC: u8 = 5;

/// Una entrada que la pagina puede ver en `navigation.entries()`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryEntry {
    pub key: String,
    pub id: String,
    pub url: String,
    pub same_document: bool,
    /// Estado de la Navigation API serializado (vacio: `undefined`).
    pub state: Vec<u8>,
}

/// Lo que el navegador dice del historial al cargar un documento o al recorrerlo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryList {
    /// Vacia: el documento no ve entradas (origen opaco, marco).
    pub entries: Vec<HistoryEntry>,
    pub current: u32,
    /// Entradas de la pestaña por delante de la actual, y `history.length`.
    pub position: u32,
    pub length: u32,
    /// `history.state` de la entrada actual, serializado (vacio: `null`).
    pub history_state: Vec<u8>,
    /// `navigation.activation`: de donde se venia (si era del mismo origen) y como (0 `push`,
    /// 1 `replace`, 2 `reload`, 3 `traverse`). O [`LENGTH_ONLY`] o [`SYNC`].
    pub from: Option<HistoryEntry>,
    pub kind: u8,
}

/// `navigation.activation` de un documento: fija desde que se cargo.
#[derive(Clone, Debug)]
pub struct Activation {
    pub entry: HistoryEntry,
    pub from: Option<HistoryEntry>,
    pub kind: u8,
}

/// Como se deja el documento por otro y, si puede saberlo, a que entrada se va (`pageswap`).
pub type Swap = (u8, Option<HistoryEntry>);

/// Una entrada con su `history.state`.
#[derive(Clone, Debug, Default)]
pub struct HistorySlot {
    pub entry: HistoryEntry,
    pub history_state: Vec<u8>,
}

/// La copia del historial de un documento.
#[derive(Clone, Debug)]
pub struct SessionHistory {
    slots: Vec<HistorySlot>,
    current: usize,
    /// Entradas de la pestaña anteriores a la primera de `slots`.
    before: u32,
    length: u32,
    /// Sube con cada cambio de las entradas.
    version: u64,
    activation: Option<Activation>,
    /// Lo que el navegador dijo de por donde se va el documento, hasta que se le avisa.
    pub swap: Option<Swap>,
}

impl Default for SessionHistory {
    fn default() -> SessionHistory {
        let slot = HistorySlot { entry: HistoryEntry { same_document: true, ..Default::default() }, history_state: Vec::new() };
        SessionHistory { slots: vec![slot], current: 0, before: 0, length: 1, version: 1, activation: None, swap: None }
    }
}

impl SessionHistory {
    pub fn slots(&self) -> &[HistorySlot] {
        &self.slots
    }

    pub fn current_index(&self) -> usize {
        self.current
    }

    pub fn current(&self) -> &HistorySlot {
        &self.slots[self.current]
    }

    pub fn length(&self) -> u32 {
        self.length
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn activation(&self) -> Option<&Activation> {
        self.activation.as_ref()
    }

    /// El documento vuelve de la cache de ida y vuelta, desde `from`: `navigation.activation`
    /// pasa a decirlo.
    pub fn reactivate(&mut self, entry: HistoryEntry, from: Option<HistoryEntry>) {
        // La copia que el documento tiene de su entrada puede ser mas nueva.
        let entry = self.slots.iter().find(|s| s.entry.id == entry.id).map_or(entry, |s| s.entry.clone());
        self.activation = Some(Activation { entry, from, kind: 3 });
        self.version += 1;
    }

    /// Posicion en la pestaña de la entrada actual.
    pub fn position(&self) -> u32 {
        self.before + self.current as u32
    }

    /// Longitud que dice el navegador sin entradas (marcos, origenes opacos).
    pub fn set_length(&mut self, length: u32) {
        self.length = length.clamp(1, MAX_LENGTH);
        self.before = self.length - 1 - (self.current as u32).min(self.length - 1);
    }

    /// Empieza con `entry` como unica entrada (hasta que el navegador diga otra cosa).
    pub fn start(&mut self, entry: HistoryEntry) {
        self.slots = vec![HistorySlot { entry, history_state: Vec::new() }];
        (self.current, self.before, self.length) = (0, 0, 1);
        self.version += 1;
    }

    /// Una entrada nueva detras de la actual: las de delante desaparecen.
    pub fn push(&mut self, entry: HistoryEntry, history_state: Vec<u8>) {
        self.version += 1;
        self.slots.truncate(self.current + 1);
        self.slots.push(HistorySlot { entry, history_state });
        self.current += 1;
        if self.slots.len() > MAX_ENTRIES {
            self.slots.remove(0);
            self.current -= 1;
            self.before += 1;
        }
        self.length = (self.position() + 1).min(MAX_LENGTH);
    }

    /// Sustituye la entrada actual, que conserva su clave.
    pub fn replace(&mut self, mut entry: HistoryEntry, history_state: Vec<u8>) {
        self.version += 1;
        let slot = &mut self.slots[self.current];
        entry.key = std::mem::take(&mut slot.entry.key);
        *slot = HistorySlot { entry, history_state };
    }

    /// `navigation.updateCurrentEntry`.
    pub fn set_state(&mut self, state: Vec<u8>) {
        self.version += 1;
        self.slots[self.current].entry.state = state;
    }

    /// Lo que dice el navegador. Sin entradas solo cambian la longitud y el `history.state`.
    pub fn load(&mut self, list: HistoryList) {
        if list.kind == LENGTH_ONLY {
            self.length = list.length.clamp(1, MAX_LENGTH);
            self.before = list.position.saturating_sub(self.current as u32);
            return;
        }
        // Si el documento ya cambio de entrada, la lista es vieja: llegara otra.
        let current = list.current as usize;
        if list.kind == SYNC && list.entries.get(current).is_none_or(|e| e.id != self.slots[self.current].entry.id) {
            self.length = list.length.clamp(1, MAX_LENGTH);
            self.before = list.position.saturating_sub(self.current as u32);
            return;
        }
        self.version += 1;
        if list.kind != SYNC
            && self.activation.is_none()
            && let Some(entry) = list.entries.get(list.current as usize)
        {
            self.activation = Some(Activation { entry: entry.clone(), from: list.from.clone(), kind: list.kind });
        }
        if current >= list.entries.len() || list.entries.len() > MAX_ENTRIES {
            self.set_length(list.length);
            self.slots[self.current].history_state = list.history_state;
            return;
        }
        self.slots = list.entries.into_iter().map(|entry| HistorySlot { entry, history_state: Vec::new() }).collect();
        self.current = current;
        self.slots[current].history_state = list.history_state;
        self.before = list.position.saturating_sub(current as u32);
        self.length = list.length.clamp(1, MAX_LENGTH);
    }

    /// Sin navegador que lo cuente (pruebas del motor): la entrada `index` de este documento.
    pub fn traverse_in_document(&mut self, index: u32) {
        let first = self.slots.iter().position(|s| s.entry.same_document).unwrap_or(0);
        let at = first + index as usize;
        if self.slots.get(at).is_some_and(|s| s.entry.same_document) {
            self.current = at;
            self.version += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str) -> HistoryEntry {
        HistoryEntry { key: key.into(), id: key.into(), url: key.into(), same_document: true, state: Vec::new() }
    }

    #[test]
    fn push_drops_forward_entries_and_replace_keeps_the_key() {
        let mut h = SessionHistory::default();
        h.push(entry("a"), vec![1]);
        h.push(entry("b"), vec![2]);
        assert_eq!((h.length(), h.current_index()), (3, 2));
        h.traverse_in_document(1);
        assert_eq!(h.current().history_state, [1]);
        h.replace(entry("c"), Vec::new());
        assert_eq!((h.current().entry.key.as_str(), h.current().entry.url.as_str()), ("a", "c"));
        h.push(entry("d"), Vec::new());
        assert_eq!((h.slots().len(), h.length()), (3, 3));
    }

    #[test]
    fn a_synced_list_applies_only_to_the_entry_the_document_is_on() {
        let mut h = SessionHistory::default();
        h.start(entry("a"));
        h.push(entry("b"), vec![]);
        h.push(entry("c"), vec![]);
        let list = |id: &str| HistoryList { entries: vec![entry(id)], length: 2, position: 1, kind: SYNC, ..Default::default() };
        // De una entrada que el documento ya dejo: solo la longitud.
        h.load(list("b"));
        assert_eq!((h.slots().len(), h.length(), h.activation().is_none()), (3, 2, true));
        h.load(list("c"));
        assert_eq!((h.slots().len(), h.current().entry.key.as_str(), h.activation().is_none()), (1, "c", true));
    }

    #[test]
    fn a_length_only_notice_keeps_the_entries_and_their_state() {
        let mut h = SessionHistory::default();
        h.push(entry("a"), vec![1]);
        let version = h.version();
        h.load(HistoryList { position: 6, length: 8, kind: LENGTH_ONLY, ..Default::default() });
        assert_eq!((h.length(), h.position(), h.current_index(), h.version()), (8, 6, 1, version));
        assert_eq!((h.current().entry.key.as_str(), h.current().history_state.as_slice()), ("a", [1u8].as_slice()));
    }

    #[test]
    fn length_counts_the_whole_tab_and_is_capped() {
        let mut h = SessionHistory::default();
        h.load(HistoryList { entries: vec![entry("a")], current: 0, position: 7, length: 9, ..Default::default() });
        h.push(entry("b"), Vec::new());
        assert_eq!((h.position(), h.length()), (8, 9));
        for i in 0..300 {
            h.push(entry(&i.to_string()), Vec::new());
        }
        assert_eq!((h.slots().len(), h.length()), (MAX_ENTRIES, MAX_LENGTH));
    }
}
