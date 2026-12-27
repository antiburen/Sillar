//! Quien declara cada nombre de linea: lo que hace falta para buscarlos por todo el documento sin
//! recorrerlo por cada animacion.

use crate::Page;
use sillar_anim::anim::Animations;
use sillar_dom::NodeId;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

/// Los elementos que declaran nombres de linea. Se pone al dia con lo que recalcula el motor de
/// estilos; la primera vez, o si ya no lo recuerda, recorre el arbol.
#[derive(Default)]
pub struct Names {
    /// Pasada de estilos hasta la que esta al dia.
    seen: Option<u64>,
    declaring: HashSet<NodeId>,
    visited: u64,
}

impl Names {
    /// Crea, pone al dia o suelta el indice segun alguna animacion siga un nombre.
    pub(crate) fn keep(names: &mut Option<Box<Names>>, anims: &Animations, page: &Page) {
        if anims.names_timelines() {
            names.get_or_insert_default().refresh(page);
        } else {
            *names = None;
        }
    }

    /// Elementos mirados desde que existe (para medir trabajo).
    pub fn visited(&self) -> u64 {
        self.visited
    }

    fn refresh(&mut self, page: &Page) {
        match self.seen.and_then(|since| page.styles.restyled_after(since)) {
            Some(changed) => changed.into_iter().for_each(|n| self.note(page, n)),
            None => {
                self.declaring.clear();
                let mut walk = vec![page.root];
                while let Some(n) = walk.pop() {
                    self.note(page, n);
                    walk.extend(page.doc.flat_children(n));
                }
            }
        }
        self.seen = Some(page.styles.restyle_generation());
    }

    fn note(&mut self, page: &Page, n: NodeId) {
        self.visited += 1;
        let declares = |s: &std::rc::Rc<sillar_css::ComputedStyle>| {
            s.animation.scroll_timeline_name.iter().chain(s.animation.view_timeline_name.iter()).any(|x| x.0.is_some())
        };
        if page.styles.style(n).is_some_and(|s| declares(&s)) {
            self.declaring.insert(n);
        } else {
            self.declaring.remove(&n);
        }
    }
}

/// Lo que se va sabiendo durante una medida. Cada nombre se reparte por ambitos una sola vez.
pub(crate) struct Found<'a> {
    names: Option<&'a Names>,
    /// Por arbol desde el que se pregunta y por nombre: el ultimo que lo declara dentro de cada
    /// ambito.
    last: HashMap<NodeId, HashMap<String, HashMap<NodeId, NodeId>>>,
    /// El lugar de cada hijo en el arbol plano, de los padres que ya hizo falta ordenar.
    places: HashMap<NodeId, HashMap<NodeId, usize>>,
}

impl<'a> Found<'a> {
    pub(crate) fn new(names: Option<&'a Names>) -> Self {
        Found { names, last: HashMap::new(), places: HashMap::new() }
    }

    /// El ultimo, en orden de arbol plano, que declara `name` entre los descendientes de `scope`
    /// sin que otro `timeline-scope` mas cercano se lo quede.
    pub(crate) fn last(&mut self, page: &Page, name: &str, scope: NodeId, from: NodeId) -> Option<NodeId> {
        if !self.last.get(&from).is_some_and(|by_name| by_name.contains_key(name)) {
            let mut by_scope: HashMap<NodeId, NodeId> = HashMap::new();
            for &d in self.names.map(|n| &n.declaring).into_iter().flatten() {
                if page.declared(d, page.styles.style(d).as_ref(), name, from).is_none() {
                    continue;
                }
                // La que un elemento acota para si no es de sus ancestros.
                let Some(owner) = scope_of(page, d, name).filter(|o| *o != d) else { continue };
                match by_scope.entry(owner) {
                    Entry::Vacant(e) => _ = e.insert(d),
                    Entry::Occupied(mut e) => {
                        if self.place(page, d) > self.place(page, *e.get()) {
                            e.insert(d);
                        }
                    }
                }
            }
            self.last.entry(from).or_default().insert(name.to_string(), by_scope);
        }
        self.last.get(&from)?.get(name)?.get(&scope).copied()
    }

    /// El camino desde arriba, por lugares entre hermanos: se compara en orden de arbol.
    fn place(&mut self, page: &Page, mut n: NodeId) -> Vec<usize> {
        let mut path = Vec::new();
        while let Some(parent) = page.doc.flat_parent(n) {
            let places = self.places.entry(parent).or_insert_with(|| page.doc.flat_children(parent).enumerate().map(|(i, c)| (c, i)).collect());
            path.push(places.get(&n).copied().unwrap_or(0));
            n = parent;
        }
        path.reverse();
        path
    }
}

/// El primero, del propio `n` hacia arriba, que acota `name`; si ninguno, la raiz.
fn scope_of(page: &Page, mut n: NodeId, name: &str) -> Option<NodeId> {
    loop {
        if n == page.root || page.styles.style(n).is_some_and(|s| s.animation.timeline_scope.covers(name)) {
            return Some(n);
        }
        n = page.doc.flat_parent(n)?;
    }
}
