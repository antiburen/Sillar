//! Las sugerencias de un `<input list>`: que `<datalist>` le toca, cuales de sus opciones casan
//! con lo escrito y las marcas que pone en un deslizador. Que es una sugerencia, su valor y su
//! rotulo son los de HTML; como se filtra, que la norma deja abierto, como en Chrome.
//!
//! Lo que ofrece una pagina es siempre lo mismo tenga lo que tenga guardado el usuario: el
//! autorrelleno no interviene.

use crate::forms::{self, Forms};
use crate::util::{collapse, trim};
use sillar_css::{AbsColor, Color};
use sillar_dom::{Document, NodeId};

/// De lo escrito, lo que se compara.
const MAX_TYPED: usize = 1024;
/// Marcas que se miran en un deslizador.
const MAX_TICKS: usize = 2000;

/// El `<datalist>` al que apunta el atributo `list` de `n`.
pub fn datalist(doc: &Document, n: NodeId) -> Option<NodeId> {
    let id = doc.attr(n, "list").filter(|id| !id.is_empty())?;
    let scope = std::iter::successors(Some(n), |a| doc.get(*a).and_then(|a| a.parent())).last()?;
    doc.element_by_id_in(scope, id).filter(|l| doc.element(*l).is_some_and(|e| e.is_html("datalist")))
}

/// Las opciones que se pueden ofrecer: activas y con valor.
fn options(doc: &Document, list: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    doc.descendants(list).filter(move |&n| is(doc, n, "option") && !disabled(doc, n) && !value(doc, n).is_empty())
}

fn is(doc: &Document, n: NodeId, name: &str) -> bool {
    doc.element(n).is_some_and(|e| e.is_html(name))
}

fn parent(doc: &Document, n: NodeId) -> Option<NodeId> {
    doc.get(n).and_then(|c| c.parent())
}

/// Desactivada ella o el `<optgroup>` que la contiene, sin contar lo que haya mas alla de un
/// `<select>`, `<datalist>`, `<hr>` u `<option>`.
fn disabled(doc: &Document, option: NodeId) -> bool {
    if doc.attr(option, "disabled").is_some() {
        return true;
    }
    let group = std::iter::successors(parent(doc, option), |a| parent(doc, *a))
        .find(|&a| ["optgroup", "select", "datalist", "hr", "option"].iter().any(|name| is(doc, a, name)));
    group.is_some_and(|g| is(doc, g, "optgroup") && doc.attr(g, "disabled").is_some())
}

/// El texto de una opcion, sin el de sus `<script>` y sin espacios de sobra.
fn text(doc: &Document, option: NodeId) -> String {
    let script = |n: NodeId| doc.element(n).is_some_and(|e| e.name == *"script");
    let shown = |n: &NodeId| !std::iter::successors(parent(doc, *n), |a| parent(doc, *a)).take_while(|a| *a != option).any(script);
    let parts = doc.descendants(option).filter(shown).filter_map(|n| doc.get(n).and_then(|c| c.as_text()));
    collapse(&parts.collect::<String>())
}

/// Las muestras de un campo de color: las sugerencias que son un color, como las escribiria su
/// valor.
pub fn colors(doc: &Document, n: NodeId, alpha: bool, p3: bool, most: usize) -> Vec<String> {
    let Some(list) = datalist(doc, n) else { return Vec::new() };
    let color = |o| Color::parse_detached(&value(doc, o)).map(|c| c.resolve(AbsColor::BLACK).in_well(alpha, p3));
    options(doc, list).filter_map(color).take(most).collect()
}

/// El campo `n` tiene algo que ofrecer.
pub fn offers(doc: &Document, n: NodeId) -> bool {
    datalist(doc, n).is_some_and(|l| options(doc, l).next().is_some())
}

/// El valor de una opcion.
pub fn value(doc: &Document, option: NodeId) -> String {
    let v = doc.attr(option, "value").map_or_else(|| text(doc, option), str::to_string);
    v.replace(['\r', '\n'], "")
}

/// El rotulo de una opcion, si dice algo mas que su valor.
pub fn label(doc: &Document, option: NodeId) -> String {
    let label = doc.attr(option, "label").filter(|l| !l.is_empty()).map_or_else(|| text(doc, option), str::to_string);
    if label == value(doc, option) { String::new() } else { label }
}

/// Lo que se compara: sin mayusculas ni espacios.
fn folded(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect()
}

/// Un correo `multiple`: se completa la direccion de despues de la ultima coma.
fn multiple(doc: &Document, n: NodeId) -> bool {
    doc.attr(n, "multiple").is_some() && doc.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("email"))
}

/// Las opciones para lo escrito en `n`: aquellas cuyo valor o rotulo contiene cada palabra, en
/// el orden del `<datalist>`.
pub fn matches(doc: &Document, n: NodeId, typed: &str) -> Vec<NodeId> {
    let Some(list) = datalist(doc, n) else { return Vec::new() };
    let typed = if multiple(doc, n) { trim(typed.rsplit(',').next().unwrap_or(typed)) } else { typed };
    let typed = crate::util::truncate(typed, MAX_TYPED).to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    options(doc, list)
        .filter(|&o| {
            if words.is_empty() {
                return true;
            }
            let (value, label) = (folded(&value(doc, o)), folded(&label(doc, o)));
            words.iter().all(|w| value.contains(w) || label.contains(w))
        })
        .collect()
}

/// El texto del campo `n` tras elegir `chosen`.
pub fn completed(doc: &Document, n: NodeId, current: &str, chosen: &str) -> String {
    match current.rfind(',').filter(|_| multiple(doc, n)) {
        Some(comma) => format!("{}{chosen}", &current[..=comma]),
        None => chosen.to_string(),
    }
}

/// Pone en el campo `n` la sugerencia `option`, como si se escribiera entera. `true` si cambio.
pub fn accept(forms: &mut Forms, doc: &Document, n: NodeId, option: NodeId) -> bool {
    let max = forms::max_length(doc, n);
    forms.get_mut(n).is_some_and(|c| {
        let text = completed(doc, n, c.edit.text(), &value(doc, option));
        c.edit.select_all();
        c.edit.insert(&text, max)
    })
}

/// Los valores que su `<datalist>` marca en un deslizador que va de `min` a `max`.
fn ticks(doc: &Document, n: NodeId, (min, max): (f64, f64)) -> Vec<f64> {
    let Some(list) = datalist(doc, n) else { return Vec::new() };
    let number = |o| sillar_formvalue::number(sillar_formvalue::Kind::Number, &value(doc, o));
    options(doc, list).take(MAX_TICKS).filter_map(number).filter(|v| *v >= min && *v <= max).collect()
}

/// Donde caen las marcas de un deslizador, de 0 a 1.
pub fn marks(doc: &Document, n: NodeId) -> Vec<f32> {
    let (min, max) = forms::range_limits(doc, n);
    ticks(doc, n, (min, max)).into_iter().map(|t| ((t - min) / (max - min).max(f64::MIN_POSITIVE)) as f32).collect()
}

/// El raton lleva el tirador de un deslizador de `width` px a `x` px de su borde izquierdo; a
/// 5 px o menos de una marca, a ella. `true` si cambio.
pub fn drag_range(forms: &mut Forms, doc: &Document, n: NodeId, x: f32, width: f32) -> bool {
    let (min, max) = forms::range_limits(doc, n);
    let room = (width - 16.0).max(1.0);
    let at = min + (max - min) * f64::from(((x - 8.0) / room).clamp(0.0, 1.0));
    let near = (max - min) * 5.0 / f64::from(room);
    let tick = ticks(doc, n, (min, max)).into_iter().map(|t| (t, (t - at).abs())).filter(|(_, d)| *d <= near).min_by(|a, b| a.1.total_cmp(&b.1));
    forms.set_range(doc, n, tick.map_or(at, |t| t.0))
}
