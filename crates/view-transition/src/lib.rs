//! Transiciones de vista del mismo documento (CSS View Transitions) sin guiones ni pintor: que
//! elementos se capturan, que ordenes de pintado son de cada uno, la hoja del agente de usuario
//! que anima el arbol de `::view-transition` y como se compone. La imagen "de antes" no es un mapa
//! de bits: son las ordenes de pintado del elemento, quietas; la de despues se pinta viva.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod compose;
mod control;
mod sheet;

pub use compose::Surface;
pub use control::{Controller, Stage, UPDATE_TIMEOUT};

use rsm_css::values::{Display, Ident};
use rsm_css::{StyleEngine, TransitionName};
use rsm_dom::{Document, NodeId};
use rsm_gfx::DisplayList;
use rsm_layout::{Layout, PaintKind};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Nombres que captura una transicion: con mas, se descarta.
pub const MAX_NAMES: usize = 256;

/// Un elemento con `view-transition-name`.
#[derive(Clone)]
pub struct Named {
    pub node: NodeId,
    pub name: Rc<str>,
    pub classes: Vec<Rc<str>>,
}

/// Por que no se puede capturar.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// Dos elementos con el mismo nombre.
    Duplicated(Rc<str>),
    TooMany,
}

/// Donde esta una caja y cuanto mide, en px CSS respecto al viewport.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub width: f32,
    pub height: f32,
    /// De su caja de borde al viewport, como `matrix()`.
    pub matrix: [f32; 6],
}

impl Place {
    pub const NONE: Self = Self { width: 0.0, height: 0.0, matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] };

    /// La de la raiz: el viewport entero.
    fn viewport((width, height): (f32, f32)) -> Self {
        Self { width, height, ..Self::NONE }
    }
}

/// La imagen de antes de un nombre: las ordenes de pintado, con el origen de la caja en
/// (`margin`, `margin`) y en pixeles del dispositivo.
pub struct Shot {
    pub place: Place,
    pub list: Arc<DisplayList>,
    pub margin: f32,
    /// Distingue su contenido al calcular lo que cambia de un fotograma a otro.
    pub id: u64,
}

/// El elemento vivo de despues.
pub struct Live {
    pub node: NodeId,
    pub place: Place,
    /// Sus ordenes de pintado (ver [`keep`]).
    pub keep: Vec<bool>,
}

pub struct Group {
    pub name: Rc<str>,
    pub classes: Vec<Rc<str>>,
    pub old: Option<Shot>,
    pub new: Option<Live>,
}

/// Lo capturado de una transicion y lo que se sabe de despues.
#[derive(Default)]
pub struct Transition {
    pub groups: Vec<Group>,
    /// El viewport, en px CSS.
    pub viewport: (f32, f32),
    /// La hoja puesta, para no rehacer los estilos si no cambia.
    sheet: String,
}

/// Los elementos con nombre que tienen caja, en orden de pintado.
pub fn named(doc: &Document, styles: &StyleEngine, layout: &Layout) -> Result<Vec<Named>, Refused> {
    let mut found = Vec::new();
    for node in doc.descendants(doc.root()) {
        let Some(st) = styles.style(node) else { continue };
        let Some(Ident(name)) = &st.misc.view_transition_name.0 else { continue };
        if st.layout.display == Display::None || !layout.has_box(node) {
            continue;
        }
        if found.len() == MAX_NAMES {
            return Err(Refused::TooMany);
        }
        let classes = st.misc.view_transition_class.0.iter().map(|c| c.0.clone()).collect();
        found.push(Named { node, name: name.clone(), classes });
    }
    let mut seen = HashSet::new();
    if let Some(twice) = found.iter().find(|n| !seen.insert(n.name.clone())) {
        return Err(Refused::Duplicated(twice.name.clone()));
    }
    // En el orden en que se pintan; lo que no pinta nada, al final y en el del documento.
    let mut first: HashMap<NodeId, usize> = HashMap::new();
    for (at, item) in layout.paint().iter().enumerate() {
        if let Some((node, _)) = layout.paint_source(item) {
            first.entry(node).or_insert(at);
        }
    }
    found.sort_by_key(|n| first.get(&n.node).copied().unwrap_or(usize::MAX));
    Ok(found)
}

/// Que ordenes de pintado son de la imagen del elemento `target` de `named`: las suyas y las de
/// sus descendientes sin nombre, sin los efectos ni los recortes de sus antepasados (si sus
/// transformaciones, que lo dejan donde se ve). Con `None`, las que no son de ninguno.
pub fn keep(doc: &Document, layout: &Layout, named: &[Named], target: Option<NodeId>) -> Vec<bool> {
    let names: HashSet<NodeId> = named.iter().map(|n| n.node).collect();
    let mut owners: HashMap<NodeId, Option<NodeId>> = HashMap::new();
    let mut owner = |node: NodeId| {
        let mut path = Vec::new();
        let mut at = Some(node);
        let found = loop {
            let Some(n) = at else { break None };
            if let Some(&known) = owners.get(&n) {
                break known;
            }
            if names.contains(&n) {
                break Some(n);
            }
            path.push(n);
            at = doc.flat_parent(n);
        };
        owners.extend(path.into_iter().map(|n| (n, found)));
        found
    };
    let above: HashSet<NodeId> = std::iter::successors(target.and_then(|t| doc.flat_parent(t)), |&n| doc.flat_parent(n)).collect();
    // De cada grupo abierto: si se queda y de quien es, para las cajas sin nodo de dentro.
    let mut open: Vec<(bool, Option<NodeId>)> = Vec::new();
    let root = doc.document_element().filter(|r| names.contains(r));
    layout
        .paint()
        .iter()
        .map(|item| {
            if matches!(item.kind, PaintKind::PopTransform | PaintKind::PopClip | PaintKind::PopLayer | PaintKind::PopAnchor) {
                return open.pop().is_some_and(|o| o.0);
            }
            let node = layout.paint_source(item).map(|s| s.0);
            let own = node.map_or_else(|| open.last().map_or(root, |o| o.1), &mut owner);
            let moves = matches!(item.kind, PaintKind::PushTransform(_) | PaintKind::PushAnchor(_));
            let keep = own == target || (target.is_some() && moves && node.is_none_or(|n| above.contains(&n)));
            if moves || matches!(item.kind, PaintKind::PushClip | PaintKind::PushLayer) {
                open.push((keep, own));
            }
            keep
        })
        .collect()
}

/// Donde esta `node` ahora. La raiz es el viewport.
pub fn place(doc: &Document, layout: &Layout, node: NodeId, viewport: (f32, f32)) -> Option<Place> {
    if doc.document_element() == Some(node) {
        return Some(Place::viewport(viewport));
    }
    let (width, height) = layout.border_size(node)?;
    Some(Place { width, height, matrix: layout.client_transform(node)? })
}

impl Transition {
    /// Empieza con las imagenes de antes.
    pub fn new(viewport: (f32, f32), old: Vec<(Named, Shot)>) -> Self {
        let groups = old.into_iter().map(|(n, shot)| Group { name: n.name, classes: n.classes, old: Some(shot), new: None }).collect();
        Self { groups, viewport, sheet: String::new() }
    }

    /// Junta lo de despues (`new`, ya sin nombres repetidos) con lo de antes: los que siguen,
    /// en su sitio; los nuevos, detras.
    pub fn activate(&mut self, doc: &Document, layout: &Layout, new: Vec<Named>) {
        for n in &new {
            let Some(place) = place(doc, layout, n.node, self.viewport) else { continue };
            let live = Live { node: n.node, place, keep: keep(doc, layout, &new, Some(n.node)) };
            match self.groups.iter_mut().find(|g| g.name == n.name) {
                Some(g) => (g.new, g.classes) = (Some(live), n.classes.clone()),
                None => self.groups.push(Group { name: n.name.clone(), classes: n.classes.clone(), old: None, new: Some(live) }),
            }
        }
    }

    /// Vuelve a mirar, tras un layout, donde estan los elementos vivos y que pintan. Devuelve las
    /// ordenes que no son de ninguno.
    pub fn follow(&mut self, doc: &Document, layout: &Layout) -> Vec<bool> {
        let named: Vec<Named> =
            self.groups.iter().filter_map(|g| Some(Named { node: g.new.as_ref()?.node, name: g.name.clone(), classes: Vec::new() })).collect();
        for live in self.groups.iter_mut().filter_map(|g| g.new.as_mut()) {
            live.place = place(doc, layout, live.node, self.viewport).unwrap_or(live.place);
            live.keep = keep(doc, layout, &named, Some(live.node));
        }
        keep(doc, layout, &named, None)
    }

    /// Pone en los estilos el arbol de pseudoelementos, si cambio desde la ultima vez.
    pub fn style(&mut self, doc: &Document, styles: &mut StyleEngine) {
        let sheet = sheet::sheet(self.viewport, self.groups.iter().map(|g| (&*g.name, g.old.as_ref().map(|o| &o.place), g.new.as_ref().map(|n| &n.place))));
        if sheet == self.sheet {
            return;
        }
        let names = self
            .groups
            .iter()
            .map(|g| TransitionName { name: g.name.clone(), classes: g.classes.clone(), old: g.old.is_some(), new: g.new.is_some() })
            .collect();
        styles.set_transition(doc, Some((names, &sheet)));
        self.sheet = sheet;
    }
}
