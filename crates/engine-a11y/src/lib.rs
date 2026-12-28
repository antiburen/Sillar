//! Del DOM, los estilos, las cajas y los formularios de un documento, lo que ve un lector de
//! pantalla: que nodos entran, su papel (WAI-ARIA, HTML-AAM, SVG-AAM) y su nombre y descripcion
//! (ACCNAME), sus estados, valores, tablas, rectangulos, lineas de texto y anuncios. Sin nadie que
//! pregunte no se calcula ni se reserva nada; quien escucha guarda una [`Memory`].
//!
//! Todo lo de la pagina es hostil: no hay recursion (el arbol y el nombre se recorren con pilas
//! propias), cada `IDREF`, `label` y `aria-owns` se resuelve en una pasada y el trabajo de los
//! nombres tiene un tope proporcional al documento.
//!
//! Cada nodo lleva su rectangulo y cada texto sus trozos de linea. Un campo secreto sale siempre como
//! [`Content::Secret`](sillar_a11y::Content::Secret), que no tiene donde poner su valor.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod geom;
mod grid;
mod index;
mod live;
mod memory;
mod name;
mod place;
mod role;
mod sets;
mod state;
mod table;
mod tree;
mod util;
mod value;

use sillar_css::StyleEngine;
use sillar_dom::{Document, NodeId};
use sillar_editing::forms::Forms;
use sillar_layout::Layout;

pub use memory::Memory;
pub use tree::node_id;

/// Los nombres que el navegador pone a lo que la pagina deja sin ninguno, en su idioma.
#[derive(Clone, Copy)]
pub struct DefaultNames<'a> {
    pub submit: &'a str,
    pub reset: &'a str,
    pub details: &'a str,
}

/// Lo que presta el motor. Los estilos y las cajas tienen que estar al dia.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub doc: &'a Document,
    pub styles: &'a StyleEngine,
    pub layout: &'a Layout,
    pub forms: &'a Forms,
    /// El dialogo modal de encima: lo de fuera es inerte.
    pub modal: Option<NodeId>,
    pub focus: Option<NodeId>,
    pub names: DefaultNames<'a>,
}

/// Lo calculado para un elemento, como lo pide `testdriver`. Solo para pruebas: ninguna pagina
/// puede verlo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Computed {
    /// El papel de ARIA; vacio si el elemento no tiene ninguno o no esta en el documento.
    pub role: &'static str,
    pub name: String,
    pub description: String,
}

/// Una consulta sobre un documento que no cambia mientras dura.
pub(crate) struct Query<'a> {
    pub src: Source<'a>,
    pub index: index::Index,
    pub places: place::Places,
    pub tables: table::Tables,
    pub names: name::Work,
    /// El elemento con el foco y sus antepasados, que no se pueden esconder.
    pub focus_chain: std::collections::HashSet<NodeId>,
    /// Los nombres de la llamada anterior que siguen valiendo, si hay quien los guarde.
    pub kept: Option<std::collections::HashMap<NodeId, memory::Cached>>,
    /// Nombres calculados.
    pub computed: usize,
    /// Lo ya mirado para saber si un `<fieldset disabled>` desactiva algo.
    pub fieldsets: std::cell::RefCell<util::Fieldsets>,
    /// Las opciones elegidas de cada `<select>` ya mirado.
    pub chosen: std::collections::HashMap<NodeId, std::collections::HashSet<NodeId>>,
}

impl<'a> Query<'a> {
    fn new(src: Source<'a>) -> Query<'a> {
        let index = index::Index::new(&src);
        let names = name::Work::new(src.doc.len());
        let focus_chain = std::iter::successors(src.focus, |&n| src.doc.shadow_including_parent(n)).collect();
        Query {
            src,
            index,
            places: Default::default(),
            tables: Default::default(),
            names,
            focus_chain,
            chosen: Default::default(),
            kept: None,
            computed: 0,
            fieldsets: Default::default(),
        }
    }
}

/// El arbol entero del documento: un [`Change::Node`](sillar_a11y::Change::Node) por nodo, con el
/// documento en [`NodeId::ROOT`](sillar_a11y::NodeId::ROOT), y el foco. Los nombres de cada nodo
/// del DOM salen de [`node_id`].
pub fn tree(src: Source) -> Vec<sillar_a11y::Change> {
    tree::build(&mut Query::new(src)).into_changes()
}

/// [`computed`] del elemento al que se llega desde el documento bajando por `path` (un hijo, o
/// `None`: la raiz de sombra).
pub fn computed_at(src: Source, path: &[Option<usize>]) -> Computed {
    let node = path.iter().try_fold(src.doc.root(), |n, step| match *step {
        Some(i) => src.doc.children(n).nth(i),
        None => src.doc.shadow_root(n),
    });
    node.map(|n| computed(src, n)).unwrap_or_default()
}

/// El papel, el nombre y la descripcion de un elemento.
pub fn computed(src: Source, node: NodeId) -> Computed {
    if src.doc.element(node).is_none() || !src.doc.is_connected(node) {
        return Computed::default();
    }
    let mut q = Query::new(src);
    let role = q.role(node).computed_name();
    let name = q.name(node);
    let description = q.description(node, &name);
    Computed { role, name, description }
}
