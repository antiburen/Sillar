//! Lo que hay que mirar en todo el documento, en una pasada: los id de cada arbol, a que apunta
//! cada `IDREF`, las etiquetas de cada control, `aria-owns` y los mapas de imagen.

use crate::Source;
use crate::util::{html, input_type, is_space, is_true, words};
use sillar_css::values::{Display, Visibility};
use sillar_dom::{Document, NodeId};
use std::collections::{HashMap, HashSet, VecDeque};

/// Referencias que se miran de un mismo atributo.
pub(crate) const MAX_REFS: usize = sillar_a11y::limits::MAX_RELATIONS;

#[derive(Default)]
pub(crate) struct Index {
    pub labelled_by: HashMap<NodeId, Vec<NodeId>>,
    pub described_by: HashMap<NodeId, Vec<NodeId>>,
    /// Las `<label>` de cada control, en orden.
    pub labels: HashMap<NodeId, Vec<NodeId>>,
    /// Quien ha movido un elemento bajo si: `aria-owns`, o la imagen de un `<area>`.
    pub owner: HashMap<NodeId, NodeId>,
    pub owned: HashMap<NodeId, Vec<NodeId>>,
    /// Los `<input>` con un `list` que apunta a un `<datalist>`.
    pub suggests: HashSet<NodeId>,
    pub title: Option<NodeId>,
    /// El popover que abre o cierra cada boton.
    pub invokes: HashMap<NodeId, NodeId>,
}

fn labelable(doc: &Document, n: NodeId) -> bool {
    doc.element(n).is_some_and(|e| match &*html(e) {
        "button" | "meter" | "output" | "progress" | "select" | "textarea" => true,
        "input" => input_type(e) != "hidden",
        _ => doc.is_form_associated(n),
    })
}

/// Si ningun usuario lo ve: sin estilo (dentro de `display: none`), sin caja o invisible.
fn unseen(src: &Source, n: NodeId) -> bool {
    src.styles.style(n).is_none_or(|s| s.layout.display == Display::None || s.inherited.visibility != Visibility::Visible)
}

/// Los atributos con referencias de un elemento de un arbol.
struct Referrer<'a> {
    node: NodeId,
    labelled_by: Option<&'a str>,
    described_by: Option<&'a str>,
    owns: Option<&'a str>,
    label_for: Option<&'a str>,
    list: Option<&'a str>,
    invokes: Option<&'a str>,
}

impl Index {
    pub fn new(src: &Source) -> Index {
        let doc = src.doc;
        let mut x = Index::default();
        let mut roots = VecDeque::from([doc.root()]);
        let mut owns = Vec::new();
        // Las imagenes con mapa de cada arbol: (nombre del mapa, imagen).
        let mut maps: HashMap<(NodeId, &str), NodeId> = HashMap::new();
        let mut areas = Vec::new();
        // El puesto de cada `<label>` en la pasada.
        let mut order: HashMap<NodeId, usize> = HashMap::new();
        while let Some(root) = roots.pop_front() {
            let mut ids: HashMap<&str, NodeId> = HashMap::new();
            let mut referrers: Vec<Referrer> = Vec::new();
            // Etiquetas abiertas que aun no tienen control, y los mapas en los que se esta.
            let mut pending: Vec<NodeId> = Vec::new();
            let mut map: Vec<(NodeId, &str)> = Vec::new();
            let mut at = doc.get(root).and_then(|r| r.first_child());
            while let Some(n) = at {
                if let Some(e) = doc.element(n) {
                    if let Some(id) = e.id().filter(|i| !i.is_empty()) {
                        ids.entry(id).or_insert(n);
                    }
                    if let Some(s) = doc.shadow_root(n) {
                        roots.push_back(s);
                    }
                    let tag = &*html(e);
                    if tag == "label" {
                        order.insert(n, order.len());
                    }
                    if labelable(doc, n) {
                        for l in pending.drain(..) {
                            x.labels.entry(n).or_default().push(l);
                        }
                    }
                    match tag {
                        "label" if e.attr("for").is_none() => pending.push(n),
                        "map" => {
                            if let Some(name) = e.attr("name").or_else(|| e.id()).filter(|v| !v.is_empty()) {
                                map.push((n, name));
                            }
                        }
                        "area" => {
                            if let Some(&(_, name)) = map.last() {
                                areas.push((root, name, n));
                            }
                        }
                        "img" => {
                            if let Some(name) = e.attr("usemap").and_then(|u| u.split_once('#')).map(|u| u.1).filter(|u| !u.is_empty())
                                && !unseen(src, n)
                            {
                                maps.entry((root, name)).or_insert(n);
                            }
                        }
                        "title" if x.title.is_none() && root == doc.root() => x.title = Some(n),
                        _ => {}
                    }
                    let r = Referrer {
                        node: n,
                        labelled_by: e.attr("aria-labelledby"),
                        described_by: e.attr("aria-describedby"),
                        owns: e.attr("aria-owns"),
                        label_for: e.attr("for").filter(|_| tag == "label"),
                        list: e.attr("list").filter(|_| tag == "input"),
                        invokes: e.attr("popovertarget").filter(|_| matches!(tag, "button" | "input")).or_else(|| {
                            let popover =
                                e.attr("command").is_some_and(|c| ["toggle-popover", "show-popover", "hide-popover"].iter().any(|k| c.eq_ignore_ascii_case(k)));
                            e.attr("commandfor").filter(|_| tag == "button" && popover)
                        }),
                    };
                    if r.labelled_by.is_some()
                        || r.described_by.is_some()
                        || r.owns.is_some()
                        || r.label_for.is_some()
                        || r.list.is_some()
                        || r.invokes.is_some()
                    {
                        referrers.push(r);
                    }
                }
                // El siguiente en orden de arbol, cerrando lo que se deja atras.
                at = doc.get(n).and_then(|x| x.first_child());
                let mut up = n;
                while at.is_none() && up != root {
                    if pending.last() == Some(&up) {
                        pending.pop();
                    }
                    if map.last().is_some_and(|m| m.0 == up) {
                        map.pop();
                    }
                    let Some(node) = doc.get(up) else { break };
                    at = node.next_sibling();
                    let Some(parent) = node.parent() else { break };
                    up = parent;
                }
            }
            let resolve = |list: &str| {
                let mut seen = HashSet::new();
                words(list).take(MAX_REFS).filter_map(|id| ids.get(id).copied()).filter(|&n| seen.insert(n)).collect::<Vec<_>>()
            };
            for r in referrers {
                if let Some(v) = r.labelled_by.map(resolve).filter(|v| !v.is_empty()) {
                    x.labelled_by.insert(r.node, v);
                }
                if let Some(v) = r.described_by.map(resolve).filter(|v| !v.is_empty()) {
                    x.described_by.insert(r.node, v);
                }
                if let Some(v) = r.owns.map(resolve).filter(|v| !v.is_empty()) {
                    owns.push((r.node, v));
                }
                if let Some(&c) = r.label_for.and_then(|id| ids.get(id)).filter(|&&c| labelable(doc, c)) {
                    x.labels.entry(c).or_default().push(r.node);
                }
                if let Some(&t) = r.invokes.and_then(|id| ids.get(id))
                    && doc.attr(t, "popover").is_some()
                {
                    x.invokes.insert(r.node, t);
                }
                let list = r.list.and_then(|id| ids.get(id.trim_matches(is_space))).and_then(|&d| doc.element(d));
                if list.is_some_and(|e| e.is_html("datalist")) {
                    x.suggests.insert(r.node);
                }
            }
        }
        // Las etiquetas con `for` de un arbol se juntan con las que envuelven: en orden.
        for v in x.labels.values_mut().filter(|v| v.len() > 1) {
            v.sort_by_key(|l| order.get(l));
        }
        for (root, name, area) in areas {
            if let Some(&img) = maps.get(&(root, name)) {
                x.owner.insert(area, img);
                x.owned.entry(img).or_default().push(area);
            }
        }
        x.take_ownership(src, owns);
        x
    }

    /// `aria-owns`: cada elemento tiene un solo dueno (el primero), nada puede quedar bajo si
    /// mismo y no se mueve lo que nadie ve. El trabajo de buscar ciclos tiene tope: pasado, lo que
    /// quede se ignora.
    fn take_ownership(&mut self, src: &Source, owns: Vec<(NodeId, Vec<NodeId>)>) {
        let doc = src.doc;
        let mut work = 4 * doc.len() + 10_000;
        for (owner, targets) in owns {
            if unseen(src, owner) || self.veiled(doc, owner, &mut work) {
                continue;
            }
            for t in targets {
                if self.owner.contains_key(&t) || unseen(src, t) {
                    continue;
                }
                let mut at = Some(owner);
                while let Some(a) = at.filter(|&a| a != t && work > 0) {
                    work -= 1;
                    at = self.parent_of(doc, a);
                }
                if work == 0 {
                    return;
                }
                if at.is_none() {
                    self.owner.insert(t, owner);
                    self.owned.entry(owner).or_default().push(t);
                }
            }
        }
    }

    /// Si `n` o algo por encima lleva `aria-hidden` (en `html` y `body` no cuenta).
    fn veiled(&self, doc: &Document, n: NodeId, work: &mut usize) -> bool {
        let mut at = Some(n);
        while let Some(a) = at.filter(|_| *work > 0) {
            *work -= 1;
            if doc.element(a).is_some_and(|e| is_true(e, "aria-hidden") && !e.is_html("html") && !e.is_html("body")) {
                return true;
            }
            at = self.parent_of(doc, a);
        }
        false
    }

    /// El padre en el arbol de accesibilidad: el dueno, el del arbol aplanado o, de lo que no se
    /// pinta, el del DOM.
    pub fn parent_of(&self, doc: &Document, n: NodeId) -> Option<NodeId> {
        self.owner.get(&n).copied().or_else(|| doc.flat_parent(n)).or_else(|| doc.shadow_including_parent(n))
    }
}
