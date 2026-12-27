//! El contexto de pagina: el papel y los margenes que dicen las `@page`.

use crate::LengthPercentage;
use crate::declaration::{DeclarationBlock, ParseOptions};
use crate::engine::StyleEngine;
use crate::matching::ElementState;
use crate::stylesheet::{PageRule, split_important};
use crate::values::{AutoLength, Direction, Size};
use sillar_dom::Document;
use std::rc::Rc;

/// Lado maximo de un papel, en px CSS (unos cinco metros).
const MAX_PAPER: f32 = 20_000.0;

/// Una hoja de papel en px CSS.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PageBox {
    pub width: f32,
    pub height: f32,
    /// Margenes: arriba, derecha, abajo e izquierda.
    pub margin: [f32; 4],
}

impl PageBox {
    /// Lo que queda dentro de los margenes.
    pub fn content(&self) -> (f32, f32) {
        let [t, r, b, l] = self.margin;
        (self.width - l - r, self.height - t - b)
    }
}

/// Cuanto pesa el selector de una `@page` para una hoja, si la alcanza. Las paginas con nombre
/// no se admiten.
fn specificity(selector: &str, first: bool, right: bool) -> Option<u8> {
    let selector = selector.trim();
    if selector.is_empty() {
        return Some(0);
    }
    let one = |s: &str| match s.trim().to_ascii_lowercase().as_str() {
        ":first" => first.then_some(2),
        ":right" => right.then_some(1),
        ":left" => (!right).then_some(1),
        _ => None,
    };
    selector.split(',').filter_map(one).max()
}

/// Los componentes de un valor, separados por espacios fuera de parentesis.
fn words(value: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start) = (Vec::new(), 0u32, 0);
    for (i, c) in value.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            c if c.is_ascii_whitespace() && depth == 0 => {
                out.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&value[start..]);
    out.retain(|w| !w.is_empty());
    out
}

/// Un papel con nombre, vertical, en px CSS.
fn named(name: &str) -> Option<(f32, f32)> {
    let mm = |w: f32, h: f32| (w * 96.0 / 25.4, h * 96.0 / 25.4);
    let inches = |w: f32, h: f32| (w * 96.0, h * 96.0);
    Some(match name.to_ascii_lowercase().as_str() {
        "a5" => mm(148.0, 210.0),
        "a4" => mm(210.0, 297.0),
        "a3" => mm(297.0, 420.0),
        "b5" => mm(176.0, 250.0),
        "b4" => mm(250.0, 353.0),
        "jis-b5" => mm(182.0, 257.0),
        "jis-b4" => mm(257.0, 364.0),
        "letter" => inches(8.5, 11.0),
        "legal" => inches(8.5, 14.0),
        "ledger" => inches(11.0, 17.0),
        _ => return None,
    })
}

enum PaperSize<'a> {
    Fixed(f32, f32),
    /// Dos longitudes por resolver.
    Lengths(&'a str, &'a str),
}

/// El valor de `size` sobre un papel de `default`; `None` si no es valido.
fn paper(value: &str, default: (f32, f32)) -> Option<PaperSize<'_>> {
    let (short, long) = (default.0.min(default.1), default.0.max(default.1));
    let mut name = None;
    let mut turned = None;
    let mut lengths = Vec::new();
    for word in words(value) {
        match word.to_ascii_lowercase().as_str() {
            "auto" if words(value).len() == 1 => return Some(PaperSize::Fixed(default.0, default.1)),
            "portrait" if turned.is_none() => turned = Some(false),
            "landscape" if turned.is_none() => turned = Some(true),
            w if named(w).is_some() && name.is_none() => name = named(w),
            _ if word.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == 'c' || c == 'm') => lengths.push(word),
            _ => return None,
        }
    }
    let turn = |(w, h): (f32, f32)| if turned == Some(true) { (h, w) } else { (w, h) };
    match (name, turned, &lengths[..]) {
        (Some(size), _, []) => Some(turn(size)).map(|(w, h)| PaperSize::Fixed(w, h)),
        (None, Some(_), []) => Some(turn((short, long))).map(|(w, h)| PaperSize::Fixed(w, h)),
        (None, None, [side]) => Some(PaperSize::Lengths(side, side)),
        (None, None, [w, h]) => Some(PaperSize::Lengths(w, h)),
        _ => None,
    }
}

fn block(text: &str) -> Rc<DeclarationBlock> {
    Rc::new(DeclarationBlock::parse(text, &ParseOptions::default()))
}

impl StyleEngine {
    /// El papel y los margenes de la hoja `n` (desde 0), partiendo de `default`. Las unidades
    /// relativas a la fuente son las del elemento raiz.
    pub fn page_box(&mut self, doc: &Document, state: &dyn ElementState, n: usize, default: PageBox) -> PageBox {
        let Some(root) = doc.document_element() else { return default };
        let all: Vec<PageRule> = self.page_rules(doc);
        if all.is_empty() {
            return default;
        }
        // La primera hoja es de la derecha, salvo si el documento se lee de derecha a izquierda.
        let rtl = self.computed_style(doc, state, root, None).is_some_and(|s| s.text.direction == Direction::Rtl);
        let right = n.is_multiple_of(2) != rtl;
        let mut rules: Vec<(u8, &PageRule)> = all.iter().filter_map(|r| Some((specificity(&r.selector, n == 0, right)?, r))).collect();
        if rules.is_empty() {
            return default;
        }
        rules.sort_by_key(|r| r.0);
        let mut page = default;
        // Entre los validos manda el de la regla que mas pesa, y antes el que es `!important`.
        let sizes = rules.iter().filter_map(|r| {
            let (value, important) = split_important(r.1.size.as_deref()?);
            Some((important, paper(value, (default.width, default.height))?))
        });
        let size = sizes.max_by_key(|s| s.0).map(|s| s.1);
        match size {
            Some(PaperSize::Fixed(w, h)) => (page.width, page.height) = (w, h),
            Some(PaperSize::Lengths(w, h)) => {
                let sides = block(&format!("width:{w};height:{h}"));
                if let Some(st) = self.computed_style(doc, state, root, Some(&sides)) {
                    let side = |s: &Size| match s {
                        Size::Length(l) if !matches!(l, LengthPercentage::Percent(_)) => Some(l.resolve_non_negative(0.0)),
                        _ => None,
                    };
                    if let (Some(w), Some(h)) = (side(&st.layout.width), side(&st.layout.height)) {
                        (page.width, page.height) = (w, h);
                    }
                }
            }
            None => {}
        }
        page.width = page.width.clamp(1.0, MAX_PAPER);
        page.height = page.height.clamp(1.0, MAX_PAPER);
        let [t, r, b, l] = default.margin;
        let mut text = format!("width:auto;height:auto;margin:{t}px {r}px {b}px {l}px;");
        for (_, rule) in &rules {
            text.push_str(&rule.block.css_text());
            text.push(';');
        }
        if let Some(st) = self.computed_style(doc, state, root, Some(&block(&text))) {
            let s = &st.surround;
            let side = |m: &AutoLength, base: f32, or: f32| m.resolve(base).unwrap_or(or).clamp(0.0, MAX_PAPER);
            let (w, h) = (page.width, page.height);
            page.margin = [side(&s.margin_top, h, t), side(&s.margin_right, w, r), side(&s.margin_bottom, h, b), side(&s.margin_left, w, l)];
            // `width` y `height` son los de dentro de los margenes: la hoja se ajusta a ellos.
            let [t, r, b, l] = page.margin;
            if let Size::Length(v) = &st.layout.width {
                page.width = (v.resolve_non_negative(w) + l + r).clamp(1.0, MAX_PAPER);
            }
            if let Size::Length(v) = &st.layout.height {
                page.height = (v.resolve_non_negative(h) + t + b).clamp(1.0, MAX_PAPER);
            }
        }
        // Margenes que no dejan sitio no se aplican.
        let [t, r, b, l] = &mut page.margin;
        if *l + *r > page.width - 1.0 {
            (*l, *r) = (0.0, 0.0);
        }
        if *t + *b > page.height - 1.0 {
            (*t, *b) = (0.0, 0.0);
        }
        page
    }
}
