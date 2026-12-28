//! Lo que se guarda mientras alguien escucha, para rehacer tras un cambio solo lo afectado y
//! mandar solo lo que cambia. Lo tiene quien pregunta: sin el, nada.
//!
//! Lo caro son los nombres y descripciones, y se conservan. De cada nodo del DOM se toma la huella
//! de todo lo que un nombre lee de el; si cambia, se olvidan los nombres que pudieron leerlo: el
//! suyo, los de sus antepasados y los de quienes apuntan a cualquiera de ellos. El resto del arbol
//! (papeles, estados, tablas, rectangulos) se calcula cada vez y se compara con lo mandado.

use crate::live::Regions;
use crate::tree::{self, Parts};
use crate::util::html;
use crate::{Query, Source};
use sillar_a11y::{Change, Content, NodeData, NodeId as Id, Prop, Range, Rect, TextLine};
use sillar_css::PseudoElement;
use sillar_css::values::Display;
use sillar_dom::{NodeData as Dom, NodeId};
use sillar_editing::forms::choices;
use sillar_layout::Part;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::mem::discriminant;

/// El nombre y la descripcion de un elemento, con lo que costaron del presupuesto.
pub(crate) struct Cached {
    name: String,
    description: String,
    cost: usize,
}

/// Lo ultimo que se mando de un nodo.
#[derive(Clone, Copy, PartialEq)]
struct Sent {
    data: u64,
    children: u64,
    parent: Id,
}

/// Lo de la llamada anterior sobre un documento. Uno nuevo no reserva nada. Si quien recibe los
/// cambios pierde su arbol, se empieza con otro.
#[derive(Default)]
pub struct Memory {
    hasher: RandomState,
    defaults: u64,
    seen: HashMap<NodeId, u64>,
    names: HashMap<NodeId, Cached>,
    sent: HashMap<Id, Sent>,
    scrolls: HashMap<Id, (f32, f32)>,
    regions: Regions,
    computed: usize,
}

impl Query<'_> {
    /// El nombre y la descripcion de `n`: los guardados, si siguen valiendo y el presupuesto
    /// alcanza para lo que costaron, o calculados.
    pub(crate) fn labels(&mut self, n: NodeId) -> (String, String) {
        if let Some(c) = self.kept.as_ref().and_then(|k| k.get(&n))
            && self.names.left > c.cost
        {
            self.names.left -= c.cost;
            return (c.name.clone(), c.description.clone());
        }
        let before = self.names.left;
        let name = self.name(n);
        let description = self.description(n, &name);
        self.computed += 1;
        let (left, cost) = (self.names.left, before - self.names.left);
        // Sin presupuesto puede haber salido cortado: no se guarda.
        if let Some(kept) = self.kept.as_mut().filter(|_| left > 0) {
            kept.insert(n, Cached { name: name.clone(), description: description.clone(), cost });
        }
        (name, description)
    }

    /// La huella de lo que un nombre lee de un nodo (lo de sus hijos es de ellos).
    fn fingerprint(&mut self, n: NodeId, hasher: &RandomState) -> u64 {
        let doc = self.src.doc;
        let mut h = hasher.build_hasher();
        self.index.parent_of(doc, n).hash(&mut h);
        let e = match doc.get(n).map(|x| &x.data) {
            Some(Dom::Element(e)) => e,
            Some(Dom::Text(t)) => {
                t.hash(&mut h);
                return h.finish();
            }
            _ => return h.finish(),
        };
        discriminant(&e.namespace).hash(&mut h);
        e.name.as_str().hash(&mut h);
        for a in &e.attributes {
            (a.namespace.is_some(), &*a.name.as_str(), &*a.value).hash(&mut h);
        }
        let p = self.place(n);
        (p.gone, p.invisible, p.inert, p.sectioning, p.scoped, p.list, p.table).hash(&mut h);
        let role = self.role(n);
        (role.role as u8, role.token).hash(&mut h);
        if let Some(s) = self.src.styles.style(n) {
            discriminant(&s.layout.display).hash(&mut h);
            discriminant(&s.layout.content_visibility).hash(&mut h);
            discriminant(&s.inherited.visibility).hash(&mut h);
            discriminant(&s.text.text_transform).hash(&mut h);
            discriminant(&s.text.white_space_collapse).hash(&mut h);
            s.rare.webkit_text_security.mask().hash(&mut h);
        }
        for child in doc.flat_children(n) {
            child.hash(&mut h);
        }
        self.index.labelled_by.get(&n).hash(&mut h);
        self.index.described_by.get(&n).hash(&mut h);
        self.index.labels.get(&n).hash(&mut h);
        self.index.owned.get(&n).hash(&mut h);
        self.index.suggests.contains(&n).hash(&mut h);
        for (part, pseudo) in [(Part::Marker, PseudoElement::Marker), (Part::Before, PseudoElement::Before), (Part::After, PseudoElement::After)] {
            if let Some(text) = self.generated(n, part) {
                let block = self.src.styles.pseudo_style(n, pseudo).is_some_and(|s| !matches!(s.layout.display, Display::Inline | Display::Contents));
                (discriminant(&part), text, block).hash(&mut h);
            }
        }
        if matches!(&*html(e), "input" | "textarea") {
            let forms = self.src.forms;
            forms.was_password(n).hash(&mut h);
            // De un secreto solo importa que lo es.
            if !self.secret(n, e) {
                forms.value(doc, n).hash(&mut h);
            }
        } else if e.is_html("select") {
            let list = choices(doc, n);
            for i in self.src.forms.selected(doc, n, &list) {
                (list[i].node, &list[i].label).hash(&mut h);
            }
        }
        h.finish()
    }

    /// Las huellas de todo el documento y lo que cambio respecto a `before`.
    fn changed(&mut self, before: &HashMap<NodeId, u64>, hasher: &RandomState) -> (HashMap<NodeId, u64>, Vec<NodeId>) {
        let doc = self.src.doc;
        let mut now = HashMap::with_capacity(before.len());
        let mut changed = Vec::new();
        let mut roots = vec![doc.root()];
        while let Some(root) = roots.pop() {
            for n in doc.descendants(root) {
                roots.extend(doc.shadow_root(n));
                let print = self.fingerprint(n, hasher);
                if before.get(&n) != Some(&print) {
                    changed.push(n);
                }
                now.insert(n, print);
            }
        }
        (now, changed)
    }

    /// Todo lo cuyo nombre pudo leer algo de lo que cambio.
    fn affected(&self, mut queue: Vec<NodeId>) -> HashSet<NodeId> {
        let doc = self.src.doc;
        // Quien lee a quien, al reves que las referencias.
        let mut readers: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for (&from, to) in self.index.labelled_by.iter().chain(&self.index.described_by) {
            to.iter().for_each(|&t| readers.entry(t).or_default().push(from));
        }
        for (&control, labels) in &self.index.labels {
            labels.iter().for_each(|&l| readers.entry(l).or_default().push(control));
        }
        let mut out = HashSet::new();
        while let Some(n) = queue.pop() {
            if !out.insert(n) {
                continue;
            }
            queue.extend(self.index.parent_of(doc, n));
            queue.extend(doc.flat_parent(n));
            queue.extend(doc.shadow_including_parent(n));
            queue.extend(readers.get(&n).into_iter().flatten());
            // La imagen de una figura se nombra con su pie.
            if doc.element(n).is_some_and(|e| e.is_html("figure")) {
                queue.extend(doc.children(n).filter(|&c| doc.element(c).is_some_and(|e| e.is_html("img"))));
            }
        }
        out
    }
}

fn bits(r: Rect) -> [u32; 4] {
    [r.x, r.y, r.width, r.height].map(f32::to_bits)
}

/// La huella de un nodo sin sus hijos. Sin `..`: un campo nuevo no se puede quedar fuera.
fn print(hasher: &RandomState, data: &NodeData) -> u64 {
    let mut h = hasher.build_hasher();
    let NodeData { role, states, rect, props, content } = data;
    (*role as u8, states.bits(), bits(*rect)).hash(&mut h);
    for p in props {
        match p {
            Prop::Str(k, v) => (0u8, k, v).hash(&mut h),
            Prop::Int(k, v) => (1u8, k, v).hash(&mut h),
            Prop::Related(k, v) => (2u8, k, v).hash(&mut h),
        }
    }
    match content {
        Content::Element { value, range, children: _ } => {
            (0u8, value).hash(&mut h);
            if let Some(Range { now, min, max, step }) = range.as_deref() {
                [now, min, max, step].map(|v| v.map(f64::to_bits)).hash(&mut h);
            }
        }
        Content::Text(t) => {
            (1u8, &t.text).hash(&mut h);
            for &TextLine { start, end, new_line, rect } in &t.lines {
                (start, end, new_line, bits(rect)).hash(&mut h);
            }
        }
        Content::Secret { chars } => (2u8, chars).hash(&mut h),
    }
    h.finish()
}

impl Memory {
    /// Los cambios desde la llamada anterior (la primera, el arbol entero) y los anuncios de las
    /// regiones vivas (la primera, ninguno).
    pub fn update(&mut self, src: Source) -> Vec<Change> {
        let doc = src.doc;
        let names = src.names;
        let defaults = self.hasher.hash_one((names.submit, names.reset, names.details));
        if std::mem::replace(&mut self.defaults, defaults) != defaults {
            self.names.clear();
        }
        let mut q = Query::new(src);
        let (seen, changed) = q.changed(&self.seen, &self.hasher);
        let affected = q.affected(changed);
        let mut kept = std::mem::take(&mut self.names);
        kept.retain(|n, _| seen.contains_key(n) && !affected.contains(n));
        self.seen = seen;
        q.kept = Some(kept);
        let parts = tree::build(&mut q);
        self.names = q.kept.take().unwrap_or_default();
        self.computed = q.computed;
        let said = self.regions.update(doc, &parts.built);
        let mut changes = self.diff(parts);
        changes.extend(said.into_iter().map(Change::Announce));
        changes
    }

    /// Cuantos nombres se calcularon en la ultima llamada: para las pruebas.
    #[doc(hidden)]
    pub fn computed(&self) -> usize {
        self.computed
    }

    /// Lo que hay que mandar para que quien tiene lo de antes tenga lo de ahora.
    fn diff(&mut self, parts: Parts) -> Vec<Change> {
        let Parts { built, scrolls, focus } = parts;
        let mut parent: Vec<Id> = vec![Id(0); built.nodes.len()];
        for (id, _, children) in &built.nodes {
            for c in children {
                if let Some(&at) = built.at.get(c) {
                    parent[at] = *id;
                }
            }
        }
        // Los que no estaban o cambian de sitio, con todo lo suyo: van enteros.
        let mut fresh: HashSet<Id> = HashSet::new();
        let mut now = HashMap::with_capacity(built.nodes.len());
        let mut changes = Vec::new();
        for (i, (id, mut data, children)) in built.nodes.into_iter().enumerate() {
            let sent = Sent { data: print(&self.hasher, &data), children: self.hasher.hash_one(&children), parent: parent[i] };
            let old = self.sent.get(&id).filter(|o| o.parent == sent.parent && !fresh.contains(&sent.parent)).copied();
            if old.is_none() {
                fresh.insert(id);
            }
            now.insert(id, sent);
            if old == Some(sent) {
                continue;
            }
            if let Content::Element { children: c, .. } = &mut data.content {
                *c = old.is_none_or(|o| o.children != sent.children).then_some(children);
            }
            changes.push(Change::Node(id, data));
        }
        let mut scrolled = HashMap::new();
        for change in scrolls {
            if let Change::Scroll { node, x, y } = change {
                if fresh.contains(&node) || self.scrolls.get(&node) != Some(&(x, y)) {
                    changes.push(change);
                }
                scrolled.insert(node, (x, y));
            }
        }
        // Lo que ya no desplaza vuelve a su sitio.
        for (&node, &old) in &self.scrolls {
            if !scrolled.contains_key(&node) && old != (0.0, 0.0) && now.contains_key(&node) && !fresh.contains(&node) {
                changes.push(Change::Scroll { node, x: 0.0, y: 0.0 });
            }
        }
        (self.sent, self.scrolls) = (now, scrolled);
        changes.push(Change::Focus(focus));
        changes
    }
}
