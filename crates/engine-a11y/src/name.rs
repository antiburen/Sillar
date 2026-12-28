//! Nombre y descripcion accesibles (accname 1.2 y lo que anade HTML-AAM).
//!
//! La norma es recursiva; aqui lo que falta por decir esta en una pila propia, asi que ni el
//! DOM mas hondo ni las referencias en ciclo desbordan nada. Todos los calculos de una consulta
//! comparten un presupuesto proporcional al documento: una pagina hecha para que cada nombre lea
//! la pagina entera acaba con nombres cortados, no con un coste cuadratico.

use crate::Query;
use crate::role::{focusable, xlink_title};
use crate::util::{blank, html, input_type, is_space, is_true, svg, words};
use sillar_a11y::Role;
use sillar_a11y::limits::{MAX_STRING, clip};
use sillar_css::PseudoElement;
use sillar_css::values::{Display, TextTransform};
use sillar_dom::{Element, Namespace, NodeData, NodeId};
use sillar_editing::forms::choices;
use sillar_layout::Part;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Se esta siguiendo un `aria-labelledby` o `aria-describedby`: no se sigue otro.
const IN_REFERENCE: u8 = 1;
/// No es el nodo por el que se pregunta.
const RECURSION: u8 = 2;
/// Se ha apuntado a algo oculto: cuenta entero.
const HIDDEN_OK: u8 = 4;

#[derive(Clone, Copy)]
enum Step {
    /// Ocultos y `aria-labelledby`.
    Start,
    /// Controles dentro de etiquetas y `aria-label`.
    Own,
    /// Las `<label>`.
    Labels,
    /// Lo propio del lenguaje: `alt`, `value`, `<legend>`, `<title>` de SVG...
    Native,
    Content,
    Tooltip,
}

enum Task<'a> {
    Text(Cow<'a, str>),
    Node(NodeId, u8, Step),
    /// Si desde `mark` no se ha dicho nada, se sigue por `step`.
    Unless(usize, NodeId, u8, Step),
}

const SPACE: Task<'static> = Task::Text(Cow::Borrowed(" "));

pub(crate) struct Work {
    pub left: usize,
    generated: Option<HashMap<(NodeId, Part), String>>,
}

impl Work {
    pub fn new(nodes: usize) -> Work {
        Work { left: nodes.saturating_mul(16).saturating_add(200_000), generated: None }
    }

    fn charge(&mut self, bytes: usize) {
        self.left = self.left.saturating_sub(1 + bytes / 64);
    }
}

/// Los papeles cuyo nombre sale de su contenido.
fn from_content(role: Role) -> bool {
    use Role::*;
    matches!(
        role,
        Button
            | Cell
            | Checkbox
            | ColumnHeader
            | GridCell
            | Heading
            | Link
            | MenuItem
            | MenuItemCheckbox
            | MenuItemRadio
            | Option
            | Radio
            | Row
            | RowHeader
            | Switch
            | Tab
            | Tooltip
            | TreeItem
            | Summary
    )
}

/// Junta los blancos y quita los de los extremos.
fn collapse(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for word in words(s) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn transformed(text: &str, how: TextTransform) -> Cow<'_, str> {
    match how {
        TextTransform::Uppercase => text.to_uppercase().into(),
        TextTransform::Lowercase => text.to_lowercase().into(),
        TextTransform::Capitalize => {
            let mut start = true;
            let mut out = String::with_capacity(text.len());
            for c in text.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                start = is_space(c) || c == '\u{a0}';
            }
            out.into()
        }
        _ => text.into(),
    }
}

/// Elementos que separan palabras cuando no hay estilo que lo diga.
fn block_tag(tag: &str) -> bool {
    matches!(
        tag,
        "address"
            | "article"
            | "aside"
            | "blockquote"
            | "br"
            | "caption"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "fieldset"
            | "figcaption"
            | "figure"
            | "footer"
            | "form"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "hr"
            | "legend"
            | "li"
            | "main"
            | "nav"
            | "ol"
            | "option"
            | "p"
            | "pre"
            | "section"
            | "table"
            | "td"
            | "th"
            | "tr"
            | "ul"
    )
}

impl<'a> Query<'a> {
    pub fn name(&mut self, n: NodeId) -> String {
        if self.src.doc.element(n).is_some() && self.role(n).role == Role::None {
            return String::new();
        }
        // Preguntar por algo oculto es apuntar a ello.
        let hidden = if self.place(n).hidden() { HIDDEN_OK } else { 0 };
        self.run(vec![Task::Node(n, hidden, Step::Start)], Some(n))
    }

    /// `aria-describedby`, `aria-description`, `<desc>` de SVG o `title`; nada si repite el nombre.
    pub fn description(&mut self, n: NodeId, name: &str) -> String {
        let doc = self.src.doc;
        let Some(e) = doc.element(n) else { return String::new() };
        let mut out = String::new();
        if let Some(refs) = self.index.described_by.get(&n) {
            let refs = refs.clone();
            let tasks = self.referenced(&refs, 0);
            out = self.run(tasks, Some(n));
        }
        if out.is_empty() {
            out = e.attr("aria-description").map(|v| collapse(clip(v, MAX_STRING))).unwrap_or_default();
        }
        if out.is_empty() && e.namespace == Namespace::Svg {
            let tasks = self.child_text(n, "desc");
            out = self.run(tasks, Some(n));
        }
        if out.is_empty() {
            out = e.attr("title").map(|v| collapse(clip(v, MAX_STRING))).unwrap_or_default();
        }
        if out == name { String::new() } else { out }
    }

    /// Las tareas de seguir unas referencias, separadas, en el orden de la pila.
    fn referenced(&mut self, refs: &[NodeId], ctx: u8) -> Vec<Task<'a>> {
        let mut tasks = Vec::with_capacity(refs.len() * 2);
        for &r in refs.iter().rev() {
            self.names.charge(0);
            let hidden = if self.place(r).hidden() { HIDDEN_OK } else { 0 };
            tasks.push(Task::Node(r, ctx | IN_REFERENCE | RECURSION | hidden, Step::Start));
            tasks.push(SPACE);
        }
        tasks
    }

    /// El primer hijo elemento que cumple `pred`, y que se vea si `shown`, pagando los que se
    /// miran.
    fn find_child(&mut self, n: NodeId, shown: bool, pred: impl Fn(&Element) -> bool) -> Option<NodeId> {
        let doc = self.src.doc;
        for c in doc.children(n) {
            self.names.charge(0);
            if self.names.left == 0 {
                break;
            }
            if doc.element(c).is_some_and(&pred) && !(shown && self.place(c).hidden()) {
                return Some(c);
            }
        }
        None
    }

    /// El texto del primer hijo `<tag>` de SVG, que nunca se pinta.
    fn child_text(&mut self, n: NodeId, tag: &str) -> Vec<Task<'a>> {
        let doc = self.src.doc;
        let Some(child) = self.find_child(n, false, |c| &*svg(c) == tag) else { return Vec::new() };
        let mut texts = Vec::new();
        for c in doc.children(child) {
            self.names.charge(0);
            if self.names.left == 0 {
                break;
            }
            texts.extend(doc.get(c).and_then(|x| x.as_text()).map(|t| Task::Text(clip(t, MAX_STRING).into())));
        }
        texts.reverse();
        texts
    }

    fn run(&mut self, mut tasks: Vec<Task<'a>>, root: Option<NodeId>) -> String {
        let mut out = String::new();
        let mut visited = HashSet::new();
        // Hasta donde llega lo ultimo dicho que no es un blanco.
        let mut solid = 0;
        while let Some(task) = tasks.pop() {
            if out.len() >= MAX_STRING || self.names.left == 0 {
                break;
            }
            match task {
                Task::Text(t) => {
                    self.names.charge(t.len());
                    let t = clip(&t, MAX_STRING);
                    if let Some(i) = t.rfind(|c| !is_space(c)) {
                        solid = out.len() + i + 1;
                    }
                    out.push_str(t);
                }
                // Los blancos se quedan: separan las palabras de alrededor.
                Task::Unless(mark, n, ctx, step) => {
                    if solid <= mark {
                        tasks.push(Task::Node(n, ctx, step));
                    }
                }
                Task::Node(n, ctx, step) => {
                    self.names.charge(0);
                    self.node(n, ctx, step, root, out.len(), &mut visited, &mut tasks);
                }
            }
        }
        collapse(clip(&out, MAX_STRING))
    }

    #[allow(clippy::too_many_arguments)]
    fn node(&mut self, n: NodeId, ctx: u8, mut step: Step, root: Option<NodeId>, mark: usize, visited: &mut HashSet<NodeId>, tasks: &mut Vec<Task<'a>>) {
        let doc = self.src.doc;
        let place = self.place(n);
        let allowed = ctx & HIDDEN_OK != 0;
        if place.gone && !allowed {
            return;
        }
        let element = doc.element(n);
        // Leer atributos cuesta: recorrerlos, y ver si uno esta en blanco, lo que mida.
        if let Some(e) = element {
            const READ: [&str; 9] = ["alt", "aria-label", "aria-placeholder", "aria-valuenow", "aria-valuetext", "label", "placeholder", "title", "value"];
            let read: usize = READ.iter().filter_map(|a| e.attr(a)).map(|v| v.len().min(MAX_STRING)).sum();
            self.names.charge(read + e.attributes.len() * 4);
        }
        // Lo invisible no dice nada de si, pero puede tener hijos visibles.
        if place.invisible && !allowed {
            if element.is_some() && visited.insert(n) {
                self.content(n, ctx, tasks);
            }
            return;
        }
        if let Step::Start = step {
            if ctx & IN_REFERENCE == 0
                && let Some(refs) = self.index.labelled_by.get(&n)
            {
                let refs = refs.clone();
                tasks.push(Task::Unless(mark, n, ctx, Step::Own));
                let refs = self.referenced(&refs, ctx);
                tasks.extend(refs);
                return;
            }
            step = Step::Own;
        }
        let Some(e) = element else {
            if let Some(text) = doc.get(n).and_then(|x| x.as_text()) {
                tasks.push(Task::Text(self.shown_text(n, text)));
            }
            return;
        };
        let role = self.role(n).role;
        if let Step::Own = step {
            if !visited.insert(n) {
                return;
            }
            if ctx & RECURSION != 0 && Some(n) != root && self.embedded(n, e, role, ctx, tasks) {
                return;
            }
            // El `aria-label` de un `<slot>` no nombra a lo que se le asigna.
            if let Some(label) = e.attr("aria-label").filter(|v| !blank(clip(v, MAX_STRING)) && &*html(e) != "slot") {
                tasks.push(Task::Text(clip(label, MAX_STRING).into()));
                return;
            }
            step = Step::Labels;
        }
        if let Step::Labels = step {
            let labels: Vec<NodeId> = self.index.labels.get(&n).into_iter().flatten().copied().take(self.names.left).collect();
            self.names.charge(labels.len() * 64);
            let labels: Vec<NodeId> = labels.into_iter().filter(|&l| !self.place(l).hidden()).collect();
            if !labels.is_empty() {
                tasks.push(Task::Unless(mark, n, ctx, Step::Native));
                for &l in labels.iter().rev() {
                    tasks.push(Task::Node(l, ctx | RECURSION, Step::Start));
                    tasks.push(SPACE);
                }
                return;
            }
            step = Step::Native;
        }
        if let Step::Native = step {
            if role != Role::None && self.native(n, e, ctx, mark, tasks) {
                return;
            }
            step = Step::Content;
        }
        if let Step::Content = step
            && (ctx & RECURSION != 0 || from_content(role) || self.role(n).token == Some("comment"))
        {
            tasks.push(Task::Unless(mark, n, ctx, Step::Tooltip));
            self.content(n, ctx, tasks);
            return;
        }
        let hint = |a: &str| e.attr(a).filter(|v| !blank(clip(v, MAX_STRING)));
        let typed = matches!(&*html(e), "input" | "textarea") || matches!(role, Role::TextBox | Role::SearchBox);
        let tip = hint("title").or_else(|| typed.then(|| hint("placeholder").or_else(|| hint("aria-placeholder"))).flatten());
        if let Some(tip) = tip {
            tasks.push(Task::Text(clip(tip, MAX_STRING).into()));
        }
    }

    /// Lo que dice el propio lenguaje; `true` si con esto se acaba (lo dicho o nada).
    fn native(&mut self, n: NodeId, e: &'a Element, ctx: u8, mark: usize, tasks: &mut Vec<Task<'a>>) -> bool {
        let text = |a: &str| e.attr(a).filter(|v| !blank(clip(v, MAX_STRING))).map(|v| Task::Text(clip(v, MAX_STRING).into()));
        let found = match (e.namespace, &*e.name.as_str()) {
            // Un `alt` vacio en una imagen que se pulsa tampoco deja buscar en otro sitio.
            (Namespace::Html, "input") if input_type(e) == "image" && e.attr("alt") == Some("") => return true,
            (Namespace::Html, "area") if e.attr("alt") == Some("") => return true,
            (Namespace::Html, "input") => match &*input_type(e) {
                // El valor de lo que fue una contrasena no se dice nunca.
                "button" | "submit" | "reset" if self.src.forms.was_password(n) => None,
                "button" => text("value"),
                "submit" => text("value").or_else(|| Some(Task::Text(self.src.names.submit.to_string().into()))),
                "reset" => text("value").or_else(|| Some(Task::Text(self.src.names.reset.to_string().into()))),
                "image" => text("alt").or_else(|| text("title")).or_else(|| Some(Task::Text(self.src.names.submit.to_string().into()))),
                _ => None,
            },
            (Namespace::Html, "area") => text("alt"),
            (Namespace::Html, "img") => {
                if e.attr("alt").is_some() {
                    // Con `alt`, aunque este vacio, no se busca en otro sitio.
                    tasks.extend(text("alt"));
                    return true;
                }
                if text("title").is_none()
                    && let Some(caption) = self.figure_caption(n)
                {
                    tasks.push(Task::Node(caption, ctx | RECURSION, Step::Start));
                    return true;
                }
                None
            }
            (Namespace::Html, "fieldset" | "table") => {
                let tag = if e.name == *"table" { "caption" } else { "legend" };
                match self.find_child(n, true, |c| c.is_html(tag)) {
                    Some(c) => {
                        tasks.push(Task::Unless(mark, n, ctx, Step::Content));
                        tasks.push(Task::Node(c, ctx | RECURSION, Step::Start));
                        return true;
                    }
                    None => None,
                }
            }
            (Namespace::Html, "optgroup" | "option") => text("label"),
            (Namespace::MathMl, "math") => text("alttext"),
            (Namespace::Svg, _) => {
                let title = self.child_text(n, "title");
                if !title.is_empty() {
                    tasks.push(Task::Unless(mark, n, ctx, Step::Content));
                    tasks.extend(title);
                    return true;
                }
                xlink_title(e).filter(|_| e.name == *"a").map(|t| Task::Text(clip(t, MAX_STRING).into()))
            }
            _ => None,
        };
        let done = found.is_some();
        tasks.extend(found);
        done
    }

    /// El `<figcaption>` de una figura que solo tiene la imagen y su pie.
    fn figure_caption(&mut self, img: NodeId) -> Option<NodeId> {
        let doc = self.src.doc;
        let figure = doc.get(img)?.parent().filter(|&p| doc.element(p).is_some_and(|e| e.is_html("figure")))?;
        let mut caption = None;
        for c in doc.children(figure) {
            if self.names.left == 0 {
                return None;
            }
            self.names.charge(0);
            match doc.get(c).map(|x| &x.data) {
                Some(NodeData::Element(e)) if e.is_html("figcaption") && caption.is_none() => caption = Some(c),
                Some(NodeData::Element(_)) if c != img => return None,
                Some(NodeData::Text(t)) if !blank(t) => return None,
                _ => {}
            }
        }
        caption
    }

    /// Los hijos con los que se ve un elemento: los del arbol aplanado que nadie se ha llevado y
    /// los que se trae con `aria-owns`.
    pub fn children(&mut self, n: NodeId, limit: usize) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut taken = 0;
        for c in self.src.doc.flat_children(n) {
            if out.len() >= limit || taken >= limit {
                break;
            }
            if self.index.owner.contains_key(&c) {
                taken += 1;
            } else {
                out.push(c);
            }
        }
        let owned = self.index.owned.get(&n).into_iter().flatten().copied();
        out.extend(owned.take(limit.saturating_sub(out.len())));
        // Los que se han llevado tambien se han mirado.
        self.names.charge(taken * 64);
        out
    }

    /// `::marker`, `::before`, los hijos y `::after`.
    fn content(&mut self, n: NodeId, ctx: u8, tasks: &mut Vec<Task<'a>>) {
        let doc = self.src.doc;
        let mut said = Vec::new();
        let summary = doc.element(n).is_some_and(|e| e.is_html("summary"));
        for part in [Part::Marker, Part::Before] {
            if !(summary && part == Part::Marker) {
                self.pseudo(n, part, &mut said);
            }
        }
        for c in self.children(n, self.names.left) {
            self.names.charge(0);
            let Some(e) = doc.element(c) else {
                if doc.get(c).and_then(|x| x.as_text()).is_some() {
                    said.push(Task::Node(c, ctx | RECURSION, Step::Own));
                }
                continue;
            };
            if matches!(&*e.name.as_str(), "script" | "style" | "template" | "noscript")
                || e.namespace == Namespace::Svg && matches!(&*e.name.as_str(), "title" | "desc" | "metadata")
            {
                continue;
            }
            let apart = match self.src.styles.style(c) {
                Some(s) => !matches!(s.layout.display, Display::Inline | Display::Contents | Display::Ruby | Display::RubyText) || e.is_html("br"),
                None => block_tag(&html(e)),
            };
            if apart {
                said.push(SPACE);
            }
            said.push(Task::Node(c, ctx | RECURSION, Step::Start));
            if apart {
                said.push(SPACE);
            }
        }
        self.pseudo(n, Part::After, &mut said);
        tasks.extend(said.into_iter().rev());
    }

    /// El texto generado de un pseudoelemento de `n`, si tiene.
    pub fn generated(&mut self, n: NodeId, part: Part) -> Option<String> {
        let src = &self.src;
        let all = self.names.generated.get_or_insert_with(|| src.layout.generated_content(src.doc).into_iter().map(|(n, p, t)| ((n, p), t)).collect());
        all.get(&(n, part)).cloned()
    }

    fn pseudo(&mut self, n: NodeId, part: Part, said: &mut Vec<Task<'a>>) {
        let Some(text) = self.generated(n, part) else { return };
        let pseudo = match part {
            Part::Before => PseudoElement::Before,
            Part::After => PseudoElement::After,
            _ => PseudoElement::Marker,
        };
        let block =
            part != Part::Marker && self.src.styles.pseudo_style(n, pseudo).is_some_and(|s| !matches!(s.layout.display, Display::Inline | Display::Contents));
        if block {
            said.push(SPACE);
        }
        said.push(Task::Text(text.into()));
        if block {
            said.push(SPACE);
        }
    }

    /// Un texto como se ve: con `text-transform` y, si se oculta con `-webkit-text-security`, en
    /// puntos.
    pub fn shown_text(&mut self, n: NodeId, text: &'a str) -> Cow<'a, str> {
        let text = clip(text, MAX_STRING);
        let parent = self.src.doc.flat_parent(n);
        let Some(style) = parent.and_then(|p| self.src.styles.style(p)) else { return text.into() };
        match style.rare.webkit_text_security.mask() {
            Some(dot) => text.chars().map(|c| if is_space(c) { c } else { dot }).collect::<String>().into(),
            None => transformed(text, style.text.text_transform),
        }
    }

    /// Si el valor de `n` no se puede leer: es o ha sido una contrasena, o se pinta con puntos.
    /// Sin estilo no se sabe si se pintaria con puntos, y no se lee.
    pub fn secret(&self, n: NodeId, e: &Element) -> bool {
        matches!(&*html(e), "input" | "textarea")
            && (&*html(e) == "input" && input_type(e) == "password"
                || self.src.forms.was_password(n)
                || self.src.styles.style(n).is_none_or(|s| s.rare.webkit_text_security.mask().is_some()))
    }

    /// Un control dentro de una etiqueta se dice con su valor. `false` si no es uno.
    fn embedded(&mut self, n: NodeId, e: &'a Element, role: Role, ctx: u8, tasks: &mut Vec<Task<'a>>) -> bool {
        let doc = self.src.doc;
        let range = matches!(role, Role::Slider | Role::SpinButton | Role::Meter | Role::ProgressBar | Role::ScrollBar);
        if !range && !matches!(role, Role::TextBox | Role::SearchBox | Role::Combobox | Role::ListBox | Role::PasswordInput) {
            return false;
        }
        if self.secret(n, e) {
            return true;
        }
        let tag = &*html(e);
        if range {
            let set = |a: &str| e.attr(a).filter(|v| !blank(clip(v, MAX_STRING)));
            let value = set("aria-valuetext").or_else(|| set("aria-valuenow"));
            let value = match value {
                Some(v) => Some(clip(v, MAX_STRING).to_string()),
                None if tag == "input" => Some(self.src.forms.value(doc, n)),
                None => set("value").map(|v| clip(v, MAX_STRING).to_string()),
            };
            tasks.extend(value.map(|v| Task::Text(v.into())));
            return true;
        }
        match tag {
            "input" | "textarea" => {
                let value = self.src.forms.value(doc, n);
                self.names.charge(value.len());
                tasks.push(Task::Text(clip(&value, MAX_STRING).to_string().into()));
            }
            "select" => {
                // Buscar las opciones cuesta lo que haya dentro, sean o no opciones.
                let inside = doc.descendants(n).take(self.names.left).count();
                self.names.charge(inside * 64);
                if self.names.left == 0 {
                    return true;
                }
                let list = choices(doc, n);
                for i in self.src.forms.selected(doc, n, &list).into_iter().rev() {
                    tasks.push(Task::Text(clip(&list[i].label, MAX_STRING).to_string().into()));
                    tasks.push(SPACE);
                }
            }
            // Uno hecho a mano: las opciones elegidas o, si no las tiene, lo que muestra.
            _ => {
                let chosen = if matches!(role, Role::Combobox | Role::ListBox) { self.selected_options(n) } else { Vec::new() };
                for &o in chosen.iter().rev() {
                    tasks.push(Task::Node(o, RECURSION, Step::Start));
                    tasks.push(SPACE);
                }
                if chosen.is_empty() && role != Role::ListBox {
                    self.content(n, ctx, tasks);
                }
            }
        }
        true
    }

    /// Las opciones con `aria-selected` de una lista hecha a mano.
    fn selected_options(&mut self, list: NodeId) -> Vec<NodeId> {
        let doc = self.src.doc;
        let mut found = Vec::new();
        let mut stack = self.children(list, self.names.left);
        stack.reverse();
        while let Some(n) = stack.pop() {
            if self.names.left == 0 {
                break;
            }
            self.names.charge(0);
            let Some(e) = doc.element(n) else { continue };
            if is_true(e, "aria-selected") && self.role(n).role == Role::Option {
                found.push(n);
                continue;
            }
            stack.extend(self.children(n, self.names.left).into_iter().rev());
        }
        found
    }

    /// Si `n` puede recibir el foco.
    pub fn focusable(&self, n: NodeId) -> bool {
        self.src.doc.element(n).is_some_and(|e| focusable(self, n, e))
    }
}
