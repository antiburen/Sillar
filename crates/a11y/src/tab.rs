//! El arbol de una pestana: un [`DocTree`] por documento, cosidos por sus marcos.
//!
//! Un mensaje solo toca el documento al que lo dirige quien llama (nada de lo que trae lo nombra),
//! y quien cose los marcos es quien llama, con su propio arbol de marcos.

use std::collections::HashMap;

use crate::limits::{ANNOUNCEMENTS_PER_SECOND, MAX_BYTES_PER_TAB, MAX_NODES_PER_TAB};
use crate::{Change, Changes, DocTree, Error, Node, NodeId, Rect, Room, States};

/// Un documento, numerado por quien llama.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DocKey(pub u64);

/// Un nodo de una pestana.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeRef {
    pub doc: DocKey,
    pub node: NodeId,
}

#[derive(Default)]
struct Slot {
    tree: DocTree,
    /// El nodo del documento padre del que cuelga, y lo que su contenido queda metido en el.
    host: Option<(NodeRef, (f32, f32))>,
}

/// Fichas de anuncio en milesimas: una cada 100 ms, con las de un segundo guardadas.
struct Bucket {
    tokens: u64,
    last: u64,
}

const TOKEN: u64 = 1000;
const FULL: u64 = TOKEN * ANNOUNCEMENTS_PER_SECOND as u64;

impl Bucket {
    fn take(&mut self, now_ms: u64) -> bool {
        let elapsed = now_ms.saturating_sub(self.last);
        self.tokens = self.tokens.saturating_add(elapsed.saturating_mul(u64::from(ANNOUNCEMENTS_PER_SECOND))).min(FULL);
        self.last = self.last.max(now_ms);
        let ok = self.tokens >= TOKEN;
        if ok {
            self.tokens -= TOKEN;
        }
        ok
    }
}

pub struct TabTree {
    docs: HashMap<DocKey, Slot>,
    main: Option<DocKey>,
    /// Que documento cuelga de cada nodo.
    stitched: HashMap<NodeRef, DocKey>,
    nodes: usize,
    bytes: usize,
    announcements: Bucket,
}

impl Default for TabTree {
    fn default() -> TabTree {
        TabTree { docs: HashMap::new(), main: None, stitched: HashMap::new(), nodes: 0, bytes: 0, announcements: Bucket { tokens: FULL, last: 0 } }
    }
}

impl TabTree {
    pub fn new() -> TabTree {
        TabTree::default()
    }

    /// Una foto para contestar desde otros hilos: comparte los nodos con este arbol (cuesta copiar
    /// las tablas, no su contenido) y no cambia cuando este cambia.
    pub fn snapshot(&self) -> TabTree {
        TabTree {
            docs: self.docs.iter().map(|(&k, s)| (k, Slot { tree: s.tree.snapshot(), host: s.host })).collect(),
            main: self.main,
            stitched: self.stitched.clone(),
            nodes: self.nodes,
            bytes: self.bytes,
            announcements: Bucket { tokens: self.announcements.tokens, last: self.announcements.last },
        }
    }

    /// Un documento nuevo, vacio. `false` si ya estaba.
    pub fn add_document(&mut self, key: DocKey) -> bool {
        let new = !self.docs.contains_key(&key);
        if new {
            self.docs.insert(key, Slot::default());
        }
        new
    }

    pub fn remove_document(&mut self, key: DocKey) {
        self.detach(key);
        self.stitched.retain(|host, child| {
            let keep = host.doc != key;
            if let Some(slot) = self.docs.get_mut(child).filter(|_| !keep) {
                slot.host = None;
            }
            keep
        });
        if let Some(slot) = self.docs.remove(&key) {
            self.nodes -= slot.tree.len();
            self.bytes -= slot.tree.bytes();
        }
        if self.main == Some(key) {
            self.main = None;
        }
    }

    /// El documento de arriba de la pestana.
    pub fn set_main(&mut self, key: DocKey) {
        self.detach(key);
        self.main = Some(key);
    }

    pub fn document(&self, key: DocKey) -> Option<&DocTree> {
        self.docs.get(&key).map(|s| &s.tree)
    }

    /// Nodos de todos los documentos.
    pub fn len(&self) -> usize {
        self.nodes
    }

    pub fn is_empty(&self) -> bool {
        self.nodes == 0
    }

    /// Bytes que cuentan contra [`MAX_BYTES_PER_TAB`].
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Un mensaje del renderer de `key`. `now_ms` es el reloj de quien llama, para el ritmo de los
    /// anuncios. Ver [`DocTree::receive`].
    pub fn receive(&mut self, key: DocKey, message: &[u8], now_ms: u64) -> Result<Option<Changes>, Error> {
        let mut result = self.with(key, |tree, room| tree.receive(message, room))?;
        if let Some(changes) = &mut result {
            changes.announcements.retain(|_| self.announcements.take(now_ms));
        }
        Ok(result)
    }

    /// Lo mismo con cambios hechos aqui.
    pub fn apply(&mut self, key: DocKey, changes: impl IntoIterator<Item = Change>, now_ms: u64) -> Result<Changes, Error> {
        let mut result = self.with(key, |tree, room| tree.apply(changes, room))?;
        result.announcements.retain(|_| self.announcements.take(now_ms));
        Ok(result)
    }

    fn with<T>(&mut self, key: DocKey, f: impl FnOnce(&mut DocTree, Room) -> Result<T, Error>) -> Result<T, Error> {
        let slot = self.docs.get_mut(&key).ok_or(Error::UnknownDocument)?;
        let (nodes, bytes) = (self.nodes - slot.tree.len(), self.bytes - slot.tree.bytes());
        let room = Room { nodes: MAX_NODES_PER_TAB.saturating_sub(nodes), bytes: MAX_BYTES_PER_TAB.saturating_sub(bytes) };
        let result = f(&mut slot.tree, room);
        self.nodes = nodes + slot.tree.len();
        self.bytes = bytes + slot.tree.bytes();
        result
    }

    /// Cuelga el documento `child` del nodo `host` de su marco, con su contenido metido `inset`
    /// dentro de el. `false` si no puede ser: falta un documento, el nodo o el hijo ya tienen pareja, es el de
    /// arriba o se formaria un ciclo. Solo se ensena mientras el nodo sea un marco.
    pub fn attach(&mut self, host: NodeRef, child: DocKey, inset: (f32, f32)) -> bool {
        if !self.docs.contains_key(&host.doc) || self.main == Some(child) || self.stitched.contains_key(&host) {
            return false;
        }
        let mut above = Some(host.doc);
        while let Some(doc) = above {
            if doc == child {
                return false;
            }
            above = self.docs.get(&doc).and_then(|s| s.host).map(|(h, _)| h.doc);
        }
        let Some(slot) = self.docs.get_mut(&child).filter(|s| s.host.is_none()) else { return false };
        slot.host = Some((host, inset));
        self.stitched.insert(host, child);
        true
    }

    pub fn detach(&mut self, child: DocKey) {
        if let Some((host, _)) = self.docs.get_mut(&child).and_then(|s| s.host.take()) {
            self.stitched.remove(&host);
        }
    }

    pub fn node(&self, r: NodeRef) -> Option<&Node> {
        self.docs.get(&r.doc)?.tree.node(r.node)
    }

    pub fn main_root(&self) -> Option<NodeRef> {
        self.root_of(self.main?)
    }

    fn root_of(&self, doc: DocKey) -> Option<NodeRef> {
        self.docs.get(&doc)?.tree.root()?;
        Some(NodeRef { doc, node: NodeId::ROOT })
    }

    /// La raiz del documento que se ensena dentro de `r`.
    fn frame(&self, r: NodeRef) -> Option<NodeRef> {
        let child = *self.stitched.get(&r)?;
        self.node(r).filter(|n| n.role().hosts_frame())?;
        self.root_of(child)
    }

    pub fn child_count(&self, r: NodeRef) -> usize {
        match self.frame(r) {
            Some(_) => 1,
            None => self.node(r).map_or(0, |n| n.children().len()),
        }
    }

    pub fn child(&self, r: NodeRef, index: usize) -> Option<NodeRef> {
        match self.frame(r) {
            Some(root) => (index == 0).then_some(root),
            None => Some(NodeRef { doc: r.doc, node: *self.node(r)?.children().get(index)? }),
        }
    }

    pub fn children(&self, r: NodeRef) -> impl DoubleEndedIterator<Item = NodeRef> + '_ {
        (0..self.child_count(r)).filter_map(move |i| self.child(r, i))
    }

    pub fn parent(&self, r: NodeRef) -> Option<NodeRef> {
        match self.node(r)?.parent() {
            Some(node) => Some(NodeRef { doc: r.doc, node }),
            None => self.docs.get(&r.doc)?.host.map(|(h, _)| h).filter(|&h| self.frame(h) == Some(r)),
        }
    }

    pub fn next_sibling(&self, r: NodeRef) -> Option<NodeRef> {
        self.sibling(r, 1)
    }

    pub fn prev_sibling(&self, r: NodeRef) -> Option<NodeRef> {
        self.sibling(r, -1)
    }

    fn sibling(&self, r: NodeRef, step: isize) -> Option<NodeRef> {
        let parent = self.parent(r)?;
        // La raiz de un marco es hija unica.
        if parent.doc != r.doc {
            return None;
        }
        self.child(parent, self.node(r)?.index_in_parent().checked_add_signed(step)?)
    }

    /// El nodo con el foco, entrando en los marcos.
    pub fn focus(&self) -> Option<NodeRef> {
        let doc = self.main?;
        let mut at = NodeRef { doc, node: self.docs.get(&doc)?.tree.focus()? };
        while let Some(root) = self.frame(at) {
            match self.docs.get(&root.doc).and_then(|s| s.tree.focus()) {
                Some(node) => at = NodeRef { node, ..root },
                None => return Some(root),
            }
        }
        Some(at)
    }

    /// Lo que se ve en (`x`, `y`), en las coordenadas de [`TabTree::bounds`]: el ultimo nodo en orden
    /// de pintado (el del arbol, que es una aproximacion) cuyo rectangulo contiene el punto. Lo que
    /// desplaza y los marcos recortan lo de dentro. Cuesta lo que el arbol, sin recursion.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<NodeRef> {
        // Cada entrada: el nodo, lo que se suma a su rectangulo y el origen de la vista de su documento.
        let mut stack = vec![(self.main_root()?, (0.0, 0.0), (0.0, 0.0))];
        let mut found = None;
        while let Some((r, origin, view)) = stack.pop() {
            let Some((tree, node)) = self.document(r.doc).and_then(|t| Some((t, t.node(r.node)?))) else { continue };
            let (rect, states) = (node.rect(), node.states());
            let base = if states.contains(States::FIXED) { view } else { origin };
            let (left, top) = (rect.x + base.0, rect.y + base.1);
            let inside = x >= left && x < left + rect.width && y >= top && y < top + rect.height;
            if inside {
                found = Some(r);
            }
            if let Some(root) = self.frame(r) {
                if inside && let Some((_, (ix, iy))) = self.docs.get(&root.doc).and_then(|s| s.host) {
                    stack.push((root, (left + ix, top + iy), (left + ix, top + iy)));
                }
                continue;
            }
            let scrolls = states.contains(States::SCROLLS);
            // El documento desplaza, pero su rectangulo no recorta.
            if scrolls && !inside && node.parent().is_some() {
                continue;
            }
            let inner = if scrolls {
                let (sx, sy) = tree.scroll(r.node);
                (left - sx, top - sy)
            } else {
                origin
            };
            stack.extend(node.children().iter().rev().map(|&c| (NodeRef { doc: r.doc, node: c }, inner, view)));
        }
        found
    }

    /// El rectangulo de `r` respecto a la vista del documento de arriba de su cadena de marcos, con
    /// los desplazamientos de ahora.
    pub fn bounds(&self, r: NodeRef) -> Option<Rect> {
        let mut out = self.node(r)?.rect();
        let (mut x, mut y) = (0.0, 0.0);
        let mut at = r;
        loop {
            let slot = self.docs.get(&at.doc)?;
            let node = slot.tree.node(at.node)?;
            let mut fixed = node.states().contains(States::FIXED);
            let mut above = node.parent();
            while let Some(p) = above.filter(|_| !fixed).and_then(|id| Some((id, slot.tree.node(id)?))) {
                let (id, p) = p;
                if p.states().contains(States::SCROLLS) {
                    let (sx, sy) = slot.tree.scroll(id);
                    x += p.rect().x - sx;
                    y += p.rect().y - sy;
                    fixed = p.states().contains(States::FIXED);
                }
                above = p.parent();
            }
            let Some((host, (ix, iy))) = slot.host else { break };
            // El nodo del que colgaba ya puede ser otra cosa.
            let rect = self.node(host).filter(|n| n.role().hosts_frame())?.rect();
            x += rect.x + ix;
            y += rect.y + iy;
            at = host;
        }
        out.x += x;
        out.y += y;
        Some(out)
    }
}
