//! El arbol: que nodos del documento entran, en que orden y colgando de quien. Se recorre el
//! arbol aplanado (con lo que mueve `aria-owns`) con una pila propia; lo que no entra deja a sus
//! hijos en el padre.

use crate::Query;
use crate::role::global_aria;
use crate::util::{blank, child_element, html, input_type, is_true, said};
use sillar_a11y::limits::{MAX_DEPTH, MAX_NODE_TEXT, MAX_NODES_PER_DOC, MAX_SECRET, MAX_STRING, MAX_TEXT_PER_DOC, clip};
use sillar_a11y::{Change, Content, NodeData, NodeId as Id, Role, StrKey, TextRun};
use sillar_css::values::{Display, WhiteSpaceCollapse};
use sillar_dom::{Element, Namespace, NodeId};
use sillar_layout::Part;
use std::borrow::Cow;

/// Bytes de nombres y descripciones de un documento: con el texto y los nodos, caben en lo que
/// el navegador admite de una pestana.
const MAX_NAMES_PER_DOC: usize = 8 << 20;

const PART_SHIFT: u32 = 28;
const BEFORE: u32 = 1;
const AFTER: u32 = 2;
const MARKER: u32 = 3;
const SUMMARY: u32 = 4;
/// Los trozos siguientes de un texto que no cabe en un nodo.
const CHUNK: u32 = 0x8000_0000;

/// El id de un nodo del DOM en el arbol: la raiz es el documento y el 0 no vale. El mismo
/// mientras el nodo viva; el hueco de uno que se libera lo puede ocupar otro.
pub fn node_id(n: NodeId) -> Id {
    Id(n.index() as u32 + 2)
}

fn part_id(n: NodeId, part: u32) -> Id {
    Id(node_id(n).0 | part << PART_SHIFT)
}

#[derive(Clone, Copy)]
enum What {
    Node(NodeId),
    Pseudo(NodeId, Part),
    /// El `<summary>` que pone el navegador a un `<details>` sin ninguno.
    Summary(NodeId),
}

#[derive(Clone, Copy)]
struct Frame {
    what: What,
    /// Posicion en `nodes` del padre.
    parent: usize,
    depth: usize,
    /// Bajo un papel cuyos hijos son de adorno: solo queda el texto y lo que tiene el foco.
    leaves: Option<Leaves>,
}

#[derive(Clone, Copy, PartialEq)]
enum Leaves {
    Text,
    /// Ni el texto: es parte de una imagen.
    Nothing,
}

#[derive(Default)]
struct Built {
    nodes: Vec<(Id, NodeData, Vec<Id>)>,
    text: usize,
    names: usize,
    chunks: u32,
}

impl Built {
    /// Anade un nodo y devuelve su posicion, si cabe.
    fn push(&mut self, parent: usize, id: Id, data: NodeData) -> Option<usize> {
        if self.nodes.len() >= MAX_NODES_PER_DOC {
            return None;
        }
        self.nodes[parent].2.push(id);
        self.nodes.push((id, data, Vec::new()));
        Some(self.nodes.len() - 1)
    }

    /// Un texto, partido si no cabe en un nodo.
    fn push_text(&mut self, parent: usize, mut id: Id, mut text: &str) {
        text = clip(text, MAX_TEXT_PER_DOC - self.text);
        while !text.is_empty() {
            let piece = clip(text, MAX_NODE_TEXT);
            let mut data = NodeData::new(Role::Text);
            data.content = Content::Text(TextRun { text: piece.into(), lines: Box::default() });
            if self.push(parent, id, data).is_none() {
                return;
            }
            self.text += piece.len();
            text = &text[piece.len()..];
            id = Id(CHUNK | self.chunks);
            self.chunks += 1;
        }
    }

    fn name(&mut self, data: &mut NodeData, key: StrKey, value: &str) {
        let value = clip(clip(value, MAX_STRING), MAX_NAMES_PER_DOC - self.names);
        if !value.is_empty() {
            self.names += value.len();
            *data = std::mem::replace(data, NodeData::new(Role::Generic)).str(key, value);
        }
    }
}

/// Los papeles cuyos hijos son de adorno (WAI-ARIA, «Children Presentational: True»).
fn leaves(role: Role) -> Option<Leaves> {
    use Role as R;
    match role {
        R::Img | R::GraphicsSymbol => Some(Leaves::Nothing),
        R::Button
        | R::Checkbox
        | R::MenuItemCheckbox
        | R::MenuItemRadio
        | R::Meter
        | R::Option
        | R::ProgressBar
        | R::Radio
        | R::ScrollBar
        | R::Separator
        | R::Slider
        | R::Switch
        | R::Tab => Some(Leaves::Text),
        _ => None,
    }
}

/// Lo que no es contenido aunque tenga hijos.
fn skipped(e: &Element) -> bool {
    match e.namespace {
        Namespace::Html => {
            matches!(&*e.name.as_str(), "head" | "script" | "style" | "template" | "noscript" | "title" | "meta" | "link" | "base")
                || e.name == *"input" && input_type(e) == "hidden"
        }
        Namespace::Svg => matches!(&*e.name.as_str(), "defs" | "title" | "desc" | "metadata" | "script" | "style"),
        _ => false,
    }
}

impl Query<'_> {
    /// Si un generico dice algo de si y por eso entra.
    fn telling(&self, n: NodeId, e: &Element) -> bool {
        said(e, "aria-label").is_some()
            || self.index.labelled_by.contains_key(&n)
            || self.index.described_by.contains_key(&n)
            || said(e, "title").is_some()
            || e.attr("aria-live").is_some()
            || global_aria(e) && !is_true(e, "aria-hidden") && e.attr("aria-hidden").is_none()
            || self.focusable(n)
            || self.src.focus == Some(n)
    }

    /// El nodo de un elemento, si entra, con lo que les queda a sus hijos.
    fn element(&mut self, built: &mut Built, frame: Frame, n: NodeId, e: &Element) -> (Option<usize>, Option<Leaves>) {
        let place = self.place(n);
        let role = self.role(n).role;
        let root = matches!(&*html(e), "html" | "body");
        let mut inherited = frame.leaves;
        let emit = !place.invisible
            && !place.inert
            && role != Role::None
            && (role != Role::Generic || !root && self.telling(n, e))
            && (inherited.is_none() || self.focusable(n));
        if !emit {
            return (None, inherited);
        }
        let password = &*html(e) == "input" && input_type(e) == "password";
        let mut data = NodeData::new(if password { Role::PasswordInput } else { role });
        if password || self.secret(n, e) {
            // Cada punto cuenta como texto del documento.
            let room = (MAX_TEXT_PER_DOC - built.text) / '\u{2022}'.len_utf8();
            let chars = self.src.forms.value(self.src.doc, n).chars().take(room.min(MAX_SECRET as usize)).count();
            built.text += chars * '\u{2022}'.len_utf8();
            data.content = Content::Secret { chars: chars as u32 };
        }
        if built.names < MAX_NAMES_PER_DOC {
            let name = self.name(n);
            let description = self.description(n, &name);
            built.name(&mut data, StrKey::Name, &name);
            built.name(&mut data, StrKey::Description, &description);
        }
        let at = built.push(frame.parent, node_id(n), data);
        inherited = leaves(role).or(inherited);
        (at, inherited)
    }

    /// Lo que cuelga de `n`, en orden.
    fn inside(&mut self, n: NodeId, e: &Element) -> Vec<What> {
        let doc = self.src.doc;
        // Lo de dentro de estos no es de la pagina, o es el valor del control.
        if matches!(&*html(e), "iframe" | "video" | "audio" | "textarea" | "input") {
            return Vec::new();
        }
        let select = e.is_html("select") || e.is_html("optgroup");
        let summary = e.is_html("summary");
        let mut out = Vec::new();
        for part in [Part::Marker, Part::Before] {
            if !(summary && part == Part::Marker) {
                out.push(What::Pseudo(n, part));
            }
        }
        if e.is_html("details") && child_element(doc, n, |c| c.is_html("summary")).is_none() {
            out.push(What::Summary(n));
        }
        for c in self.children(n, MAX_NODES_PER_DOC) {
            if !select || doc.element(c).is_some_and(|c| matches!(&*html(c), "option" | "optgroup")) {
                out.push(What::Node(c));
            }
        }
        out.push(What::Pseudo(n, Part::After));
        out
    }

    /// Si entre dos cosas en linea hay un blanco que las separa.
    fn separates(&self, n: NodeId) -> bool {
        let doc = self.src.doc;
        let inline = |x: Option<NodeId>| {
            x.is_some_and(|x| {
                doc.element(x).is_none()
                    || self.src.styles.style(x).is_some_and(|s| matches!(s.layout.display, Display::Inline | Display::InlineBlock | Display::Contents))
            })
        };
        let node = doc.get(n);
        inline(node.and_then(|x| x.prev_sibling())) && inline(node.and_then(|x| x.next_sibling()))
    }

    fn text(&mut self, built: &mut Built, frame: Frame, n: NodeId) {
        let place = self.place(n);
        if place.hidden() || place.inert || frame.leaves == Some(Leaves::Nothing) {
            return;
        }
        let doc = self.src.doc;
        let Some(text) = doc.get(n).and_then(|x| x.as_text()) else { return };
        let parent = doc.flat_parent(n).and_then(|p| self.src.styles.style(p));
        let kept = parent.is_some_and(|s| s.text.white_space_collapse != WhiteSpaceCollapse::Collapse);
        let text = clip(text, MAX_TEXT_PER_DOC - built.text);
        let mut shown = self.shown_text(n, text);
        if !kept {
            if blank(&shown) {
                if !self.separates(n) {
                    return;
                }
                shown = Cow::Borrowed(" ");
            } else {
                shown = collapse_runs(&shown).into();
            }
        }
        built.push_text(frame.parent, node_id(n), &shown);
    }
}

/// Cada serie de blancos, en uno.
fn collapse_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if !crate::util::is_space(c) {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

pub(crate) fn build(q: &mut Query) -> Vec<Change> {
    let doc = q.src.doc;
    let mut built = Built::default();
    let mut root = NodeData::new(Role::Document);
    if let Some(title) = q.index.title {
        let text: String = doc.children(title).filter_map(|c| doc.get(c)?.as_text()).map(|t| clip(t, MAX_STRING)).take(64).collect();
        let text = crate::util::words(clip(&text, MAX_STRING)).collect::<Vec<_>>().join(" ");
        built.name(&mut root, StrKey::Name, &text);
    }
    built.nodes.push((Id::ROOT, root, Vec::new()));
    let top = |n| Frame { what: What::Node(n), parent: 0, depth: 1, leaves: None };
    let mut stack: Vec<Frame> = doc.children(doc.root()).map(top).collect();
    stack.reverse();
    let mut focus = None;
    while let Some(frame) = stack.pop() {
        if built.nodes.len() >= MAX_NODES_PER_DOC {
            break;
        }
        match frame.what {
            What::Node(n) => {
                // El indice no cabe junto a la parte: no pasa con un DOM que quepa en memoria.
                if n.index() >= (1 << PART_SHIFT) - 2 {
                    continue;
                }
                let Some(e) = doc.element(n) else {
                    q.text(&mut built, frame, n);
                    continue;
                };
                if skipped(e) || q.place(n).gone {
                    continue;
                }
                let (at, leaves) = q.element(&mut built, frame, n, e);
                if at.is_some() && q.src.focus == Some(n) {
                    focus = Some(node_id(n));
                }
                // Los niveles se acaban: lo de mas abajo se queda de hermano.
                let (parent, depth) = match at {
                    Some(at) if frame.depth + 2 < MAX_DEPTH => (at, frame.depth + 1),
                    _ => (frame.parent, frame.depth),
                };
                let below = q.inside(n, e);
                stack.extend(below.into_iter().rev().map(|what| Frame { what, parent, depth, leaves }));
            }
            What::Pseudo(n, part) => {
                let place = q.place(n);
                if place.hidden() || place.inert || frame.leaves == Some(Leaves::Nothing) {
                    continue;
                }
                let tag = match part {
                    Part::Before => BEFORE,
                    Part::After => AFTER,
                    _ => MARKER,
                };
                if let Some(text) = q.generated(n, part) {
                    built.push_text(frame.parent, part_id(n, tag), &text);
                }
            }
            What::Summary(n) => {
                if q.place(n).hidden() || q.place(n).inert {
                    continue;
                }
                let mut data = NodeData::new(Role::Summary);
                built.name(&mut data, StrKey::Name, q.src.names.details);
                built.push(frame.parent, part_id(n, SUMMARY), data);
            }
        }
    }
    let mut changes: Vec<Change> = built
        .nodes
        .into_iter()
        .map(|(id, mut data, children)| {
            if let Content::Element { children: c, .. } = &mut data.content {
                *c = Some(children);
            }
            Change::Node(id, data)
        })
        .collect();
    changes.push(Change::Focus(focus));
    changes
}
