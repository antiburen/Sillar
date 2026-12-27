//! Los valores animados. Un valor es un texto con numeros dentro: dos se pueden mezclar si fuera de
//! los numeros dicen lo mismo, y asi valen longitudes, listas, `viewBox`, `d` y colores. Lo demas
//! salta de uno a otro.

use crate::limits::MAX_NUMBERS;
use sillar_css::{AbsColor, DeclarationBlock, ParseOptions, PropertyValue, Value as Declared};

/// Un texto partido en sus numeros y lo que hay entre ellos.
#[derive(Clone)]
pub(crate) struct Template {
    /// Lo que va delante de cada numero, y al final lo que sobra: uno mas que `numbers`.
    text: Vec<Box<str>>,
    pub numbers: Vec<f64>,
}

/// Un valor ya partido.
#[derive(Clone)]
pub(crate) struct Value {
    pub text: String,
    pub template: Template,
}

impl Value {
    pub fn new(text: String) -> Self {
        let template = Template::new(&text);
        Self { text, template }
    }
}

/// Longitud en bytes del numero que empieza en `s`, o nada.
fn number_at(s: &[u8]) -> Option<usize> {
    let digits = |i: &mut usize| {
        let from = *i;
        while s.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > from
    };
    let mut i = usize::from(matches!(s.first(), Some(b'+' | b'-')));
    let whole = digits(&mut i);
    let mut fraction = false;
    if s.get(i) == Some(&b'.') && s.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        fraction = digits(&mut i);
    }
    if !whole && !fraction {
        return None;
    }
    if matches!(s.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1 + usize::from(matches!(s.get(i + 1), Some(b'+' | b'-')));
        if digits(&mut j) {
            i = j;
        }
    }
    Some(i)
}

impl Template {
    pub fn new(s: &str) -> Self {
        let bytes = s.as_bytes();
        let (mut text, mut numbers) = (Vec::new(), Vec::new());
        let (mut i, mut from) = (0, 0);
        while i < bytes.len() && numbers.len() < MAX_NUMBERS {
            // `#f00` es un color, no el numero 0 detras de una letra.
            let hex = bytes[i] == b'#';
            match number_at(&bytes[i..]).filter(|_| !hex) {
                Some(n) => {
                    if let Ok(v) = s[i..i + n].parse::<f64>()
                        && v.abs() <= f64::from(f32::MAX)
                    {
                        text.push(s[from..i].into());
                        numbers.push(v);
                        from = i + n;
                    }
                    i += n;
                }
                None if hex => i += 1 + bytes[i + 1..].iter().take_while(|b| b.is_ascii_alphanumeric()).count(),
                None => i += 1,
            }
        }
        text.push(s[from..].into());
        Self { text, numbers }
    }

    /// Fuera de los numeros dicen lo mismo, sin contar espacios, comas ni `px`.
    pub fn matches(&self, other: &Self) -> bool {
        let bare = |t: &str| t.replace("px", "").chars().filter(|c| !c.is_whitespace() && *c != ',').collect::<String>();
        self.numbers.len() == other.numbers.len() && self.text.iter().zip(&other.text).all(|(a, b)| a == b || bare(a) == bare(b))
    }

    /// El texto con `numbers` en los huecos de este.
    pub fn write(&self, numbers: &[f64]) -> String {
        let mut out = String::new();
        for (i, v) in numbers.iter().enumerate() {
            let before = self.text.get(i).map_or(" ", |t| t);
            out.push_str(before);
            // `10-5` son dos numeros: al escribirlos hace falta separarlos.
            if before.is_empty() && i > 0 {
                out.push(' ');
            }
            out.push_str(&written(*v));
        }
        out.push_str(self.text.last().map_or("", |t| t));
        out
    }
}

/// Un numero como se escribe en un atributo.
pub(crate) fn written(v: f64) -> String {
    let v = v as f32;
    if v.is_finite() { (v + 0.0).to_string() } else { "0".to_string() }
}

/// Las propiedades cuyo valor es un color.
pub(crate) fn is_color(attribute: &str) -> bool {
    matches!(attribute, "fill" | "stroke" | "stop-color" | "color" | "flood-color" | "lighting-color")
}

/// El color como `rgb()` o `rgba()`, para poder mezclarlo; lo que no es un color se deja.
pub(crate) fn as_rgb(s: &str) -> String {
    if s.contains([';', '}']) || s.eq_ignore_ascii_case("currentcolor") {
        return s.to_string();
    }
    let block = DeclarationBlock::parse(&format!("color:{s}"), &ParseOptions::default());
    match block.declarations().first().map(|d| &d.value) {
        Some(Declared::Parsed(PropertyValue::color(c))) => {
            let [r, g, b, a] = c.resolve(AbsColor::BLACK).to_rgba8();
            if a == 255 { format!("rgb({r}, {g}, {b})") } else { format!("rgba({r}, {g}, {b}, {})", f32::from(a) / 255.0) }
        }
        _ => s.to_string(),
    }
}

/// `a` y `b` mezclados en `s`; si no se pueden mezclar, el que este mas cerca.
pub(crate) fn mix(a: &Value, b: &Value, s: f64) -> String {
    let (x, y) = (&a.template, &b.template);
    if !x.matches(y) || x.numbers.is_empty() {
        return if s < 0.5 { a.text.clone() } else { b.text.clone() };
    }
    // Los componentes de un color son enteros.
    let whole = y.text.first().is_some_and(|t| t.trim_start().starts_with("rgb"));
    let numbers: Vec<f64> = x
        .numbers
        .iter()
        .zip(&y.numbers)
        .enumerate()
        .map(|(i, (a, b))| {
            let v = a + (b - a) * s;
            if whole && i < 3 { v.round() } else { v }
        })
        .collect();
    y.write(&numbers)
}

/// `value` mas `times` veces `added`, numero a numero. Nada si no son sumables.
pub(crate) fn plus(value: &Template, added: &Template, times: f64) -> Option<String> {
    if !value.matches(added) || value.numbers.is_empty() {
        return None;
    }
    let numbers: Vec<f64> = value.numbers.iter().zip(&added.numbers).map(|(a, b)| a + b * times).collect();
    Some(value.write(&numbers))
}

/// Cuanto hay de `a` a `b`, para `paced`; nada si no se puede medir.
pub(crate) fn distance(a: &Template, b: &Template) -> Option<f64> {
    if !a.matches(b) || a.numbers.is_empty() {
        return None;
    }
    Some(a.numbers.iter().zip(&b.numbers).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt())
}
