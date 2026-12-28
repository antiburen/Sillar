//! El arbol de un documento tal como lo guarda el navegador, y como se le aplican los cambios que
//! manda un renderer que puede mentir.
//!
//! Reglas que hacen que aplicar cueste lo que se recibe (mas lo que se quita, que ya se pago al
//! recibirlo), sin recorrer el arbol ni recursion:
//! - Los hijos de un nodo los dice entero quien lo manda, o no los dice (se quedan).
//! - Un nodo que deja de estar en la lista de su padre se borra con todo lo suyo.
//! - Un nodo nuevo en una lista viene entero en el mismo envio; el que cambia de padre tambien,
//!   con sus descendientes. Asi los nodos que ya estan nunca cambian de padre ni de hondura, y no
//!   se puede formar un ciclo con ellos.

use std::collections::HashMap;
use std::sync::Arc;

use crate::limits::{ANNOUNCEMENTS_PER_SECOND, MAX_ANNOUNCEMENT, MAX_COORDINATE, MAX_DEPTH, MAX_NODES_PER_DOC, MAX_TEXT_PER_DOC};
use crate::{Announcement, Change, Changes, Content, Error, NodeData, NodeId, Position, Rect, Relation, Role, Selection, States};

/// Lo que el resto de la pestana deja a un documento.
#[derive(Clone, Copy, Debug)]
pub struct Room {
    pub nodes: usize,
    /// Segun [`NodeData::cost`].
    pub bytes: usize,
}

impl Default for Room {
    fn default() -> Room {
        Room { nodes: crate::limits::MAX_NODES_PER_TAB, bytes: crate::limits::MAX_BYTES_PER_TAB }
    }
}

/// Un nodo en su sitio. Lo que pesa va compartido, para que una foto del arbol
/// ([`crate::TabTree::snapshot`]) cueste solo la tabla.
#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Sin la lista de hijos, que esta en `children`.
    data: Arc<NodeData>,
    /// `None` si no tiene.
    children: Option<Arc<Vec<NodeId>>>,
    parent: Option<NodeId>,
    index: u32,
    depth: u16,
}

impl Node {
    /// Lo que se dijo de el, sin la lista de hijos (`children: None`): esa es [`Node::children`].
    pub fn data(&self) -> &NodeData {
        &self.data
    }

    pub fn role(&self) -> Role {
        self.data.role
    }

    pub fn states(&self) -> States {
        self.data.states
    }

    pub fn rect(&self) -> Rect {
        self.data.rect
    }

    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    pub fn children(&self) -> &[NodeId] {
        self.children.as_deref().map_or(&[], Vec::as_slice)
    }

    pub fn index_in_parent(&self) -> usize {
        self.index as usize
    }

    pub fn depth(&self) -> usize {
        usize::from(self.depth)
    }

    fn cost(&self) -> usize {
        self.data.cost() + self.children().len() * 4
    }

    fn set_children(&mut self, list: Vec<NodeId>) {
        self.children = (!list.is_empty()).then(|| Arc::new(list));
    }

    /// La lista, sacada del nodo; se copia solo si la comparte una foto.
    fn take_children(&mut self) -> Vec<NodeId> {
        self.children.take().map_or_else(Vec::new, Arc::unwrap_or_clone)
    }
}

/// Lo recibido de un envio que aun no ha acabado.
#[derive(Default)]
struct Pending {
    nodes: Vec<(NodeId, NodeData)>,
    at: HashMap<NodeId, usize>,
    focus: Option<Option<NodeId>>,
    selection: Option<Option<Selection>>,
    scrolls: HashMap<NodeId, (f32, f32)>,
    announcements: Vec<Announcement>,
    bytes: usize,
}

/// Los hijos que el nodo pasa a tener; `None` si se queda con los que tiene.
fn listed(data: &NodeData) -> Option<&[NodeId]> {
    match &data.content {
        Content::Element { children, .. } => children.as_deref(),
        Content::Text(_) | Content::Secret { .. } => Some(&[]),
    }
}

/// Saca la lista de hijos, dejandola vacia en el nodo.
fn take_listed(data: &mut NodeData) -> Option<Vec<NodeId>> {
    match &mut data.content {
        Content::Element { children, .. } => children.take(),
        Content::Text(_) | Content::Secret { .. } => Some(Vec::new()),
    }
}

#[derive(Default)]
pub struct DocTree {
    /// Lo que pesa de cada nodo va aparte: un hueco de la tabla cuesta unas decenas de bytes.
    nodes: HashMap<NodeId, Node>,
    scroll: HashMap<NodeId, (f32, f32)>,
    focus: Option<NodeId>,
    selection: Option<Selection>,
    bytes: usize,
    text_bytes: usize,
    pending: Pending,
    work: u64,
}

impl DocTree {
    pub fn new() -> DocTree {
        DocTree::default()
    }

    /// Un mensaje de quien manda el arbol. `None` mientras el envio no acabe. Si falla, el arbol
    /// queda vacio y, si el error es [`Error::is_hostile`], hay que matar al renderer.
    pub fn receive(&mut self, bytes: &[u8], room: Room) -> Result<Option<Changes>, Error> {
        let result = self.try_receive(bytes, room);
        if result.is_err() {
            self.clear();
        }
        result
    }

    /// Aplica cambios hechos aqui (el arbol de la interfaz del navegador), con las mismas
    /// comprobaciones.
    pub fn apply(&mut self, changes: impl IntoIterator<Item = Change>, room: Room) -> Result<Changes, Error> {
        let result = changes.into_iter().try_for_each(|c| self.stage(c, room)).and_then(|()| self.commit(room));
        if result.is_err() {
            self.clear();
        }
        result
    }

    fn try_receive(&mut self, bytes: &[u8], room: Room) -> Result<Option<Changes>, Error> {
        let message = crate::decode(bytes)?;
        let more = message.more;
        for change in message {
            self.stage(change?, room)?;
        }
        if more { Ok(None) } else { self.commit(room).map(Some) }
    }

    fn stage(&mut self, change: Change, room: Room) -> Result<(), Error> {
        let pending = &mut self.pending;
        match change {
            Change::Node(id, mut data) => {
                if id.0 == 0 {
                    return Err(Error::Malformed);
                }
                data.check()?;
                if pending.at.insert(id, pending.nodes.len()).is_some() {
                    return Err(Error::Duplicate);
                }
                if pending.nodes.len() >= MAX_NODES_PER_DOC {
                    return Err(Error::TooMany);
                }
                pending.bytes += data.cost() + listed(&data).map_or(0, |c| c.len() * 4);
                if pending.bytes > room.bytes {
                    return Err(Error::TabFull);
                }
                data.props.shrink_to_fit();
                pending.nodes.push((id, data));
            }
            Change::Focus(f) => pending.focus = Some(f),
            Change::Selection(s) => pending.selection = Some(s),
            Change::Scroll { node, x, y } => {
                if ![x, y].iter().all(|v| v.is_finite() && v.abs() <= MAX_COORDINATE) {
                    return Err(Error::Number);
                }
                pending.scrolls.insert(node, (x, y));
                if pending.scrolls.len() > MAX_NODES_PER_DOC {
                    return Err(Error::TooMany);
                }
            }
            Change::Announce(a) => {
                if a.text.len() > MAX_ANNOUNCEMENT {
                    return Err(Error::TooLong);
                }
                // Los que no caben en un segundo se descartan aqui; el ritmo lo lleva la pestana.
                if pending.announcements.len() < ANNOUNCEMENTS_PER_SECOND as usize {
                    pending.announcements.push(a);
                }
            }
        }
        Ok(())
    }

    fn commit(&mut self, room: Room) -> Result<Changes, Error> {
        let Pending { nodes, at, focus, selection, scrolls, announcements, bytes: _ } = std::mem::take(&mut self.pending);
        let mut changes = Changes { announcements, ..Changes::default() };

        // Quien nombra a cada hijo: nadie puede tener dos padres.
        let mut claims = HashMap::new();
        for (id, data) in &nodes {
            for &child in listed(data).unwrap_or_default() {
                self.work += 1;
                if child == NodeId::ROOT {
                    return Err(Error::Root);
                }
                if claims.insert(child, *id).is_some() {
                    return Err(Error::TwoParents);
                }
            }
        }

        // Lo que no es la raiz y nadie nombra solo vale si ya estaba y su padre no ha dicho otra
        // lista.
        for (id, _) in &nodes {
            if *id == NodeId::ROOT || claims.contains_key(id) {
                continue;
            }
            let parent = self.nodes.get(id).and_then(|n| n.parent);
            if !parent.is_some_and(|p| at.get(&p).is_none_or(|&i| listed(&nodes[i].1).is_none())) {
                return Err(Error::Orphan);
            }
        }

        // Se quita lo que su padre ya no nombra.
        for (id, data) in &nodes {
            if listed(data).is_none() {
                continue;
            }
            let Some(node) = self.nodes.get_mut(id) else { continue };
            let before = node.cost();
            self.work += node.children().len() as u64;
            let (kept, gone): (Vec<_>, Vec<_>) = node.take_children().into_iter().partition(|c| claims.get(c) == Some(id));
            node.set_children(kept);
            self.bytes = self.bytes - before + node.cost();
            self.remove(gone, &mut changes.removed);
        }

        // Cada hijo nombrado esta ya con ese padre o llega ahora.
        for (id, data) in &nodes {
            for child in listed(data).unwrap_or_default() {
                match self.nodes.get(child) {
                    Some(n) if n.parent != Some(*id) => return Err(Error::TwoParents),
                    Some(_) => {}
                    None if at.contains_key(child) => {}
                    None => return Err(Error::MissingChild),
                }
            }
        }

        // Los que siguen en su sitio se cambian; los demas cuelgan de ellos (o son la raiz).
        let mut incoming: Vec<Option<NodeData>> = Vec::with_capacity(nodes.len());
        let mut queue = Vec::new();
        let mut relisted = Vec::new();
        let mut fresh = 0usize;
        for (id, mut data) in nodes {
            self.work += 1;
            let Some(node) = self.nodes.get_mut(&id) else {
                fresh += 1;
                if id == NodeId::ROOT {
                    queue.push((id, None, 0, 0));
                }
                incoming.push(Some(data));
                continue;
            };
            incoming.push(None);
            let (before, text_before) = (node.cost(), node.data.text_bytes());
            let list = take_listed(&mut data);
            node.data = Arc::new(data);
            if let Some(list) = list {
                node.set_children(list);
                relisted.push(id);
            }
            self.bytes = self.bytes - before + node.cost();
            self.text_bytes = self.text_bytes - text_before + node.data.text_bytes();
            changes.updated.push(id);
        }
        // Las listas nuevas de los que siguen: indices y puertas a lo nuevo.
        // Solo de esos: mirar los hijos de quien no dice su lista no costaria lo recibido.
        for id in relisted {
            let Some(node) = self.nodes.get(&id) else { continue };
            let (Some(list), depth) = (node.children.clone(), node.depth() + 1) else { continue };
            self.work += list.len() as u64;
            for (index, child) in list.iter().enumerate().rev() {
                match self.nodes.get_mut(child) {
                    Some(c) => c.index = index as u32,
                    None => queue.push((*child, Some(id), index, depth)),
                }
            }
        }

        while let Some((id, parent, index, depth)) = queue.pop() {
            self.work += 1;
            if depth >= MAX_DEPTH {
                return Err(Error::TooDeep);
            }
            let Some(mut data) = at.get(&id).and_then(|&i| incoming[i].take()) else { return Err(Error::MissingChild) };
            // Lo que no estaba tiene que decir sus hijos.
            let Some(children) = take_listed(&mut data) else { return Err(Error::Malformed) };
            queue.extend(children.iter().enumerate().rev().map(|(i, &c)| (c, Some(id), i, depth + 1)));
            let mut node = Node { data: Arc::new(data), children: None, parent, index: index as u32, depth: depth as u16 };
            node.set_children(children);
            self.bytes += node.cost();
            self.text_bytes += node.data.text_bytes();
            self.nodes.insert(id, node);
            changes.added.push(id);
        }
        // Lo que no se alcanzo es huerfano o esta en un ciclo.
        if changes.added.len() != fresh {
            return Err(Error::Orphan);
        }

        if self.nodes.get(&NodeId::ROOT).is_some_and(|r| r.role() != Role::Document) {
            return Err(Error::Root);
        }
        if self.nodes.len() > MAX_NODES_PER_DOC || self.text_bytes > MAX_TEXT_PER_DOC {
            return Err(Error::TooMany);
        }
        if self.nodes.len() > room.nodes || self.bytes > room.bytes {
            return Err(Error::TabFull);
        }
        if self.nodes.capacity() > 4 * self.nodes.len() + 1024 {
            self.nodes.shrink_to_fit();
            self.scroll.shrink_to_fit();
        }

        for (node, offset) in scrolls {
            if !self.nodes.contains_key(&node) {
                return Err(Error::Reference);
            }
            self.scroll.insert(node, offset);
            changes.scrolled.push(node);
        }
        changes.scrolled.sort_unstable();
        self.commit_focus(focus, &mut changes)?;
        self.commit_selection(selection, &mut changes)?;
        Ok(changes)
    }

    fn commit_focus(&mut self, new: Option<Option<NodeId>>, changes: &mut Changes) -> Result<(), Error> {
        let next = match new {
            Some(Some(f)) if !self.nodes.contains_key(&f) => return Err(Error::Reference),
            Some(f) => f,
            // Si se ha quitado lo que tenia el foco, no lo tiene nadie.
            None => self.focus.filter(|f| self.nodes.contains_key(f)),
        };
        changes.focus = next != self.focus;
        self.focus = next;
        Ok(())
    }

    fn commit_selection(&mut self, new: Option<Option<Selection>>, changes: &mut Changes) -> Result<(), Error> {
        let ok = |s: &Selection| self.holds(s.anchor) && self.holds(s.focus);
        let next = match new {
            Some(Some(s)) if !ok(&s) => return Err(Error::Reference),
            Some(s) => s,
            None => self.selection.filter(ok),
        };
        changes.selection = next != self.selection;
        self.selection = next;
        Ok(())
    }

    fn holds(&self, p: Position) -> bool {
        self.nodes.get(&p.node).is_some_and(|n| match &n.data.content {
            Content::Text(t) => t.text.is_char_boundary(p.offset as usize),
            Content::Secret { chars } => p.offset <= *chars,
            Content::Element { .. } => p.offset as usize <= n.children().len(),
        })
    }

    fn remove(&mut self, mut stack: Vec<NodeId>, removed: &mut Vec<NodeId>) {
        while let Some(id) = stack.pop() {
            self.work += 1;
            let Some(node) = self.nodes.remove(&id) else { continue };
            self.bytes -= node.cost();
            self.text_bytes -= node.data.text_bytes();
            self.scroll.remove(&id);
            stack.extend_from_slice(node.children());
            removed.push(id);
        }
    }

    pub fn clear(&mut self) {
        *self = DocTree { work: self.work, ..DocTree::default() };
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Una copia que comparte los nodos, sin lo pendiente de un envio a medias.
    pub(crate) fn snapshot(&self) -> DocTree {
        DocTree {
            nodes: self.nodes.clone(),
            scroll: self.scroll.clone(),
            focus: self.focus,
            selection: self.selection,
            bytes: self.bytes,
            text_bytes: self.text_bytes,
            pending: Pending::default(),
            work: self.work,
        }
    }

    pub fn root(&self) -> Option<&Node> {
        self.node(NodeId::ROOT)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Lo que cuentan contra el tope de la pestana sus nodos y lo pendiente.
    pub fn bytes(&self) -> usize {
        self.bytes + self.pending.bytes
    }

    pub fn focus(&self) -> Option<NodeId> {
        self.focus
    }

    pub fn selection(&self) -> Option<Selection> {
        self.selection
    }

    /// Cuanto se ha desplazado el contenido de `id`.
    pub fn scroll(&self, id: NodeId) -> (f32, f32) {
        self.scroll.get(&id).copied().unwrap_or_default()
    }

    /// Los destinos de una relacion que estan en el arbol.
    pub fn related(&self, id: NodeId, relation: Relation) -> impl Iterator<Item = NodeId> + '_ {
        let all = self.node(id).map_or(&[][..], |n| n.data.get_related(relation));
        all.iter().copied().filter(|t| self.nodes.contains_key(t))
    }

    /// Nodos y enlaces mirados desde que existe: las pruebas miden con esto que el coste es lineal.
    #[doc(hidden)]
    pub fn work(&self) -> u64 {
        self.work
    }
}
