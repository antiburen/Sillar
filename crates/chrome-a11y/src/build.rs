//! De lo pintado al arbol.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use sillar_a11y::{NodeData, NodeId, Rect, Role, States, StrKey};

use crate::{Look, Seen};

/// Nodos como mucho: lo que sobre no se ve.
const MAX_NODES: usize = 6000;
/// Bytes de un nombre o un valor.
const MAX_STRING: usize = 2048;

pub struct Built {
    pub nodes: Vec<(NodeId, NodeData)>,
    pub focus: Option<NodeId>,
    pub say: Vec<(u64, String)>,
}

pub struct State<T> {
    /// El id de cada clave, mientras siga saliendo.
    ids: HashMap<u64, NodeId>,
    next: u32,
    targets: HashMap<NodeId, (T, [f32; 4])>,
}

impl<T> Default for State<T> {
    fn default() -> State<T> {
        State { ids: HashMap::new(), next: NodeId::ROOT.0 + 1, targets: HashMap::new() }
    }
}

struct Draft<T> {
    look: Look,
    target: Option<T>,
    rect: [f32; 4],
    /// Un texto suelto.
    text: Option<String>,
    children: Vec<usize>,
}

/// Lo que se va juntando de un grupo abierto.
enum Entry {
    Node(usize),
    Zone(usize),
    Text([f32; 4], String),
}

struct Level {
    node: usize,
    entries: Vec<Entry>,
    /// La ultima zona que admite hijas.
    holder: Option<usize>,
}

fn cut(mut s: String) -> String {
    if s.len() > MAX_STRING {
        let mut end = MAX_STRING;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

fn inside(rect: [f32; 4], of: [f32; 4]) -> bool {
    let (x, y) = (rect[0] + rect[2] / 2.0, rect[1] + rect[3] / 2.0);
    x >= of[0] && x <= of[0] + of[2] && y >= of[1] && y <= of[1] + of[3]
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if a[2] <= 0.0 || a[3] <= 0.0 {
        return b;
    }
    if b[2] <= 0.0 || b[3] <= 0.0 {
        return a;
    }
    let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
    [x, y, (a[0] + a[2]).max(b[0] + b[2]) - x, (a[1] + a[3]).max(b[1] + b[3]) - y]
}

/// Lo que se puede alcanzar con el teclado o usar.
fn usable(role: Role) -> bool {
    use Role as R;
    matches!(
        role,
        R::Button
            | R::Link
            | R::Tab
            | R::MenuItem
            | R::MenuItemCheckbox
            | R::MenuItemRadio
            | R::Option
            | R::Checkbox
            | R::Radio
            | R::Switch
            | R::TextBox
            | R::SearchBox
            | R::PasswordInput
    )
}

/// Cierra un grupo: cada texto va a la zona mas pequena que lo contiene o queda suelto.
fn close<T>(drafts: &mut Vec<Draft<T>>, level: Level) {
    let zones: Vec<usize> = level.entries.iter().filter_map(|e| if let Entry::Zone(i) = e { Some(*i) } else { None }).collect();
    // Las que ya traen nombre no lo completan con sus textos.
    let named: HashSet<usize> = zones.iter().copied().filter(|&i| !drafts[i].look.name.is_empty()).collect();
    let mut children = std::mem::take(&mut drafts[level.node].children);
    for entry in level.entries {
        match entry {
            Entry::Node(i) => children.push(i),
            Entry::Zone(_) => {}
            Entry::Text(rect, text) => {
                let area = |i: &usize| drafts[*i].rect[2] * drafts[*i].rect[3];
                let zone = zones.iter().copied().filter(|&i| inside(rect, drafts[i].rect)).min_by(|a, b| area(a).total_cmp(&area(b)));
                match zone {
                    Some(z) if !named.contains(&z) => {
                        let name = &mut drafts[z].look.name;
                        if name.len() < MAX_STRING && *name != text {
                            if !name.is_empty() {
                                name.push(' ');
                            }
                            name.push_str(&text);
                        }
                    }
                    Some(_) => {}
                    None => {
                        children.push(drafts.len());
                        drafts.push(Draft { look: Look::new(Role::Text, ""), target: None, rect, text: Some(text), children: Vec::new() });
                    }
                }
            }
        }
    }
    drafts[level.node].children = children;
}

impl<T: Clone + PartialEq> State<T> {
    pub fn target(&self, id: NodeId) -> Option<(T, [f32; 4])> {
        self.targets.get(&id).cloned()
    }

    /// Olvida lo montado, sin volver a dar ids ya usados.
    pub fn forget(&mut self) {
        self.ids = HashMap::new();
        self.targets = HashMap::new();
    }

    pub fn build(&mut self, window: Look, seen: Vec<Seen<T>>, focus: Option<&T>, scale: f32) -> Built {
        let root = Draft { look: window, target: None, rect: [0.0; 4], text: None, children: Vec::new() };
        let mut drafts: Vec<Draft<T>> = vec![root];
        let mut levels = vec![Level { node: 0, entries: Vec::new(), holder: None }];
        for s in seen {
            if drafts.len() >= MAX_NODES {
                break;
            }
            let Some(level) = levels.last_mut() else { break };
            match s {
                Seen::Open { look, target } => {
                    let i = drafts.len();
                    drafts.push(Draft { look, target, rect: [0.0; 4], text: None, children: Vec::new() });
                    level.entries.push(Entry::Node(i));
                    levels.push(Level { node: i, entries: Vec::new(), holder: None });
                }
                Seen::Close => {
                    if levels.len() > 1
                        && let Some(done) = levels.pop()
                    {
                        close(&mut drafts, done);
                    }
                }
                Seen::Zone { rect, target, look: Some(look) } => {
                    let i = drafts.len();
                    let holds = look.holds;
                    drafts.push(Draft { look, target, rect, text: None, children: Vec::new() });
                    match level.holder.filter(|&h| !holds && inside(rect, drafts[h].rect)) {
                        Some(h) => drafts[h].children.push(i),
                        None => level.entries.push(Entry::Node(i)),
                    }
                    level.entries.push(Entry::Zone(i));
                    if holds {
                        level.holder = Some(i);
                    }
                }
                Seen::Zone { .. } => {}
                Seen::Text { rect, text } => {
                    if !text.trim().is_empty() {
                        level.entries.push(Entry::Text(rect, cut(text)));
                    }
                }
            }
        }
        while let Some(done) = levels.pop() {
            close(&mut drafts, done);
        }
        self.assemble(drafts, focus, scale)
    }

    /// Ids, cajas de los grupos y los nodos tal como se mandan.
    fn assemble(&mut self, mut drafts: Vec<Draft<T>>, focus: Option<&T>, scale: f32) -> Built {
        let mut say = Vec::new();
        // De abajo arriba: los hijos siempre van despues en la lista, salvo los textos sueltos.
        let mut order: Vec<usize> = vec![0];
        let mut k = 0;
        while k < order.len() {
            let i = order[k];
            let mut children = std::mem::take(&mut drafts[i].children);
            children.sort_by_key(|&c| drafts[c].look.order);
            order.extend_from_slice(&children);
            drafts[i].children = children;
            k += 1;
        }
        let mut gone = vec![false; drafts.len()];
        for &i in order.iter().rev() {
            let children = std::mem::take(&mut drafts[i].children);
            let kept: Vec<usize> = children.into_iter().filter(|&c| !gone[c]).collect();
            let group = drafts[i].text.is_none() && drafts[i].target.is_none() && drafts[i].rect[2] <= 0.0;
            let rect = kept.iter().fold(drafts[i].rect, |r, &c| union(r, drafts[c].rect));
            // Un grupo sin nada no se ensena.
            gone[i] = i != 0 && group && kept.is_empty();
            if drafts[i].look.name.is_empty() && group {
                let first = kept.iter().find_map(|&c| drafts[c].text.clone());
                drafts[i].look.name = first.unwrap_or_default();
            }
            drafts[i].rect = drafts[i].look.bounds.unwrap_or(rect);
            drafts[i].children = kept;
        }

        let mut ids = vec![NodeId::ROOT; drafts.len()];
        let mut keys = vec![0u64; drafts.len()];
        let mut used: HashMap<u64, u32> = HashMap::new();
        let mut live: HashMap<u64, NodeId> = HashMap::new();
        for &p in &order {
            for c in drafts[p].children.clone() {
                let d = &drafts[c];
                let mut h = DefaultHasher::new();
                keys[p].hash(&mut h);
                d.look.role.name().hash(&mut h);
                match (d.look.id, &d.text) {
                    // Un texto que cambia (una cuenta, un progreso) sigue siendo el mismo nodo.
                    (_, Some(_)) => {}
                    (0, None) => d.look.name.hash(&mut h),
                    (id, None) => id.hash(&mut h),
                }
                let base = h.finish();
                let n = used.entry(base).or_insert(0);
                *n += 1;
                let mut h = DefaultHasher::new();
                (base, *n).hash(&mut h);
                keys[c] = h.finish();
                let id = match self.ids.get(&keys[c]) {
                    Some(id) => *id,
                    None => {
                        let id = NodeId(self.next);
                        self.next = self.next.wrapping_add(1).max(2);
                        id
                    }
                };
                live.insert(keys[c], id);
                ids[c] = id;
            }
        }
        self.ids = live;

        // Lo que recorta a cada uno: la caja de su grupo o la del de mas arriba.
        let mut clips = vec![None; drafts.len()];
        for &p in &order {
            let clip = drafts[p].look.bounds.or(clips[p]);
            clips[p] = clip;
            for &c in &drafts[p].children {
                clips[c] = clip;
            }
        }

        self.targets.clear();
        let mut focused = None;
        let mut nodes = Vec::with_capacity(order.len());
        for &i in &order {
            if gone[i] {
                continue;
            }
            let d = &drafts[i];
            if d.look.announce {
                let said: Vec<&str> = std::iter::once(d.look.name.as_str())
                    .chain(d.children.iter().filter_map(|&c| drafts[c].text.as_deref()))
                    .filter(|s| !s.is_empty())
                    .collect();
                let mut said: Vec<&str> = said.into_iter().map(|s| s.trim_end_matches('.')).collect();
                said.dedup();
                say.push((keys[i], said.join(". ")));
            }
            if let Some(t) = &d.target {
                self.targets.insert(ids[i], (t.clone(), d.rect));
                if focus == Some(t) && focused.is_none() {
                    focused = Some(ids[i]);
                }
            }
            let shown = clips[i].map_or(d.rect, |c| intersect(d.rect, c));
            let data = data(d, shown, &ids, scale, focus.is_some() && d.target.as_ref() == focus);
            nodes.push((ids[i], data));
        }
        Built { nodes, focus: focused, say }
    }
}

/// `a` dentro de `b`; sin nada en comun, una caja vacia.
fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let (x, y) = (a[0].max(b[0]), a[1].max(b[1]));
    let (w, h) = ((a[0] + a[2]).min(b[0] + b[2]) - x, (a[1] + a[3]).min(b[1] + b[3]) - y);
    if w > 0.0 && h > 0.0 { [x, y, w, h] } else { [x, y, 0.0, 0.0] }
}

fn data<T>(d: &Draft<T>, shown: [f32; 4], ids: &[NodeId], scale: f32, focused: bool) -> NodeData {
    let look = &d.look;
    let rect = Rect::new(shown[0] * scale, shown[1] * scale, (shown[2] * scale).max(0.0), (shown[3] * scale).max(0.0));
    if let Some(text) = &d.text {
        return NodeData::text(text).at(rect);
    }
    let mut n = match look.secret {
        Some(chars) => NodeData::secret(Role::PasswordInput, chars.min(sillar_a11y::limits::MAX_SECRET)),
        None => {
            let children: Vec<u32> = d.children.iter().map(|&c| ids[c].0).collect();
            let mut n = NodeData::new(look.role).children(&children);
            if let Some(v) = &look.value {
                n = n.value(&cut(v.clone()));
            }
            n
        }
    };
    if !look.name.is_empty() {
        n = n.name(&cut(look.name.clone()));
    }
    for (key, v) in [(StrKey::KeyShortcuts, &look.shortcut), (StrKey::Description, &look.description)] {
        if !v.is_empty() {
            n = n.str(key, &cut(v.clone()));
        }
    }
    let mut states = look.states;
    if (focused || usable(n.role)) && !states.contains(States::DISABLED) {
        states |= States::FOCUSABLE;
    }
    n.state(states).at(rect)
}
