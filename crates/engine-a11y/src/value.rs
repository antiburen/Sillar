//! El valor de cada control (texto o rango), el nivel, la orientacion y el idioma. Lo que un campo
//! secreto vale no se lee aqui: quien llama no pasa por estas funciones con uno.

use crate::Query;
use crate::place::Place;
use crate::state::token;
use crate::util::{blank, html, input_type};
use sillar_a11y::limits::{MAX_STRING, clip};
use sillar_a11y::{IntKey, NodeData, Range, Role, States, StrKey};
use sillar_dom::{Element, NodeId};
use sillar_editing::forms::{Kind, choices, range_limits};

/// Un numero de un atributo, si es finito.
fn number(e: &Element, name: &str) -> Option<f64> {
    e.attr(name).and_then(|v| clip(v, 64).trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

/// El `step` de un `<input>`; `None` con `any`.
fn step(e: &Element) -> Option<f64> {
    let any = token(e, "step").as_deref() == Some("any");
    (!any).then(|| number(e, "step").filter(|&s| s > 0.0).unwrap_or(1.0))
}

/// `aria-level`, `aria-posinset` y los demas enteros desde 1.
pub(crate) fn positive(e: &Element, name: &str) -> Option<u32> {
    number(e, name).filter(|&v| v >= 1.0 && v.fract() == 0.0).map(|v| v.min(f64::from(u32::MAX)) as u32)
}

impl Query<'_> {
    fn range(&mut self, n: NodeId, e: &Element, role: Role) -> Option<Range> {
        use Role as R;
        if !matches!(role, R::Slider | R::SpinButton | R::ProgressBar | R::Meter | R::ScrollBar | R::Separator) {
            return None;
        }
        let doc = self.src.doc;
        // Lo nativo manda sobre `aria-value*`.
        match &*html(e) {
            "input" if input_type(e) == "range" => {
                let (min, max) = range_limits(doc, n);
                return Some(Range { now: Some(self.src.forms.range_value(doc, n)).filter(|v| v.is_finite()), min: Some(min), max: Some(max), step: step(e) });
            }
            "input" if input_type(e) == "number" => {
                let now = self.src.forms.value(doc, n).trim().parse::<f64>().ok().filter(|v| v.is_finite());
                return Some(Range { now, min: number(e, "min"), max: number(e, "max"), step: step(e) });
            }
            "progress" => {
                let max = number(e, "max").filter(|&m| m > 0.0).unwrap_or(1.0);
                let now = e.attr("value").map(|_| number(e, "value").unwrap_or(0.0).clamp(0.0, max));
                return Some(Range { now, min: Some(0.0), max: Some(max), step: None });
            }
            "meter" => {
                let min = number(e, "min").unwrap_or(0.0);
                let max = number(e, "max").unwrap_or(1.0).max(min);
                let now = number(e, "value").unwrap_or(0.0).clamp(min, max);
                return Some(Range { now: Some(now), min: Some(min), max: Some(max), step: None });
            }
            _ => {}
        }
        if role == R::Separator && !self.focusable(n) {
            return None;
        }
        let bounded = role != R::SpinButton;
        let min = number(e, "aria-valuemin").or_else(|| bounded.then_some(0.0));
        let max = number(e, "aria-valuemax").or_else(|| bounded.then_some(100.0));
        let middle = || match (role, min, max) {
            (R::Slider | R::ScrollBar | R::Separator, Some(a), Some(b)) => Some(a / 2.0 + b / 2.0),
            _ => None,
        };
        Some(Range { now: number(e, "aria-valuenow").or_else(middle), min, max, step: None })
    }

    /// El texto que vale un control.
    fn value_text(&mut self, n: NodeId, e: &Element, role: Role) -> Option<String> {
        use Role as R;
        let doc = self.src.doc;
        let ranged = matches!(role, R::Slider | R::SpinButton | R::ProgressBar | R::Meter | R::ScrollBar | R::Separator);
        if ranged && let Some(text) = e.attr("aria-valuetext").filter(|v| !blank(clip(v, MAX_STRING))) {
            return Some(clip(text, MAX_STRING).to_string());
        }
        let value = match &*html(e) {
            // El numero va en el rango; el texto, para lo que aun no es un numero.
            "input" | "textarea" => match self.src.forms.kind(n)? {
                Kind::Text | Kind::Area | Kind::Color | Kind::Moment(_) | Kind::File => self.src.forms.value(doc, n),
                _ => return None,
            },
            "select" if role == R::Combobox => {
                let list = choices(doc, n);
                let chosen = self.src.forms.selected(doc, n, &list);
                chosen.first().map(|&i| list[i].label.clone())?
            }
            _ => return None,
        };
        Some(clip(&value, MAX_STRING).to_string()).filter(|v| !v.is_empty())
    }

    /// Valor, nivel, orientacion e idioma de un elemento que no es secreto.
    pub(crate) fn values(&mut self, n: NodeId, e: &Element, role: Role, data: &mut NodeData) {
        let value = self.value_text(n, e, role);
        let range = self.range(n, e, role);
        if let sillar_a11y::Content::Element { value: v, range: r, .. } = &mut data.content {
            *v = value.map(Into::into);
            *r = range.map(Box::new);
        }
    }

    /// Nivel y orientacion, que un secreto tambien puede tener.
    pub(crate) fn shape(&mut self, n: NodeId, e: &Element, role: Role, data: &mut NodeData) {
        use Role as R;
        let tag = &*html(e);
        let native = match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => tag[1..].parse::<u32>().ok(),
            _ => None,
        };
        if matches!(role, R::Heading | R::ListItem | R::TreeItem | R::Row) {
            let level = positive(e, "aria-level").or(native).or((role == R::Heading).then_some(2));
            if let Some(level) = level {
                data.props.push(sillar_a11y::Prop::Int(IntKey::Level, level));
            }
        }
        let usual = match role {
            R::ListBox | R::Menu | R::ScrollBar | R::Tree => Some(States::VERTICAL),
            R::MenuBar | R::Slider | R::TabList | R::Toolbar => Some(States::HORIZONTAL),
            R::Separator => Some(States::HORIZONTAL),
            _ => None,
        };
        // Un deslizador girado con la escritura es vertical.
        let turned = tag == "input" && role == R::Slider && self.src.styles.style(n).is_some_and(|s| s.text.writing_mode.is_vertical());
        let said = match token(e, "aria-orientation").as_deref() {
            Some("vertical") => Some(States::VERTICAL),
            Some("horizontal") => Some(States::HORIZONTAL),
            _ => None,
        };
        if let Some(way) = said.or(turned.then_some(States::VERTICAL)).or(usual) {
            data.states |= way;
        }
    }

    /// El idioma que rige en `place`, si lo dice alguien.
    pub(crate) fn language(&self, place: Place) -> Option<&str> {
        let e = self.src.doc.element(place.lang?)?;
        e.attr("lang").map(|v| clip(v, 64).trim())
    }

    /// Pone el idioma de lo que no es el del documento.
    pub(crate) fn speak(&self, place: Place, data: &mut NodeData) {
        let root = self.src.doc.document_element().and_then(|h| self.src.doc.attr(h, "lang")).map(|v| clip(v, 64).trim());
        if let Some(lang) = self.language(place).filter(|&l| !l.is_empty() && Some(l) != root) {
            data.props.push(sillar_a11y::Prop::Str(StrKey::Language, lang.into()));
        }
    }
}
