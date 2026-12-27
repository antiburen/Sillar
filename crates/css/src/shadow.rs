//! Hojas de los arboles de sombra: un `Stylist` por lista de hojas, compartido entre las
//! raices que usan las mismas (los componentes repetidos comparten sus hojas).

use crate::device::Device;
use crate::properties::{NameScope, RuleTree};
use crate::stylesheet::StyleSheet;
use crate::stylist::{Origin, Stylist};
use crate::util::FastMap;
use sillar_dom::{Document, NodeId};
use std::rc::Rc;

/// Listas de hojas distintas que se guardan ya compiladas.
const MAX_CACHED_STYLISTS: usize = 256;

#[derive(Default)]
pub(crate) struct Scoped {
    /// Raiz de sombra -> sus hojas, en orden (`<style>` y despues `adoptedStyleSheets`).
    pub sheets: FastMap<NodeId, Vec<Rc<StyleSheet>>>,
    /// Hojas adoptadas por el documento (`document.adoptedStyleSheets`).
    pub document: Vec<Rc<StyleSheet>>,
    pub built: FastMap<NodeId, Rc<Stylist>>,
    /// Raices cuyas hojas cambiaron desde el ultimo calculo: se recalcula su anfitrion.
    pub changed: Vec<NodeId>,
    /// Cambia cada vez que cambia `built`.
    pub version: u64,
    /// Lo compilado por lista de hojas. Las guarda: asi ninguna otra ocupa su direccion mientras
    /// sirven de clave.
    cache: Vec<(Vec<Rc<StyleSheet>>, Rc<Stylist>)>,
}

fn key(sheets: &[Rc<StyleSheet>]) -> Vec<usize> {
    sheets.iter().map(|s| Rc::as_ptr(s) as usize).collect()
}

impl Scoped {
    /// Cambia las hojas de una raiz. Devuelve si cambiaron.
    pub fn set(&mut self, root: NodeId, sheets: Vec<Rc<StyleSheet>>) -> bool {
        let old = self.sheets.get(&root).map(|s| key(s));
        if old.as_deref() == Some(&key(&sheets)[..]) || (old.is_none() && sheets.is_empty()) {
            return false;
        }
        self.built.remove(&root);
        self.version += 1;
        self.changed.push(root);
        if sheets.is_empty() {
            self.sheets.remove(&root);
        } else {
            self.sheets.insert(root, sheets);
        }
        true
    }

    /// Alguna consulta de medios de las hojas de sombra ya compiladas da otra cosa en `device`.
    /// Cuenta tambien lo guardado que ahora no usa ninguna raiz: la siguiente lo tomaria tal cual.
    pub fn media_changed(&self, device: &Device) -> bool {
        self.built.values().chain(self.cache.iter().map(|c| &c.1)).any(|s| s.media_changed(device))
    }

    /// Olvida lo compilado (cambio el dispositivo o una hoja por dentro).
    pub fn clear_built(&mut self) {
        self.built.clear();
        self.cache.clear();
        self.version += 1;
    }

    /// Compila lo que falte y descarta las raices que ya no existen.
    pub fn ensure(&mut self, doc: &Document, device: &Device) {
        let before = self.built.len();
        if self.sheets.is_empty() {
            self.built.clear();
            self.version += u64::from(before != 0);
            return;
        }
        self.sheets.retain(|r, _| doc.get(*r).is_some());
        self.built.retain(|r, _| doc.get(*r).is_some());
        self.version += u64::from(before != self.built.len());
        let missing: Vec<NodeId> = self.sheets.keys().filter(|r| !self.built.contains_key(r)).copied().collect();
        self.version += u64::from(!missing.is_empty());
        for r in missing {
            let sheets = &self.sheets[&r];
            let k = key(sheets);
            let st = match self.cache.iter().find(|c| key(&c.0) == k) {
                Some(c) => c.1.clone(),
                None => {
                    let list: Vec<(Rc<StyleSheet>, Origin)> = sheets.iter().map(|s| (s.clone(), Origin::Author)).collect();
                    let st = Rc::new(Stylist::build(&list, device));
                    if self.cache.len() >= MAX_CACHED_STYLISTS {
                        self.cache.remove(0);
                    }
                    self.cache.push((sheets.clone(), st.clone()));
                    st
                }
            };
            self.built.insert(r, st);
        }
    }
}

/// El arbol del anfitrion de la sombra `root`: otra de sombra o el documento.
pub(crate) fn outer_tree(doc: &Document, root: NodeId) -> NodeId {
    doc.shadow_host(root).and_then(|h| doc.containing_shadow_root(h)).unwrap_or_else(|| doc.root())
}

/// El arbol (su raiz: una de sombra o el documento) de la regla que dio a `node` un nombre con
/// alcance de arbol (css-scoping-1).
pub fn name_tree(doc: &Document, node: NodeId, scope: NameScope) -> NodeId {
    let NameScope { inherited, tree } = scope;
    let element = (0..inherited).try_fold(node, |n, _| doc.flat_parent(n));
    let root = element.and_then(|element| match tree {
        RuleTree::Own => doc.containing_shadow_root(element),
        RuleTree::Shadow => doc.shadow_root(element),
        RuleTree::Outer(more) => doc.containing_shadow_root(element).map(|own| (0..=more).fold(own, |r, _| outer_tree(doc, r))),
        RuleTree::Slot(n) => std::iter::successors(doc.assigned_slot(element), |&s| doc.assigned_slot(s)).nth(n.into()).map(|s| doc.root_of(s)),
    });
    root.unwrap_or_else(|| doc.root())
}

/// Si desde el arbol `from` se ve un nombre declarado en el arbol `declared`: el suyo o uno de los
/// de sus anfitriones (lo que la norma llama emparejar sin exigir el mismo arbol).
pub fn tree_sees(doc: &Document, from: NodeId, declared: NodeId) -> bool {
    declared == doc.root() || std::iter::successors(Some(from), |&r| (r != doc.root()).then(|| outer_tree(doc, r))).any(|r| r == declared)
}

/// Numero de limites de sombra entre el arbol de `root` y el documento (0 para el documento).
pub(crate) fn tree_depth(doc: &Document, root: NodeId) -> u8 {
    let mut d = 0u8;
    let mut cur = root;
    while let Some(h) = doc.shadow_host(cur) {
        d = d.saturating_add(1);
        if d == u8::MAX {
            break;
        }
        cur = doc.root_of(h);
    }
    d
}
