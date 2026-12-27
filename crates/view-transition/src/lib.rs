//! Transiciones de vista del mismo documento (CSS View Transitions) sin guiones ni pintor: que
//! elementos se capturan, que ordenes de pintado son de cada uno, la hoja del agente de usuario
//! que anima el arbol de `::view-transition` y como se compone. La imagen "de antes" no es un mapa
//! de bits: son las ordenes de pintado del elemento, quietas; la de despues se pinta viva.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod compose;
mod control;
mod cross;
mod sheet;

pub use compose::Surface;
pub use control::{Controller, Stage, UPDATE_TIMEOUT};
pub use cross::{Captured, INBOUND_TIMEOUT, MAX_CAPTURE_BYTES, MAX_CAPTURE_PIXELS};
pub use sheet::absent;

use sillar_css::values::{Display, Ident};
use sillar_css::{StyleEngine, TransitionName, name_tree};
use sillar_dom::{Document, NodeId};
use sillar_gfx::DisplayList;
use sillar_layout::{Layout, PaintKind};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, Hash};
use std::rc::Rc;
use std::sync::Arc;

/// Lo que se graba alrededor de la caja de una imagen (sombras, contornos), en px CSS.
pub const MARGIN: f32 = 64.0;
/// Nombres que captura una transicion: con mas, se descarta.
pub const MAX_NAMES: usize = 256;

/// Un elemento con `view-transition-name`.
#[derive(Clone)]
pub struct Named {
    pub node: NodeId,
    pub name: Rc<str>,
    pub classes: Vec<Rc<str>>,
    /// Con `match-element`: el nombre es el del propio elemento y la pagina no lo ve.
    pub auto: bool,
}

/// El nombre de un elemento con `view-transition-name: match-element`, el mismo antes y despues
/// del cambio mientras sea el mismo nodo.
fn element_name(node: NodeId) -> Rc<str> {
    let id = BuildHasherDefault::<DefaultHasher>::default().hash_one(node);
    format!("-ua-auto-{id:016x}").into()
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
    /// Sus ordenes de pintado (ver [`split`]).
    pub items: Vec<u32>,
}

pub struct Group {
    pub name: Rc<str>,
    pub classes: Vec<Rc<str>>,
    pub auto: bool,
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
    for node in doc.shadow_including_inclusive_descendants(doc.root()) {
        let Some(st) = styles.style(node) else { continue };
        let Some(Ident(name)) = &st.misc.view_transition_name.0 else { continue };
        if st.layout.display == Display::None || !layout.has_box(node) {
            continue;
        }
        // El nombre es propio de su arbol y la transicion del documento solo atiende a los del
        // documento (css-view-transitions-1): los de `::part()` si, los de una sombra no.
        if name_tree(doc, node, st.name_scopes.view_transition_name) != doc.root() {
            continue;
        }
        if found.len() == MAX_NAMES {
            return Err(Refused::TooMany);
        }
        let classes = st.misc.view_transition_class.0.iter().map(|c| c.0.clone()).collect();
        let auto = &**name == "match-element";
        let name = if auto { element_name(node) } else { name.clone() };
        found.push(Named { node, name, classes, auto });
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

/// El reparto de las ordenes de pintado entre las imagenes, calculado de una vez para todos los
/// nombres.
pub struct Split {
    /// Las que no son de ningun elemento capturado.
    pub rest: Vec<bool>,
    /// Las de cada imagen, en el orden de `named`: sus indices, crecientes.
    pub of: Vec<Vec<u32>>,
}

/// Una orden vista por el reparto.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    /// Abre una transformacion o un ancla, que mueven tambien a lo de dentro de su elemento.
    Move,
    /// Abre un recorte o una capa.
    Open,
    /// Cierra lo ultimo abierto.
    Close,
    Draw,
}

/// De cada imagen son las ordenes de su elemento y de sus descendientes sin nombre, sin los efectos
/// ni los recortes de sus antepasados (si sus transformaciones, que lo dejan donde se ve).
pub fn split(doc: &Document, layout: &Layout, named: &[Named]) -> Split {
    let items = layout.paint().iter().map(|item| {
        let step = match item.kind {
            PaintKind::PopTransform | PaintKind::PopClip | PaintKind::PopLayer | PaintKind::PopAnchor => Step::Close,
            PaintKind::PushTransform(_) | PaintKind::PushAnchor(_) => Step::Move,
            PaintKind::PushClip | PaintKind::PushLayer => Step::Open,
            _ => Step::Draw,
        };
        (step, layout.paint_source(item).map(|s| s.0))
    });
    let nodes: Vec<NodeId> = named.iter().map(|n| n.node).collect();
    distribute(items, &nodes, doc.document_element(), |n| doc.flat_parent(n))
}

/// [`split`] sin documento ni layout. Pregunta el padre de cada nodo una sola vez, tengan cuantos
/// nombres tengan por encima.
fn distribute<N: Copy + Eq + Hash>(
    items: impl Iterator<Item = (Step, Option<N>)>,
    named: &[N],
    root: Option<N>,
    mut parent: impl FnMut(N) -> Option<N>,
) -> Split {
    let index: HashMap<N, usize> = named.iter().copied().zip(0..).collect();
    let mut parents: HashMap<N, Option<N>> = HashMap::new();
    let mut up = |n| *parents.entry(n).or_insert_with(|| parent(n));
    // De cada antepasado de un capturado, cuales tiene debajo.
    let mut below: HashMap<N, Vec<usize>> = HashMap::new();
    for (&node, i) in named.iter().zip(0..) {
        let mut at = up(node);
        while let Some(n) = at {
            below.entry(n).or_default().push(i);
            at = up(n);
        }
    }
    let mut owners: HashMap<N, Option<usize>> = HashMap::new();
    let mut path = Vec::new();
    let root = root.and_then(|r| index.get(&r).copied());
    let mut split = Split { rest: Vec::new(), of: vec![Vec::new(); named.len()] };
    // De cada grupo abierto: de quien es y, si mueve, su nodo.
    let mut open: Vec<(Option<usize>, Option<Option<N>>)> = Vec::new();
    for (at, (step, node)) in (0u32..).zip(items) {
        let (own, moved) = if step == Step::Close {
            let Some(group) = open.pop() else {
                split.rest.push(false);
                continue;
            };
            group
        } else {
            let own = match node {
                // Las cajas sin nodo son de quien las contiene.
                None => open.last().map_or(root, |o| o.0),
                Some(node) => {
                    let mut at = Some(node);
                    let found = loop {
                        let Some(n) = at else { break None };
                        if let Some(&i) = index.get(&n) {
                            break Some(i);
                        }
                        if let Some(&known) = owners.get(&n) {
                            break known;
                        }
                        path.push(n);
                        at = up(n);
                    };
                    owners.extend(path.drain(..).map(|n| (n, found)));
                    found
                }
            };
            let moved = (step == Step::Move).then_some(node);
            if matches!(step, Step::Move | Step::Open) {
                open.push((own, moved));
            }
            (own, moved)
        };
        split.rest.push(own.is_none());
        if let Some(i) = own {
            split.of[i].push(at);
        }
        match moved {
            Some(Some(n)) => {
                for &i in below.get(&n).into_iter().flatten().filter(|&&i| own != Some(i)) {
                    split.of[i].push(at);
                }
            }
            Some(None) => split.of.iter_mut().enumerate().filter(|l| own != Some(l.0)).for_each(|l| l.1.push(at)),
            None => {}
        }
    }
    split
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
        let groups = old.into_iter().map(|(n, shot)| Group { name: n.name, classes: n.classes, auto: n.auto, old: Some(shot), new: None }).collect();
        Self { groups, viewport, sheet: String::new() }
    }

    /// Junta lo de despues (`new`, ya sin nombres repetidos) con lo de antes: los que siguen,
    /// en su sitio; los nuevos, detras.
    /// Devuelve las ordenes que no son de ninguno.
    pub fn activate(&mut self, doc: &Document, layout: &Layout, new: Vec<Named>) -> Vec<bool> {
        let split = split(doc, layout, &new);
        for (n, items) in new.iter().zip(split.of) {
            let Some(place) = place(doc, layout, n.node, self.viewport) else { continue };
            let live = Live { node: n.node, place, items };
            match self.groups.iter_mut().find(|g| g.name == n.name) {
                Some(g) => (g.new, g.classes) = (Some(live), n.classes.clone()),
                None => self.groups.push(Group { name: n.name.clone(), classes: n.classes.clone(), auto: n.auto, old: None, new: Some(live) }),
            }
        }
        split.rest
    }

    /// Vuelve a mirar, tras un layout, donde estan los elementos vivos y que pintan. Devuelve las
    /// ordenes que no son de ninguno.
    pub fn follow(&mut self, doc: &Document, layout: &Layout) -> Vec<bool> {
        let named: Vec<Named> =
            self.groups.iter().filter_map(|g| Some(Named { node: g.new.as_ref()?.node, name: g.name.clone(), classes: Vec::new(), auto: g.auto })).collect();
        let split = split(doc, layout, &named);
        for (live, items) in self.groups.iter_mut().filter_map(|g| g.new.as_mut()).zip(split.of) {
            live.place = place(doc, layout, live.node, self.viewport).unwrap_or(live.place);
            live.items = items;
        }
        split.rest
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
            .map(|g| TransitionName { name: g.name.clone(), classes: g.classes.clone(), auto: g.auto, old: g.old.is_some(), new: g.new.is_some() })
            .collect();
        styles.set_transition(doc, Some((names, &sheet)));
        self.sheet = sheet;
    }
}

#[cfg(test)]
mod tests {
    use super::{Step, distribute};

    #[test]
    fn each_node_is_walked_once_whatever_the_number_of_names() {
        // Raiz 0, cuerpo 1 y, debajo, 200 con nombre con cinco hijos sin el.
        let named: Vec<u32> = (0..200).map(|i| 2 + 6 * i).collect();
        let items = named.iter().flat_map(|&n| (1..=5).map(move |k| (Step::Draw, Some(n + k))));
        let mut asked = 0;
        let split = distribute(items, &named, Some(0), |n| {
            asked += 1;
            match n {
                0 => None,
                1 => Some(0),
                n => Some(if (n - 2) % 6 == 0 { 1 } else { n - (n - 2) % 6 }),
            }
        });
        assert_eq!(asked, 2 + 200 * 6);
        assert_eq!(split.of.len(), 200);
        assert_eq!(split.of[1], [5, 6, 7, 8, 9]);
        assert!(split.rest.iter().all(|r| !r));
    }

    #[test]
    fn transforms_of_an_ancestor_go_with_what_they_move_and_effects_do_not() {
        // 0 > 1 > (2 con nombre > 3, 4).
        let parent = |n: u32| [None, Some(0), Some(1), Some(2), Some(1)][n as usize];
        let items = [
            (Step::Move, Some(1)),
            (Step::Open, Some(1)),
            (Step::Draw, Some(3)),
            (Step::Draw, Some(4)),
            (Step::Open, Some(2)),
            (Step::Draw, None),
            (Step::Close, None),
            (Step::Close, None),
            (Step::Close, None),
            (Step::Close, None),
        ];
        let split = distribute(items.into_iter(), &[2], Some(0), parent);
        assert_eq!(split.of, [vec![0, 2, 4, 5, 6, 8]]);
        assert_eq!(split.rest, [true, true, false, true, false, false, false, true, true, false]);
    }
}
