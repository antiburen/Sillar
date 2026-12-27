//! Hasta donde llega un cambio: que hojas lo miran y que elementos puede alcanzar. Sin arboles de
//! sombra son las del documento y el subarbol del nodo.

use super::StyleEngine;
use crate::stylist::{Deps, NameSet, Stylist};
use crate::util::FastMap;
use sillar_dom::{Document, NodeId};
use std::rc::{Rc, Weak};

/// Las dependencias de todas las hojas juntas, y las de las que miran a cualquier nodo.
#[derive(Default)]
pub(super) struct Shared {
    /// De que tabla del documento y de que hojas de sombra salio.
    from: Option<(Weak<Stylist>, u64)>,
    all: Rc<Deps>,
    global: Vec<Rc<Deps>>,
}

impl StyleEngine {
    /// Las dependencias de estructura (hermanos, `:has()`, `:empty`): las de todas las hojas. Lo
    /// que marcan queda junto al nodo que cambia, asi que sumarlas solo recalcula de mas.
    pub(super) fn deps(&mut self) -> Option<Rc<Deps>> {
        let main = self.deps_stylist()?;
        if self.scoped.built.is_empty() {
            return Some(main.deps.clone());
        }
        let version = self.scoped.version;
        if !self.shared_deps.from.as_ref().is_some_and(|(s, v)| s.as_ptr() == Rc::as_ptr(&main) && *v == version) {
            let mut all = Deps::clone(&main.deps);
            let mut global = Vec::new();
            let mut seen: FastMap<usize, ()> = FastMap::default();
            for st in self.scoped.built.values() {
                if seen.insert(Rc::as_ptr(st) as usize, ()).is_none() {
                    all.merge(&st.deps);
                    if st.deps.global {
                        global.push(st.deps.clone());
                    }
                }
            }
            self.shared_deps = Shared { from: Some((Rc::downgrade(&main), version)), all: Rc::new(all), global };
        }
        Some(self.shared_deps.all.clone())
    }

    /// Las dependencias de las hojas cuyos selectores pueden mirar a `node`: las del documento, las
    /// de su arbol de sombra, las de su propia raiz (`:host`), las de la raiz de su padre y de las
    /// ranuras que lo reciben (`::slotted()`), las de los arboles de fuera si es una parte, y las que
    /// miran a cualquiera. Vacio si no hay tabla.
    pub(super) fn sheet_deps(&mut self, doc: &Document, node: NodeId) -> Vec<Rc<Deps>> {
        let Some(main) = self.deps_stylist() else { return Vec::new() };
        let mut out = vec![main.deps.clone()];
        if self.scoped.built.is_empty() {
            return out;
        }
        self.deps();
        out.extend(self.shared_deps.global.iter().cloned());
        let mut add = |root: Option<NodeId>| {
            if let Some(st) = root.and_then(|r| self.scoped.built.get(&r))
                && !out.iter().any(|d| Rc::ptr_eq(d, &st.deps))
            {
                out.push(st.deps.clone());
            }
        };
        let own = doc.containing_shadow_root(node);
        add(own);
        add(doc.shadow_root(node));
        add(doc.get(node).and_then(|n| n.parent()).and_then(|p| doc.shadow_root(p)));
        let mut slot = doc.assigned_slot(node);
        while let Some(s) = slot {
            add(Some(doc.root_of(s)));
            slot = doc.assigned_slot(s);
        }
        if doc.element(node).is_some_and(|e| e.attr("part").is_some()) {
            let mut r = own;
            while let Some(h) = r.and_then(|r| doc.shadow_host(r)) {
                add(Some(doc.root_of(h)));
                r = doc.attr(h, "exportparts").and_then(|_| doc.containing_shadow_root(h));
            }
        }
        out
    }
}

/// Los elementos a los que puede llegar lo que cambia en `node`: los de su subarbol y, con arboles
/// de sombra, los de su subarbol en el arbol aplanado (su arbol de sombra y lo que hay en las
/// ranuras; lo que no esta en ninguna no tiene estilo).
pub(super) fn reach(doc: &Document, node: NodeId) -> impl Iterator<Item = NodeId> {
    let flat = doc.has_shadow_trees();
    let mut stack: Vec<NodeId> = if flat { doc.flat_children(node).collect() } else { Vec::new() };
    let light = (!flat).then(|| doc.descendants(node));
    light.into_iter().flatten().chain(std::iter::from_fn(move || {
        let n = stack.pop()?;
        stack.extend(doc.flat_children(n));
        Some(n)
    }))
}

/// Los nombres que piden los sujetos de `sheets` bajo un elemento en el que cambian `keys`: `None`
/// si en alguna pueden ser todos.
pub(super) fn subtree_targets(sheets: &[Rc<Deps>], keys: &[u32]) -> Option<NameSet> {
    let mut all = NameSet::default();
    for d in sheets {
        all.extend(d.subtree_targets(keys)?);
    }
    Some(all)
}
