//! Invalidacion con arboles de sombra: lo recalculado tras cada cambio tiene que ser identico a
//! calcularlo todo desde cero. Los cambios salen de una semilla fija y son un numero fijo.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_css::*;
use sillar_dom::{Document, NodeId, ShadowMode, ShadowRoot};
use std::rc::Rc;

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33) as usize % n.max(1)
    }

    fn pick<'a, T>(&mut self, of: &'a [T]) -> &'a T {
        &of[self.below(of.len())]
    }
}

const CLASSES: [&str; 5] = ["a", "b", "c", "d", "on"];
const TAGS: [&str; 5] = ["p", "span", "div", "i", "slot"];

/// Reglas de las hojas de sombra: cada raiz toma unas cuantas al azar.
const SHADOW_RULES: &[&str] = &[
    ":host { --v: 1px }",
    ":host(.on) p { top: 1px }",
    ":host(.a) > .b { left: 1px }",
    ":host([title]) { order: 4 }",
    ":host-context(.c) span { right: 1px }",
    ":host-context([open]) .a { right: 2px }",
    "::slotted(.a) { bottom: 1px }",
    "::slotted(span) { text-indent: 3px }",
    "slot::slotted(:nth-child(2)) { z-index: 3 }",
    "::slotted(:nth-child(2 of .b)) { z-index: 5 }",
    ".a ::slotted(i) { order: 2 }",
    ".on > slot::slotted(.d) { order: 7 }",
    ".b ~ slot::slotted(.c) { order: 8 }",
    "slot.a::slotted(.c) { order: 9 }",
    "p.a ~ .b { width: 3px }",
    ".c + .d span { width: 4px }",
    ".b:has(.c) { height: 2px }",
    "div:has(> .a) p { min-width: 1px }",
    ".a:has(.d) ~ span { min-width: 2px }",
    ":host(:has(> .d)) p { max-width: 5px }",
    ":host(:has(.c)) .b { max-width: 6px }",
    "x-c::part(q) { opacity: 0.5 }",
    ".on x-c::part(q) { flex-grow: 2 }",
    "x-c.a::part(q) { flex-grow: 3 }",
    ".d + .a span { flex-shrink: 3 }",
    "p:first-child { margin-left: 1px }",
    ":last-child { margin-left: 2px }",
    ".a:empty { margin-top: 1px }",
    ":host(:hover) .a { padding-left: 1px }",
    ".b:focus ~ .c { padding-top: 1px }",
    "p { color: var(--v, red); margin-right: var(--w) }",
    ".c { --w: 2px; font-size: 18px }",
    ":nth-last-child(2 of .b) { padding-right: 1px }",
    ":host(:nth-child(2)) span { letter-spacing: 1px }",
    ":host(:nth-child(2 of .a)) span { letter-spacing: 2px }",
    "[open] .d { word-spacing: 1px }",
    ".a .b .c { left: 7px }",
    "slot { color: blue }",
    ".on slot { font-weight: bold }",
    "[part] { border-top-style: solid }",
    ":host:has(.b) p { min-height: 1px }",
    "::slotted(:first-child) { max-height: 2px }",
    ":host(.b) slot::slotted(*) { column-count: 3 }",
    "slot[name] ~ span { tab-size: 3 }",
    ".d ~ * > .a { orphans: 3 }",
    ".a + * .b { widows: 3 }",
    ":host(:not(.on)) > slot { float: left }",
    "::slotted(:hover) { min-height: 3px }",
    "::slotted(.a:focus) { max-width: 4px }",
    "x-c::part(q):hover { column-gap: 2px }",
    ":host(:focus) { row-gap: 2px }",
];

/// Reglas de las hojas del documento, con las que entran en la sombra por `::part()`.
const DOCUMENT_RULES: &[&str] = &[
    ".on .a { top: 9px }",
    "x-a::part(q) { left: 9px }",
    "x-a.on::part(q) { right: 9px }",
    ".c x-b::part(q):hover { bottom: 9px }",
    ".d + x-a::part(q) { width: 9px }",
    "x-a:has(.b)::part(q) { height: 9px }",
    "#wrap > .a ~ .b { order: 5 }",
    ".d:has(.a) .c { min-height: 9px }",
    "body:has([title]) x-a { max-height: 9px }",
    ".on > * { margin-bottom: 9px }",
    "p.b { --v: 3px; color: green }",
    ".c { --w: 4px }",
    ":root { --v: 2px }",
    "x-b:hover { font-size: 20px }",
    ".a:nth-child(odd) i { padding-bottom: 9px }",
    "[open] { visibility: hidden }",
];

/// Ademas de las anteriores, lo que se escribe por CSSOM en una hoja del documento o adoptada.
const CSSOM_RULES: &[&str] = &[
    "@media (min-width: 1px) { .a { left: 7px } .on p { left: 6px } }",
    "@media print { .a { left: 8px } }",
    "@supports (top: 1px) { .d > * { z-index: 1 } }",
    "@keyframes k { to { top: 1px } }",
    "@font-face { font-family: f; src: local(x) }",
    "@layer z { .c { left: 5px } }",
    "* { outline-style: solid }",
    ".a ~ .b .c { z-index: 2 }",
    "div:has(.on) span { z-index: 4 }",
    ".b, p.d { right: 6px }",
    "html.on { --v: 4px }",
];

const SHEETS: usize = 8;

struct Page {
    doc: Document,
    states: States,
    engine: StyleEngine,
    /// Hojas ya analizadas, de las que salen las de cada raiz y las del documento.
    shadow: Vec<Rc<StyleSheet>>,
    document: Vec<Rc<StyleSheet>>,
    roots: Vec<(NodeId, Vec<Rc<StyleSheet>>)>,
    attached: Vec<(SheetId, Rc<StyleSheet>)>,
    adopted: Vec<Rc<StyleSheet>>,
    /// Lo que se hizo, para saber que repetir si falla.
    log: Vec<String>,
}

/// Una edicion del CSSOM al azar.
fn change_rules(random: &mut Random, edited: &mut StyleSheet) -> String {
    let len = edited.rules.len();
    let rules = if random.below(2) == 0 { CSSOM_RULES } else { DOCUMENT_RULES };
    let text = *random.pick(rules);
    match random.below(8) {
        0 | 1 if len > 0 => {
            let at = random.below(len);
            edited.delete_rule(at).unwrap();
            format!("delete {at}")
        }
        2 => {
            edited.disabled ^= true;
            format!("disabled {}", edited.disabled)
        }
        3 => {
            // `replaceSync`: otras reglas en la misma hoja.
            edited.rules = sheet(text).rules.clone();
            format!("replace {text}")
        }
        _ => {
            let at = random.below(len + 1);
            format!("insert {at} {text}: {:?}", edited.insert_rule(text, at))
        }
    }
}

fn element(doc: &mut Document, random: &mut Random, parent: NodeId, tag: &str) -> NodeId {
    let n = doc.create_element(tag);
    if random.below(2) == 0 {
        doc.set_attr(n, "class", random.pick::<&str>(&CLASSES));
    }
    doc.append(parent, n).unwrap();
    n
}

impl Page {
    fn new(random: &mut Random) -> Page {
        let subset = |random: &mut Random, rules: &[&str], n: usize| {
            let css: Vec<&str> = (0..n).map(|_| *random.pick(rules)).collect();
            sheet(&css.join("\n"))
        };
        let shadow = (0..SHEETS).map(|_| subset(random, SHADOW_RULES, 6)).collect();
        let document: Vec<_> = (0..SHEETS).map(|_| subset(random, DOCUMENT_RULES, 3)).collect();
        let doc = dom("<html><body id=body><div id=wrap></div></body></html>");
        let mut page = Page {
            doc,
            states: States::default(),
            engine: StyleEngine::new(Device::default()),
            shadow,
            document,
            roots: Vec::new(),
            attached: Vec::new(),
            adopted: Vec::new(),
            log: Vec::new(),
        };
        let wrap = by_id(&page.doc, "wrap");
        for _ in 0..2 {
            let s = random.pick(&page.document).clone();
            let id = page.engine.add_sheet(s.clone(), Origin::Author);
            page.attached.push((id, s));
        }
        element(&mut page.doc, random, wrap, "p");
        for tag in ["x-a", "x-b"] {
            let host = element(&mut page.doc, random, wrap, tag);
            let root = page.attach(random, host);
            let outer = element(&mut page.doc, random, root, "div");
            let p = element(&mut page.doc, random, outer, "p");
            page.doc.set_attr(p, "part", "q");
            element(&mut page.doc, random, outer, "slot");
            element(&mut page.doc, random, outer, "span");
            // Un componente dentro de otro, con una de sus partes y una ranura.
            let nested = element(&mut page.doc, random, root, "x-c");
            // La ranura con nombre, a veces dentro del segundo: lo que recibe pasa por dos.
            let through = *random.pick(&[root, nested]);
            let named = element(&mut page.doc, random, through, "slot");
            page.doc.set_attr(named, "name", "n");
            let inner = page.attach(random, nested);
            let q = element(&mut page.doc, random, inner, "span");
            page.doc.set_attr(q, "part", "q");
            element(&mut page.doc, random, inner, "slot");
            element(&mut page.doc, random, nested, "i");
            for child in ["span", "i", "p"] {
                let c = element(&mut page.doc, random, host, child);
                if random.below(3) == 0 {
                    page.doc.set_attr(c, "slot", "n");
                }
            }
        }
        element(&mut page.doc, random, wrap, "span");
        page.settle();
        page
    }

    fn attach(&mut self, random: &mut Random, host: NodeId) -> NodeId {
        let root = self.doc.attach_shadow(host, ShadowRoot::new(host, ShadowMode::Open)).unwrap();
        let sheets = vec![random.pick(&self.shadow).clone()];
        self.engine.set_shadow_sheets(root, sheets.clone());
        self.roots.push((root, sheets));
        root
    }

    /// Lo que hace la pagina antes de calcular estilos: lo que cambio en el arbol aplanado.
    fn settle(&mut self) {
        for n in self.doc.take_flat_changes() {
            if self.doc.get(n).is_some() {
                self.engine.invalidate_subtree(n);
            }
        }
        self.engine.restyle(&self.doc, &self.states);
    }

    fn elements(&self) -> Vec<NodeId> {
        self.doc.shadow_including_inclusive_descendants(self.doc.root()).filter(|n| self.doc.element(*n).is_some()).collect()
    }

    fn change(&mut self, random: &mut Random) {
        let elements = self.elements();
        let wrap = by_id(&self.doc, "wrap");
        // Los de dentro de `#wrap` y los de las raices de sombra.
        let inside: Vec<NodeId> =
            elements.iter().copied().filter(|n| self.doc.containing_shadow_root(*n).is_some() || self.doc.ancestors(*n).any(|a| a == wrap)).collect();
        let node = *random.pick(&elements);
        match random.below(16) {
            0..=2 => {
                let old = self.doc.attr(node, "class").map(str::to_string);
                let toggled = random.pick::<&str>(&CLASSES);
                let mut list: Vec<&str> = old.as_deref().unwrap_or("").split_whitespace().collect();
                match list.iter().position(|c| c == toggled) {
                    Some(i) => drop(list.remove(i)),
                    None => list.push(toggled),
                }
                let new = list.join(" ");
                self.log.push(format!("class {node:?} {new}"));
                self.doc.set_attr(node, "class", &new);
                self.engine.attribute_changed(&self.doc, node, "class", old.as_deref());
            }
            3 => {
                let name = *random.pick(&["title", "open", "part", "slot", "name"]);
                // `name` solo importa en una ranura.
                let node = if name == "name" {
                    let slots: Vec<NodeId> = elements.iter().copied().filter(|n| self.doc.element(*n).is_some_and(|e| e.is_html("slot"))).collect();
                    if slots.is_empty() {
                        return;
                    }
                    *random.pick(&slots)
                } else {
                    node
                };
                let old = self.doc.attr(node, name).map(str::to_string);
                self.log.push(format!("attr {node:?} {name} {old:?}"));
                match &old {
                    Some(_) => self.doc.remove_attr(node, name),
                    None => self.doc.set_attr(node, name, if name == "part" { "q" } else { "n" }),
                }
                self.engine.attribute_changed(&self.doc, node, name, old.as_deref());
            }
            4 => {
                let flag = *random.pick(&[StateFlags::HOVER, StateFlags::FOCUS]);
                self.log.push(format!("state {node:?} {flag:?}"));
                let now = self.states.0.entry(node).or_default();
                now.0 ^= flag.0;
                self.engine.state_changed(&self.doc, node, flag);
            }
            5 | 6 => {
                // Un nodo nuevo bajo un elemento o una raiz de sombra, en cualquier sitio.
                let parent = match random.below(4) {
                    0 => random.pick(&self.roots).0,
                    _ => node,
                };
                if self.doc.element(parent).is_some_and(|e| e.is_html("slot")) || self.elements().len() > 80 {
                    return;
                }
                let tag = *random.pick(&TAGS);
                let n = self.doc.create_element(tag);
                self.doc.set_attr(n, "class", random.pick::<&str>(&CLASSES));
                if random.below(4) == 0 {
                    self.doc.set_attr(n, "slot", "n");
                }
                let children: Vec<NodeId> = self.doc.children(parent).collect();
                let before = (!children.is_empty() && random.below(2) == 0).then(|| *random.pick(&children));
                match before {
                    Some(b) => self.doc.insert_before(parent, n, Some(b)).unwrap(),
                    None => self.doc.append(parent, n).unwrap(),
                }
                self.log.push(format!("insert {tag} {n:?} under {parent:?} before {before:?}"));
                self.engine.node_inserted(&self.doc, n);
            }
            7 => {
                if inside.is_empty() {
                    return;
                }
                let n = *random.pick(&inside);
                let data = self.doc.get(n).unwrap();
                let (Some(parent), prev, next) = (data.parent(), data.prev_sibling(), data.next_sibling()) else { return };
                self.log.push(format!("remove {n:?}"));
                self.doc.detach(n);
                self.engine.node_removed(&self.doc, parent, n, prev, next);
            }
            8 => {
                let text = self.doc.children(node).find(|c| self.doc.element(*c).is_none());
                match text {
                    Some(t) => self.doc.detach(t),
                    None => {
                        let t = self.doc.create_text("x");
                        self.doc.append(node, t).unwrap();
                    }
                }
                self.log.push(format!("text {node:?}"));
                self.engine.text_changed(&self.doc, node);
            }
            9 => {
                let i = random.below(self.roots.len());
                let count = random.below(3);
                let sheets: Vec<_> = (0..count).map(|_| random.pick(&self.shadow).clone()).collect();
                let root = self.roots[i].0;
                self.log.push(format!("sheets of {root:?}: {count}"));
                self.engine.set_shadow_sheets(root, sheets.clone());
                self.roots[i].1 = sheets;
            }
            10 => {
                if self.attached.len() > 1 && random.below(2) == 0 {
                    let (id, _) = self.attached.remove(random.below(self.attached.len()));
                    self.log.push(format!("remove document sheet {id:?}"));
                    self.engine.remove_sheet(id);
                } else if self.attached.len() < 4 {
                    let s = random.pick(&self.document).clone();
                    let id = self.engine.add_sheet(s.clone(), Origin::Author);
                    self.log.push(format!("add document sheet {id:?}"));
                    self.attached.push((id, s));
                }
            }
            11 => {
                if self.doc.shadow_root(node).is_none() && self.doc.element(node).is_some_and(|e| e.is_html("div") || e.is_html("p")) {
                    let root = self.attach(random, node);
                    let p = element(&mut self.doc, random, root, "p");
                    self.doc.set_attr(p, "part", "q");
                    element(&mut self.doc, random, root, "slot");
                    self.log.push(format!("attach {node:?} root {root:?}"));
                }
            }
            12 => {
                // `insertRule`, `deleteRule`, `replaceSync` o `disabled` en una hoja del documento.
                if self.attached.is_empty() {
                    return;
                }
                let i = random.below(self.attached.len());
                let id = self.attached[i].0;
                let what = change_rules(random, self.engine.sheet_mut(id).unwrap());
                self.attached[i].1 = self.engine.sheet(id).unwrap().clone();
                self.log.push(format!("edit {id:?}: {what}"));
            }
            13 => {
                // `document.adoptedStyleSheets`: otra lista, o la misma con una cambiada por dentro.
                let what = match random.below(4) {
                    0 if !self.adopted.is_empty() => format!("{}", self.adopted.remove(random.below(self.adopted.len())).rules.len()),
                    1 if self.adopted.len() < 3 => {
                        let s = random.pick(&self.document).clone();
                        let at = random.below(self.adopted.len() + 1);
                        self.adopted.insert(at, s);
                        format!("add at {at}")
                    }
                    2 if self.adopted.len() > 1 => {
                        self.adopted.swap(0, 1);
                        "swap".into()
                    }
                    _ if !self.adopted.is_empty() => {
                        let i = random.below(self.adopted.len());
                        let mut changed = StyleSheet::clone(&self.adopted[i]);
                        let what = change_rules(random, &mut changed);
                        self.adopted[i] = Rc::new(changed);
                        format!("{i}: {what}")
                    }
                    _ => return,
                };
                self.log.push(format!("adopted {}: {what}", self.adopted.len()));
                self.engine.set_adopted_sheets(self.adopted.clone());
            }
            _ => {
                // Mover un nodo: quitarlo y ponerlo en otro sitio.
                if inside.is_empty() {
                    return;
                }
                let n = *random.pick(&inside);
                // Un nodo no puede ir a parar dentro de si mismo, tampoco a traves de su sombra.
                let within = std::iter::successors(Some(node), |c| self.doc.get(*c).and_then(|d| d.parent()).or_else(|| self.doc.shadow_host(*c)));
                if within.into_iter().any(|a| a == n) || self.doc.element(node).is_some_and(|e| e.is_html("slot")) {
                    return;
                }
                let data = self.doc.get(n).unwrap();
                let (Some(parent), prev, next) = (data.parent(), data.prev_sibling(), data.next_sibling()) else { return };
                self.doc.detach(n);
                self.engine.node_removed(&self.doc, parent, n, prev, next);
                if self.doc.append(node, n).is_ok() {
                    self.log.push(format!("move {n:?} under {node:?}"));
                    self.engine.node_inserted(&self.doc, n);
                }
            }
        }
    }

    /// Compara lo que hay en el arbol aplanado con un motor nuevo sobre el mismo documento, y
    /// mira que lo que salio de el no conserve estilo.
    fn check(&self, seed: u64, step: usize) {
        let mut fresh = StyleEngine::new(Device::default());
        for (_, s) in &self.attached {
            fresh.add_sheet(s.clone(), Origin::Author);
        }
        for (root, sheets) in &self.roots {
            fresh.set_shadow_sheets(*root, sheets.clone());
        }
        fresh.set_adopted_sheets(self.adopted.clone());
        fresh.restyle(&self.doc, &self.states);
        let mut stack: Vec<NodeId> = self.doc.document_element().into_iter().collect();
        while let Some(n) = stack.pop() {
            if self.doc.element(n).is_none() {
                continue;
            }
            stack.extend(self.doc.flat_children(n));
            let (a, b) = (self.engine.style(n), fresh.style(n));
            let what = || {
                let from = self.log.len().saturating_sub(12);
                let mut chain = String::new();
                for c in std::iter::successors(Some(n), |c| self.doc.get(*c).and_then(|d| d.parent()).or_else(|| self.doc.shadow_host(*c))) {
                    if let Some(x) = self.doc.element(c) {
                        chain += &format!(
                            "{c:?} <{} {:?}> root_of_shadow={:?} slot={:?}\n",
                            x.name.as_str(),
                            x.attributes.iter().map(|a| (a.name.as_str().to_string(), a.value.to_string())).collect::<Vec<_>>(),
                            self.doc.shadow_root(c),
                            self.doc.assigned_slot(c)
                        );
                        chain += &format!(
                            "   children: {:?}\n",
                            self.doc
                                .children(c)
                                .filter_map(|k| self.doc.element(k).map(|x| (k.index(), x.name.as_str().to_string(), x.attr("class").map(str::to_string))))
                                .collect::<Vec<_>>()
                        );
                    }
                }
                for (r, sheets) in &self.roots {
                    let used: Vec<_> = sheets.iter().map(|x| self.shadow.iter().position(|y| Rc::ptr_eq(x, y))).collect();
                    chain += &format!("raiz {r:?} de {:?}: hojas {used:?}\n", self.doc.shadow_host(*r));
                }
                format!("semilla {seed} paso {step}\n{chain}{}", self.log[from..].join("\n"))
            };
            assert_eq!(a.is_some(), b.is_some(), "presencia de estilo, {}", what());
            if let (Some(a), Some(b)) = (a, b) {
                assert!(
                    *a == *b,
                    "estilo distinto {:?}, {}",
                    a.diff(&b)
                        .iter()
                        .map(|p| {
                            let n = format!("{p:?}").to_lowercase().replace('_', "-");
                            (n.clone(), a.property_value(&n), b.property_value(&n))
                        })
                        .collect::<Vec<_>>(),
                    what()
                );
            }
        }
        for n in self.elements() {
            if fresh.style(n).is_none() {
                let from = self.log.len().saturating_sub(12);
                assert!(self.engine.style(n).is_none(), "estilo de sobra en {n:?}, semilla {seed} paso {step}\n{}", self.log[from..].join("\n"));
            }
        }
    }
}

#[test]
fn random_changes_with_shadow_trees_match_a_full_restyle() {
    for seed in 0..400_u64 {
        let mut random = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut page = Page::new(&mut random);
        page.check(seed, 0);
        for step in 1..=24 {
            // Uno o varios cambios antes de calcular, como los de un script.
            for _ in 0..=random.below(3) {
                page.change(&mut random);
            }
            page.settle();
            page.check(seed, step);
        }
    }
}

/// Un documento con un componente (`#host`, con `#light` en su ranura) y otro elemento aparte.
fn component(document_css: &str, shadow_css: &str) -> (Document, StyleEngine, NodeId) {
    let mut doc = dom("<html><body id=body><div id=host><i id=light>x</i></div><div id=aside><b id=far>y</b></div></body></html>");
    let host = by_id(&doc, "host");
    let root = doc.attach_shadow(host, ShadowRoot::new(host, ShadowMode::Open)).unwrap();
    let p = doc.create_element("p");
    doc.append(root, p).unwrap();
    let slot = doc.create_element("slot");
    doc.append(p, slot).unwrap();
    let mut e = StyleEngine::new(Device::default());
    e.add_sheet(sheet(document_css), Origin::Author);
    e.set_shadow_sheets(root, vec![sheet(shadow_css)]);
    e.restyle(&doc, &NoState);
    (doc, e, root)
}

fn set_class(doc: &mut Document, e: &mut StyleEngine, id: &str, value: &str) -> usize {
    let n = by_id(doc, id);
    let old = doc.attr(n, "class").map(str::to_string);
    doc.set_attr(n, "class", value);
    e.attribute_changed(doc, n, "class", old.as_deref());
    e.restyle(doc, &NoState).elements
}

#[test]
fn a_shadow_tree_does_not_widen_a_change_outside_it() {
    let (mut doc, mut e, _) = component(".on b { top: 1px } .x { left: 1px }", ":host(.on) p { top: 1px } .x { top: 2px }");
    assert_eq!(set_class(&mut doc, &mut e, "far", "x"), 1);
    // `html.on b`: solo el `<b>` y el propio elemento, no el componente.
    let html = doc.document_element().unwrap();
    doc.set_attr(html, "class", "on");
    e.attribute_changed(&doc, html, "class", None);
    assert_eq!(e.restyle(&doc, &NoState).elements, 2);
    assert_eq!(value(&doc, &e, "far", "top"), "1px");
}

#[test]
fn a_change_of_shadow_sheets_restyles_only_under_the_host() {
    let (doc, mut e, root) = component("p { left: 1px }", "p { top: 1px }");
    let p = doc.children(root).next().unwrap();
    e.set_shadow_sheets(root, vec![sheet("p { top: 2px } :host { right: 3px }")]);
    let stats = e.restyle(&doc, &NoState);
    // El anfitrion, el parrafo, la ranura y lo que recibe.
    assert_eq!(stats.elements, 4);
    assert_eq!(e.style(p).unwrap().property_value("top"), "2px");
    assert_eq!(value(&doc, &e, "host", "right"), "3px");
    e.set_shadow_sheets(root, Vec::new());
    assert_eq!(e.restyle(&doc, &NoState).elements, 4);
    assert_eq!(e.style(p).unwrap().property_value("top"), "auto");
}

#[test]
fn the_state_of_a_node_reaches_slotted_rules_behind_two_slots() {
    let (mut doc, mut e, root) = component("p { left: 1px }", "p { top: 1px }");
    // La ranura del componente pasa a ser hija de otro, que la recibe en la suya.
    let p = doc.children(root).next().unwrap();
    let slot = doc.children(p).next().unwrap();
    let inner = doc.create_element("x-c");
    doc.detach(slot);
    doc.append(p, inner).unwrap();
    doc.append(inner, slot).unwrap();
    let deep = doc.attach_shadow(inner, ShadowRoot::new(inner, ShadowMode::Open)).unwrap();
    let last = doc.create_element("slot");
    doc.append(deep, last).unwrap();
    e.set_shadow_sheets(deep, vec![sheet("::slotted(:hover) { top: 5px }")]);
    for n in doc.take_flat_changes() {
        e.invalidate_subtree(n);
    }
    e.node_inserted(&doc, inner);
    e.restyle(&doc, &NoState);
    let light = by_id(&doc, "light");
    let mut states = States::default();
    states.0.insert(light, StateFlags::HOVER);
    e.state_changed(&doc, light, StateFlags::HOVER);
    e.restyle(&doc, &states);
    assert_eq!(value(&doc, &e, "light", "top"), "5px");
}

#[test]
fn cssom_changes_restyle_only_what_their_rules_can_match() {
    let mut doc = dom("<html><body id=body><p id=p class=a>x</p><i id=i class=b>y</i><span id=s>z</span></body></html>");
    let mut e = StyleEngine::new(Device::default());
    let id = e.add_sheet(sheet("p { top: 1px } .b { left: 1px }"), Origin::Author);
    e.restyle(&doc, &NoState);
    // `insertRule` y `deleteRule`: solo los sujetos de la regla.
    e.sheet_mut(id).unwrap().insert_rule(".a { right: 2px }", 2).unwrap();
    assert_eq!(e.restyle(&doc, &NoState).elements, 1);
    assert_eq!(value(&doc, &e, "p", "right"), "2px");
    e.sheet_mut(id).unwrap().delete_rule(1).unwrap();
    assert_eq!(e.restyle(&doc, &NoState).elements, 1);
    assert_eq!(value(&doc, &e, "i", "left"), "auto");
    // Varias ediciones antes de calcular, y un cambio del documento entre medias.
    e.sheet_mut(id).unwrap().insert_rule(".on span { top: 3px }", 0).unwrap();
    set_class(&mut doc, &mut e, "body", "on");
    e.sheet_mut(id).unwrap().insert_rule("i { top: 4px }", 0).unwrap();
    e.restyle(&doc, &NoState);
    assert_eq!(value(&doc, &e, "s", "top"), "3px");
    assert_eq!(value(&doc, &e, "i", "top"), "4px");
    // Una hoja adoptada: ponerla, cambiarla por dentro y quitarla.
    let first = sheet("span { right: 5px }");
    e.set_adopted_sheets(vec![first.clone()]);
    assert_eq!(e.restyle(&doc, &NoState).elements, 1);
    let mut second = StyleSheet::clone(&first);
    second.insert_rule("p { bottom: 6px }", 1).unwrap();
    e.set_adopted_sheets(vec![Rc::new(second)]);
    assert_eq!(e.restyle(&doc, &NoState).elements, 1);
    assert_eq!(value(&doc, &e, "p", "bottom"), "6px");
    e.set_adopted_sheets(Vec::new());
    assert_eq!(e.restyle(&doc, &NoState).elements, 2);
    assert_eq!(value(&doc, &e, "s", "right"), "auto");
    // Editar y quitar antes de calcular: cuenta tambien lo que la edicion habia sacado.
    let extra = e.add_sheet(sheet("#s { left: 7px } #i { left: 8px }"), Origin::Author);
    e.restyle(&doc, &NoState);
    e.sheet_mut(extra).unwrap().delete_rule(0).unwrap();
    e.remove_sheet(extra);
    assert_eq!(e.restyle(&doc, &NoState).elements, 2);
    assert_eq!(value(&doc, &e, "s", "left"), "auto");
    // Con `@layer` puede cambiar cualquier cosa.
    e.sheet_mut(id).unwrap().insert_rule("@layer z { p { top: 9px } }", 0).unwrap();
    assert!(e.restyle(&doc, &NoState).elements > 4);
}
