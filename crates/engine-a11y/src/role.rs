//! El papel de un elemento: el de `role` si vale (WAI-ARIA 1.2 y 1.3, DPUB-ARIA, Graphics ARIA) y,
//! si no, el del lenguaje (HTML-AAM, SVG-AAM, MathML).

use crate::Query;
use crate::place::Place;
use crate::table::Header;
use crate::util::{blank, html, input_type, said, svg, words};
use sillar_a11y::Role;
use sillar_dom::{Element, Namespace, NodeId};
use sillar_layout::Part;

/// Fichas de `role` que se miran como mucho.
const MAX_TOKENS: usize = 32;
/// Nodos que se miran para saber si unas referencias dicen algo.
const MAX_PEEK: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct Resolved {
    pub role: Role,
    /// La ficha, de las que el modelo no tiene: se expone con el papel del que derivan.
    pub token: Option<&'static str>,
}

impl From<Role> for Resolved {
    fn from(role: Role) -> Resolved {
        Resolved { role, token: None }
    }
}

impl Resolved {
    /// El nombre que da `get_computed_role`; vacio si el elemento no tiene papel de ARIA.
    pub fn computed_name(&self) -> &'static str {
        match (self.token, self.role) {
            (Some(t), _) => t,
            (None, Role::Img) => "image",
            (None, r) if r.name().starts_with("html-") => "",
            (None, r) => r.name(),
        }
    }
}

/// DPUB-ARIA 1.1 y lo de ARIA 1.3 que el modelo no tiene, con el papel concreto mas cercano.
const DERIVED: &[(&str, Role)] = &[
    ("comment", Role::Group),
    ("suggestion", Role::Group),
    ("doc-abstract", Role::Group),
    ("doc-acknowledgments", Role::Region),
    ("doc-afterword", Role::Region),
    ("doc-appendix", Role::Region),
    ("doc-backlink", Role::Link),
    ("doc-biblioentry", Role::ListItem),
    ("doc-bibliography", Role::Region),
    ("doc-biblioref", Role::Link),
    ("doc-chapter", Role::Region),
    ("doc-colophon", Role::Group),
    ("doc-conclusion", Role::Region),
    ("doc-cover", Role::Img),
    ("doc-credit", Role::Group),
    ("doc-credits", Role::Region),
    ("doc-dedication", Role::Group),
    ("doc-endnote", Role::ListItem),
    ("doc-endnotes", Role::Region),
    ("doc-epigraph", Role::Group),
    ("doc-epilogue", Role::Region),
    ("doc-errata", Role::Region),
    ("doc-example", Role::Figure),
    ("doc-footnote", Role::Group),
    ("doc-foreword", Role::Region),
    ("doc-glossary", Role::Region),
    ("doc-glossref", Role::Link),
    ("doc-index", Role::Navigation),
    ("doc-introduction", Role::Region),
    ("doc-noteref", Role::Link),
    ("doc-notice", Role::Note),
    ("doc-pagebreak", Role::Separator),
    ("doc-pagefooter", Role::Group),
    ("doc-pageheader", Role::Group),
    ("doc-pagelist", Role::Navigation),
    ("doc-part", Role::Region),
    ("doc-preface", Role::Region),
    ("doc-prologue", Role::Region),
    ("doc-pullquote", Role::Group),
    ("doc-qna", Role::Group),
    ("doc-subtitle", Role::Heading),
    ("doc-tip", Role::Note),
    ("doc-toc", Role::Navigation),
];

fn token_role(token: &str) -> Option<Resolved> {
    if token.eq_ignore_ascii_case("directory") {
        return Some(Role::List.into());
    }
    Role::from_aria(token).map(Resolved::from).or_else(|| {
        let &(name, role) = DERIVED.iter().find(|d| token.eq_ignore_ascii_case(d.0))?;
        Some(Resolved { role, token: Some(name) })
    })
}

/// Los atributos globales de ARIA: con uno, el elemento no se puede declarar de adorno.
const GLOBAL: &[&str] = &[
    "aria-atomic",
    "aria-busy",
    "aria-controls",
    "aria-current",
    "aria-describedby",
    "aria-description",
    "aria-details",
    "aria-dropeffect",
    "aria-flowto",
    "aria-grabbed",
    "aria-hidden",
    "aria-keyshortcuts",
    "aria-label",
    "aria-labelledby",
    "aria-live",
    "aria-owns",
    "aria-relevant",
    "aria-roledescription",
];

pub(crate) fn global_aria(e: &Element) -> bool {
    GLOBAL.iter().any(|a| said(e, a).is_some())
}

/// Si puede recibir el foco.
pub(crate) fn focusable(q: &Query, n: NodeId, e: &Element) -> bool {
    if e.attr("tabindex").is_some_and(|t| words(t).next().is_some_and(|t| t.parse::<i32>().is_ok())) {
        return true;
    }
    if e.attr("contenteditable").is_some_and(|v| !v.eq_ignore_ascii_case("false")) {
        return true;
    }
    let enabled = || e.attr("disabled").is_none() && !q.fieldsets.borrow_mut().disable(q.src.doc, n);
    match &*html(e) {
        "a" | "area" => e.attr("href").is_some(),
        "button" | "select" | "textarea" => enabled(),
        "input" => input_type(e) != "hidden" && enabled(),
        "summary" | "iframe" => true,
        "audio" | "video" => e.attr("controls").is_some(),
        _ => &*svg(e) == "a" && linked(e),
    }
}

/// Un enlace de SVG, con `href` o `xlink:href`.
fn linked(e: &Element) -> bool {
    e.attributes.iter().any(|a| a.name == *"href")
}

/// El texto de `xlink:title`.
pub(crate) fn xlink_title(e: &Element) -> Option<&str> {
    let a = e.attributes.iter().find(|a| a.name == *"title" && a.namespace.is_some())?;
    (!blank(&a.value)).then_some(&*a.value)
}

impl Query<'_> {
    pub fn role(&mut self, n: NodeId) -> Resolved {
        let place = self.place(n);
        self.role_at(n, place)
    }

    /// El papel de `n`, puesto en `place`.
    pub fn role_at(&mut self, n: NodeId, place: Place) -> Resolved {
        if let Some(&r) = self.places.roles.get(&n) {
            return r;
        }
        let role = self.resolve(n, place);
        self.places.roles.insert(n, role);
        role
    }

    fn resolve(&mut self, n: NodeId, place: Place) -> Resolved {
        let doc = self.src.doc;
        let Some(e) = doc.element(n) else { return Role::Generic.into() };
        for token in e.attr("role").into_iter().flat_map(words).take(MAX_TOKENS) {
            let Some(found) = token_role(token) else { continue };
            match found.role {
                // Sin nombre no son puntos de referencia: vale la ficha siguiente.
                Role::Region | Role::Form if found.token.is_none() && !self.named(n, e) => continue,
                Role::None if focusable(self, n, e) || global_aria(e) => break,
                _ => return found,
            }
        }
        match e.namespace {
            Namespace::Html => self.html_role(n, e, place).into(),
            Namespace::Svg => self.svg_role(n, e).into(),
            Namespace::MathMl if e.name == *"math" => Role::Math.into(),
            _ => Role::Generic.into(),
        }
    }

    /// Si el autor le dio un nombre (sin calcularlo).
    pub fn named(&self, n: NodeId, e: &Element) -> bool {
        said(e, "aria-label").is_some() || self.index.labelled_by.contains_key(&n) || said(e, "title").is_some()
    }

    /// El papel de la tabla en la que esta `place`.
    fn table_role(&mut self, place: Place) -> Option<(NodeId, Role)> {
        let t = place.table?;
        let at = self.place(t);
        Some((t, self.role_at(t, at).role))
    }

    fn html_role(&mut self, n: NodeId, e: &Element, place: Place) -> Role {
        use Role::*;
        let named = |q: &Query, role: Role| if q.named(n, e) { role } else { Generic };
        match &*e.name.as_str() {
            "a" | "area" if e.attr("href").is_some() => Link,
            "address" | "details" | "fieldset" | "hgroup" | "optgroup" => Group,
            "article" => Article,
            "aside" if place.sectioning && !self.named(n, e) => Generic,
            "aside" => Complementary,
            "audio" => Audio,
            "blockquote" => Blockquote,
            "button" => Button,
            "canvas" => Canvas,
            "caption" | "figcaption" => match self.table_role(place) {
                Some((_, None)) if e.is_html("caption") => None,
                _ => Caption,
            },
            "code" => Code,
            "datalist" => ListBox,
            "dd" => Definition,
            "del" | "s" => Deletion,
            "dfn" | "dt" => Term,
            "dialog" => Dialog,
            "em" => Emphasis,
            "embed" => Embed,
            "figure" => Figure,
            "footer" if place.scoped => SectionFooter,
            "footer" => ContentInfo,
            "form" => named(self, Form),
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Heading,
            "header" if place.scoped => SectionHeader,
            "header" => Banner,
            "hr" => Separator,
            "iframe" => Iframe,
            "img" => self.img_role(n, e),
            "input" => self.input_role(n, e),
            "ins" => Insertion,
            "label" => Label,
            "legend" => Legend,
            "li" if place.list => ListItem,
            "main" => Main,
            "mark" => Mark,
            "math" => Math,
            "menu" | "ul" | "ol" | "dir" => List,
            "meter" => Meter,
            "nav" => Navigation,
            "object" => Object,
            "option" => Option,
            "output" => Status,
            "p" => Paragraph,
            "progress" => ProgressBar,
            "ruby" => Ruby,
            "search" => Search,
            "section" => named(self, Region),
            "select" => {
                let size = e.attr("size").and_then(|s| words(s).next()?.parse::<u32>().ok()).unwrap_or(0);
                if e.attr("multiple").is_some() || size > 1 { ListBox } else { Combobox }
            }
            "strong" => Strong,
            "sub" => Subscript,
            "summary" => {
                let doc = self.src.doc;
                let details = doc.get(n).and_then(|x| x.parent()).filter(|&p| doc.element(p).is_some_and(|p| p.is_html("details")));
                // El primero de cada `<details>` se busca una vez, no una por cada `<summary>`.
                let first =
                    details.and_then(|p| *self.places.summaries.entry(p).or_insert_with(|| crate::util::child_element(doc, p, |c| c.is_html("summary"))));
                if first == Some(n) { Summary } else { Generic }
            }
            "sup" => Superscript,
            "table" if self.layout_table(n, e) => None,
            "table" => Table,
            "tbody" | "thead" | "tfoot" | "tr" => match self.table_role(place) {
                Some((_, None)) => None,
                _ if e.is_html("tr") => Row,
                _ => RowGroup,
            },
            "td" | "th" => match self.table_role(place) {
                Some((table, role @ (Table | Grid | TreeGrid))) => {
                    let cell = if role == Table { Cell } else { GridCell };
                    if e.is_html("td") {
                        return cell;
                    }
                    match self.tables.header(self.src.doc, table, n) {
                        Header::Column => ColumnHeader,
                        Header::Row => RowHeader,
                        Header::Neither => cell,
                    }
                }
                Some((_, None)) => None,
                _ => Generic,
            },
            "textarea" => TextBox,
            "time" => Time,
            "video" => Video,
            _ => Generic,
        }
    }

    /// Si lo que nombra un `aria-labelledby` puede decir algo. Se mira sin calcular el nombre, que
    /// preguntaria por el papel otra vez, y sin gastar su presupuesto.
    fn say_something(&mut self, refs: &[NodeId]) -> bool {
        let doc = self.src.doc;
        let mut stack = refs.to_vec();
        let mut seen = 0;
        while let Some(n) = stack.pop() {
            seen += 1;
            // De lo grande se supone que si.
            if seen > MAX_PEEK || stack.len() > MAX_PEEK {
                return true;
            }
            if let Some(e) = doc.element(n) {
                if ["alt", "aria-label", "title", "value"].iter().any(|a| said(e, a).is_some())
                    || [Part::Before, Part::After].into_iter().any(|p| self.generated(n, p).is_some_and(|t| !blank(&t)))
                {
                    return true;
                }
                stack.extend(doc.flat_children(n).take(MAX_PEEK));
            } else if doc.get(n).and_then(|x| x.as_text()).is_some_and(|t| !blank(t)) {
                return true;
            }
        }
        false
    }

    fn img_role(&mut self, n: NodeId, e: &Element) -> Role {
        if said(e, "aria-label").is_some() || focusable(self, n, e) {
            return Role::Img;
        }
        // Con `alt` en blanco, un `aria-labelledby` que no dice nada no cuenta.
        if let Some(refs) = self.index.labelled_by.get(&n).cloned()
            && (!e.attr("alt").is_some_and(blank) || self.say_something(&refs))
        {
            return Role::Img;
        }
        // Un `alt` en blanco la declara de adorno, salvo que el autor diga otra cosa de ella.
        let decorative = match e.attr("alt") {
            Some(alt) => blank(alt) && !GLOBAL.iter().any(|a| !matches!(*a, "aria-label" | "aria-labelledby") && said(e, a).is_some()),
            // Sin nada que ensenar ni que decir.
            None => said(e, "title").is_none() && said(e, "src").is_none() && said(e, "srcset").is_none(),
        };
        if decorative { Role::None } else { Role::Img }
    }

    fn input_role(&self, n: NodeId, e: &Element) -> Role {
        use Role::*;
        let suggests = |role: Role| if self.index.suggests.contains(&n) { Combobox } else { role };
        match &*input_type(e) {
            "button" | "submit" | "reset" | "image" => Button,
            "checkbox" if e.attr("switch").is_some() => Switch,
            "checkbox" => Checkbox,
            "radio" => Radio,
            "range" => Slider,
            "number" => SpinButton,
            "search" => suggests(SearchBox),
            "password" => PasswordInput,
            "color" => ColorInput,
            "date" => DateInput,
            "datetime-local" => DateTimeInput,
            "file" => FileInput,
            "month" => MonthInput,
            "time" => TimeInput,
            "week" => WeekInput,
            "hidden" => None,
            _ => suggests(TextBox),
        }
    }

    fn svg_role(&mut self, n: NodeId, e: &Element) -> Role {
        use Role::*;
        let doc = self.src.doc;
        let named = || {
            said(e, "aria-label").is_some()
                || self.index.labelled_by.contains_key(&n)
                || xlink_title(e).is_some()
                || crate::util::child_element(doc, n, |c| &*svg(c) == "title")
                    .is_some_and(|t| doc.children(t).any(|x| doc.get(x).and_then(|x| x.as_text()).is_some_and(|x| !blank(x))))
        };
        let or_generic = |role: Role| if named() { role } else { Generic };
        match &*e.name.as_str() {
            "svg" => GraphicsDocument,
            "a" if linked(e) => Link,
            "image" => Img,
            "g" | "foreignObject" | "text" => or_generic(Group),
            "circle" | "ellipse" | "line" | "path" | "polygon" | "polyline" | "rect" => or_generic(GraphicsSymbol),
            "use" | "symbol" => or_generic(GraphicsObject),
            _ => Generic,
        }
    }
}
