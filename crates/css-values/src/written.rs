//! La forma escrita de un valor declarado, como la conserva Chrome: `1in` sigue siendo `1in`,
//! `bold` sigue siendo `bold` y `calc(1px + 2px)` se lee `calc(3px)`, aunque el valor guardado
//! sean pixeles y numeros. Solo se guarda cuando se leeria distinto que lo analizado, y solo la
//! miran el CSSOM y Typed OM: la cascada y los estilos computados leen el valor.
//!
//! Para casi todo se parte del texto que ya escribe el valor (que ordena y omite como Chrome) y
//! se le devuelven los numeros, unidades y palabras con los que se escribio. Las transformaciones y
//! las posiciones se escriben desde lo escrito, porque su texto analizado ya no tiene los mismos
//! argumentos.

use crate::calc::is_math_function;
use crate::color::{Specified, system_keyword};
use crate::context::Ctx;
use crate::declaration::RawValue;
use crate::parser::Parser;
use crate::properties::{LonghandId, PropertyValue};
use crate::shorthand::{self, ShorthandId};
use crate::token::{Tok, Token, preprocess, tokenize};
use crate::util::write_number;
use std::borrow::Cow;
use std::cell::RefCell;

/// Lo que se guarda en la declaracion: un puntero, para que el resto no pague.
pub(crate) type Written = Box<Box<str>>;

/// Tramos de fuente que toco cada longhand de una abreviatura: indices de token, sin el final.
pub(crate) type Pieces = RefCell<Vec<(LonghandId, usize, usize)>>;

/// Profundidad de funciones anidadas que se reescribe; mas adentro se copia tal cual.
const MAX_DEPTH: usize = 16;
/// Terminos distintos de una suma de `calc()`.
const MAX_TERMS: usize = 16;
/// Numeros de un valor entre los que se busca el que corresponde a uno que no esta en su sitio.
const MAX_SEARCH: usize = 64;

/// Como se rehace el texto de una longhand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// El texto analizado con los numeros y palabras escritos.
    Plain,
    /// Lo escrito: las transformaciones no se reordenan ni ganan argumentos.
    Verbatim,
    /// `x y [z]`, con las palabras en su orden.
    Position,
    /// Una sola coordenada, escrita como se puso.
    Coordinate,
}

fn shape(id: LonghandId) -> Shape {
    use LonghandId as L;
    match id {
        L::transform | L::font_style => Shape::Verbatim,
        L::transform_origin | L::perspective_origin | L::object_position => Shape::Position,
        L::background_position_x | L::background_position_y | L::mask_position_x | L::mask_position_y => Shape::Coordinate,
        _ => Shape::Plain,
    }
}

const NONE: &[(&str, Class, f32)] = &[];

/// Palabras que el analisis convierte en numeros.
fn keywords(id: LonghandId) -> &'static [(&'static str, Class, f32)] {
    use Class as C;
    use LonghandId as L;
    match id {
        L::font_weight => &[("bold", C::Number, 700.0), ("normal", C::Number, 400.0)],
        L::font_stretch => &[
            ("ultra-condensed", C::Percent, 50.0),
            ("extra-condensed", C::Percent, 62.5),
            ("condensed", C::Percent, 75.0),
            ("semi-condensed", C::Percent, 87.5),
            ("normal", C::Percent, 100.0),
            ("semi-expanded", C::Percent, 112.5),
            ("expanded", C::Percent, 125.0),
            ("extra-expanded", C::Percent, 150.0),
            ("ultra-expanded", C::Percent, 200.0),
        ],
        L::background_position_x | L::mask_position_x => &[("left", C::Percent, 0.0), ("center", C::Percent, 50.0), ("right", C::Percent, 100.0)],
        L::background_position_y | L::mask_position_y => &[("top", C::Percent, 0.0), ("center", C::Percent, 50.0), ("bottom", C::Percent, 100.0)],
        L::border_top_width
        | L::border_right_width
        | L::border_bottom_width
        | L::border_left_width
        | L::outline_width
        | L::column_rule_width
        | L::row_rule_width => &[("thin", C::Length, 1.0), ("medium", C::Length, 3.0), ("thick", C::Length, 5.0)],
        _ => &[],
    }
}

/// Las que se recortan al analizar: su numero escrito manda aunque no coincida.
fn clamped(id: LonghandId) -> bool {
    use LonghandId as L;
    matches!(id, L::opacity | L::fill_opacity | L::stroke_opacity | L::stop_opacity | L::flood_opacity)
}

/// Lo mismo para una abreviatura, de una sola pasada: hay abreviaturas con muchas longhands.
pub(crate) fn may_differ_in(shorthand: ShorthandId, view: View) -> bool {
    // Que abreviaturas tienen palabras que se convierten, sin recorrer sus longhands (hasta 17).
    use LonghandId as L;
    use ShorthandId as S;
    let (words, more, position) = match shorthand {
        S::Border | S::BorderWidth | S::BorderTop | S::BorderRight | S::BorderBottom | S::BorderLeft => (keywords(L::border_top_width), NONE, false),
        S::BorderBlock | S::BorderInline | S::BorderBlockStart | S::BorderBlockEnd | S::BorderInlineStart | S::BorderInlineEnd => {
            (keywords(L::border_top_width), NONE, false)
        }
        S::BorderBlockWidth | S::BorderInlineWidth | S::Outline | S::ColumnRule | S::RowRule | S::Rule | S::RuleWidth => {
            (keywords(L::border_top_width), NONE, false)
        }
        S::Font => (keywords(L::font_weight), keywords(L::font_stretch), false),
        S::Background | S::Mask | S::BackgroundPosition | S::MaskPosition => (NONE, NONE, true),
        _ => (NONE, NONE, false),
    };
    view.toks.iter().any(|t| match &t.token {
        Token::Dimension { unit, .. } => converted(unit),
        Token::Function(f) => is_math_function(f),
        Token::Ident(w) => words.iter().chain(more).any(|k| w.eq_ignore_ascii_case(k.0)),
        _ => false,
    }) || position && position_may_differ(view)
}

/// Las unidades que el analisis convierte, o escritas en mayusculas. Las relativas dejan el valor
/// sin analizar.
fn converted(unit: &str) -> bool {
    matches!(unit, "in" | "cm" | "mm" | "q" | "pt" | "pc" | "ms" | "turn" | "rad" | "grad") || unit.bytes().any(|b| b.is_ascii_uppercase())
}

/// Mirada barata a los componentes: `false` si no hay nada que el analisis pueda haber cambiado.
pub(crate) fn may_differ(id: LonghandId, view: View) -> bool {
    let shape = shape(id);
    // Una posicion con palabras, o de un solo valor, se completa de otra forma que la analizada.
    if matches!(shape, Shape::Position | Shape::Coordinate) && position_may_differ(view) {
        return true;
    }
    let words = keywords(id);
    // Un `calc()` con porcentajes y pixeles se escribe desde su valor como lo escribe Chrome.
    let plain_sum = || {
        !clamped(id)
            && id != LonghandId::filter
            && id != LonghandId::backdrop_filter
            && view.toks.iter().any(|t| matches!(t.token, Token::Percentage(_)))
            && view.toks.iter().all(|t| !matches!(&t.token, Token::Dimension { unit, .. } if unit != "px"))
    };
    view.toks.iter().any(|t| match &t.token {
        Token::Dimension { unit, .. } => converted(unit) || id == LonghandId::font_style,
        Token::Function(f) => shape == Shape::Verbatim || is_math_function(f) && !plain_sum(),
        Token::Ident(w) => words.iter().any(|k| w.eq_ignore_ascii_case(k.0)),
        Token::Number { value, .. } => clamped(id) && !(0.0..=1.0).contains(value),
        Token::Percentage(_) => id == LonghandId::filter || id == LonghandId::backdrop_filter,
        _ => false,
    })
}

/// Si hay una palabra de posicion fuera de una funcion (las de un degradado no cuentan), o el
/// valor es un solo numero.
fn position_may_differ(view: View) -> bool {
    let (mut i, mut pieces, mut numbers) = (0, 0, 0);
    while i < view.toks.len() {
        match &view.toks[i].token {
            Token::Whitespace => {}
            Token::Ident(w) if ["left", "right", "top", "bottom", "center"].iter().any(|k| w.eq_ignore_ascii_case(k)) => return true,
            Token::Number { .. } | Token::Percentage(_) | Token::Dimension { .. } => (pieces, numbers) = (pieces + 1, numbers + 1),
            _ => pieces += 1,
        }
        i = view.end(i);
    }
    (pieces, numbers) == (1, 1)
}

/// La forma escrita de un valor analizado, si no es la que escribe `value`.
pub(crate) fn of_parsed(id: LonghandId, src: &str, toks: View, value: &PropertyValue) -> Option<Written> {
    let shape = shape(id);
    // Lo mas comun (`bold`, `200ms`, `1in`) no necesita ni escribir el valor para saber que difiere.
    if shape == Shape::Plain
        && let Some(text) = lone(id, toks)
    {
        return Some(Box::new(text.into()));
    }
    let _specified = Specified::begin();
    let parsed = value.to_css();
    // Escrito tal como se leera (`calc(100% - 10px)`): no hay nada que rehacer.
    let first = toks.toks.iter().find(|t| t.token != Token::Whitespace);
    let last = toks.toks.iter().rev().find(|t| t.token != Token::Whitespace);
    let written = first.zip(last).and_then(|(a, b)| src.get(a.start as usize..b.end as usize)).unwrap_or_default();
    if written.bytes().filter(|b| !b.is_ascii_whitespace()).eq(parsed.bytes().filter(|b| !b.is_ascii_whitespace())) {
        return None;
    }
    let out = match shape {
        Shape::Verbatim | Shape::Coordinate => normalize(src, toks, true),
        Shape::Position => {
            position(src, toks, id == LonghandId::transform_origin).map(|layers| layers.iter().map(Position::all).collect::<Vec<_>>().join(", "))?
        }
        Shape::Plain => restore(&parsed, &atoms(id, toks), id == LonghandId::filter || id == LonghandId::backdrop_filter, clamped(id)),
    };
    (out != parsed && !out.is_empty()).then(|| Box::new(out.into()))
}

/// Un valor de una sola pieza que seguro se lee distinto: una longitud en unidades absolutas que
/// no son pixeles, un tiempo o un angulo en otra unidad, o una palabra que se computa como numero.
fn lone(id: LonghandId, view: View) -> Option<String> {
    let mut pieces = view.toks.iter().filter(|t| t.token != Token::Whitespace);
    let (t, None) = (pieces.next()?, pieces.next()) else { return None };
    match &t.token {
        Token::Dimension { value, unit } => {
            let unit = if unit.bytes().any(|b| b.is_ascii_uppercase()) { unit.to_ascii_lowercase().into() } else { Cow::Borrowed(&**unit) };
            let converted = matches!(&*unit, "in" | "cm" | "mm" | "q" | "pt" | "pc" | "ms" | "turn" | "rad" | "grad") && *value != 0.0;
            converted.then(|| number_text(*value, &unit))
        }
        Token::Ident(w) => keywords(id).iter().find(|k| w.eq_ignore_ascii_case(k.0)).map(|k| k.0.to_string()),
        _ => None,
    }
}

/// El texto de un valor sin analizar (depende de la fuente, del viewport o de la pantalla) con los
/// numeros, las unidades, los espacios y los `calc()` como los pone Chrome, si cambia algo.
pub(crate) fn of_text(text: &str) -> Option<Written> {
    if canonical(text) {
        return None;
    }
    let src = preprocess(text);
    let toks = tokenize(&src);
    let out = normalize(&src, View::new(&toks, 0), false);
    (out != text && !out.is_empty()).then(|| Box::new(out.into()))
}

/// Como se lee una longhand que se quedo sin analizar, si no es su texto tal cual. La de una
/// abreviatura se saca de la abreviatura, que se vuelve a analizar.
pub(crate) fn of_unparsed(id: LonghandId, raw: &RawValue) -> Option<Written> {
    let Some(shorthand) = raw.shorthand else {
        // Un color del sistema ya se lee por su cuenta.
        return if system_keyword(&raw.text).is_some() { None } else { of_text(&raw.text) };
    };
    let src = preprocess(&raw.text);
    let toks = tokenize(&src);
    let view = View::new(&toks, 0);
    let pieces = Pieces::default();
    let cx = Ctx::parse_time(raw.quirks, raw.base.as_ref()).with_pieces(&pieces);
    let expanded = shorthand::parse(shorthand, &mut Parser::new(&src, &toks), &cx)?;
    let value = expanded.iter().find(|x| x.0 == id)?;
    let _specified = Specified::begin();
    of_piece(id, &src, view, &own_pieces(shorthand, id, view, &pieces.borrow()), &value.1.to_css(), true)
}

/// La forma escrita de la longhand `id`, de valor `value`, que salio de analizar `shorthand`, si
/// no es la que escribe el valor. `recorded` es lo que apunto el analizador.
pub(crate) fn of_shorthand(
    shorthand: ShorthandId,
    id: LonghandId,
    value: &PropertyValue,
    src: &str,
    toks: View,
    recorded: &[(LonghandId, usize, usize)],
) -> Option<Written> {
    let pieces = own_pieces(shorthand, id, toks, recorded);
    if !pieces.iter().any(|&(a, b)| may_differ(id, toks.slice(a, b))) {
        return None;
    }
    if let [(a, b)] = pieces[..]
        && shape(id) == Shape::Plain
        && let Some(text) = lone(id, toks.slice(a, b))
    {
        return Some(Box::new(text.into()));
    }
    let _specified = Specified::begin();
    of_piece(id, src, toks, &pieces, &value.to_css(), false)
}

/// Los tramos de una longhand, con indices sobre `toks`.
fn own_pieces(shorthand: ShorthandId, id: LonghandId, toks: View, recorded: &[(LonghandId, usize, usize)]) -> Vec<(usize, usize)> {
    if shorthand == ShorthandId::BorderRadius {
        // La gramatica de las esquinas no la recorre el analizador longhand a longhand.
        return shorthand.longhands().iter().position(|x| *x == id).map(|corner| radius_pieces(toks, corner)).unwrap_or_default();
    }
    recorded.iter().filter(|x| x.0 == id).map(|x| (x.1.saturating_sub(toks.base), x.2.saturating_sub(toks.base))).collect()
}

/// La de una longhand que salio de una abreviatura: `pieces` son sus tramos, uno por capa, con
/// indices sobre `toks`. `value` es el texto del valor analizado; si `unparsed`, el valor se queda
/// sin analizar y sin esto la longhand no se leeria.
fn of_piece(id: LonghandId, src: &str, toks: View, pieces: &[(usize, usize)], value: &str, unparsed: bool) -> Option<Written> {
    let parsed = (!unparsed).then_some(value);
    let slice = |&(a, b): &(usize, usize)| toks.slice(a, b);
    if pieces.is_empty() {
        return None;
    }
    if shape(id) == Shape::Coordinate {
        let x = matches!(id, LonghandId::background_position_x | LonghandId::mask_position_x);
        let mut layers = Vec::with_capacity(pieces.len());
        for p in pieces {
            let found = position(src, slice(p), false)?;
            layers.extend(found.into_iter().map(|l| if x { l.x } else { l.y }));
        }
        let out = layers.join(", ");
        return (parsed != Some(&*out)).then(|| Box::new(out.into()));
    }
    let Some(parsed) = parsed else {
        // Sin numeros (un color, una palabra) vale el texto del valor, salvo las palabras que el
        // analisis convierte: un color del sistema o `bold`.
        let tokens = || pieces.iter().flat_map(|p| slice(p).toks);
        if !tokens().any(|t| matches!(t.token, Token::Number { .. } | Token::Percentage(_) | Token::Dimension { .. })) {
            let word = tokens().find_map(|t| match &t.token {
                Token::Ident(w) if system_keyword(w).is_some() || keywords(id).iter().any(|k| w.eq_ignore_ascii_case(k.0)) => Some(w),
                _ => None,
            });
            let out = word.map_or_else(|| value.to_string(), |w| w.to_ascii_lowercase());
            return (!out.is_empty()).then(|| Box::new(out.into()));
        }
        let mut parts: Vec<String> = pieces.iter().map(|p| normalize(src, slice(p), false)).filter(|s| !s.is_empty()).collect();
        // Los dos radios de una esquina van separados por un espacio y, si coinciden, son uno.
        let corner = matches!(
            id,
            LonghandId::border_top_left_radius
                | LonghandId::border_top_right_radius
                | LonghandId::border_bottom_right_radius
                | LonghandId::border_bottom_left_radius
        );
        if corner {
            parts.dedup();
        }
        return (!parts.is_empty()).then(|| Box::new(parts.join(if corner { " " } else { ", " }).into()));
    };
    let found: Vec<Atom> = pieces.iter().flat_map(|p| atoms(id, slice(p))).collect();
    let out = restore(parsed, &found, false, false);
    (out != parsed).then(|| Box::new(out.into()))
}

/// El texto de un `font` sin analizar en el orden de la gramatica, sin lo que dice `normal` y con
/// espacios a los lados de la barra (CSSOM 6.7.2). `None` si es una fuente del sistema, que no
/// tiene partes.
pub(crate) fn font_order(src: &str, toks: View, recorded: &[(LonghandId, usize, usize)]) -> Option<String> {
    use LonghandId as L;
    let mut out = String::new();
    for id in [L::font_style, L::font_variant_caps, L::font_weight, L::font_stretch, L::font_size, L::line_height, L::font_family] {
        let Some(&(a, b)) = own_pieces(ShorthandId::Font, id, toks, recorded).first() else { continue };
        let piece = toks.slice(a, b);
        let first = piece.toks.iter().find(|t| t.token != Token::Whitespace)?;
        let last = piece.toks.iter().rev().find(|t| t.token != Token::Whitespace)?;
        let text = src.get(first.start as usize..last.end as usize)?;
        if id != L::font_family && text.eq_ignore_ascii_case("normal") {
            continue;
        }
        if !out.is_empty() {
            out.push_str(if id == L::line_height { " / " } else { " " });
        }
        // Las palabras clave, en minusculas; los nombres de familia, como se escribieron.
        if id != L::font_family && matches!(first.token, Token::Ident(_)) {
            out.push_str(&text.to_ascii_lowercase());
        } else {
            out.push_str(text);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Las esquinas de `border-radius` no salen del analizador: la gramatica es `h{1,4} [/ v{1,4}]?`.
fn radius_pieces(view: View, corner: usize) -> Vec<(usize, usize)> {
    let (mut groups, mut i) = (vec![Vec::new()], 0);
    while i < view.len() {
        let end = view.end(i);
        match view.toks[i].token {
            Token::Whitespace => {}
            Token::Delim('/') => groups.push(Vec::new()),
            _ => {
                if let Some(g) = groups.last_mut() {
                    g.push((i, end));
                }
            }
        }
        i = end;
    }
    groups.iter().take(2).filter_map(|g| g.get(box_index(corner, g.len())).copied()).collect()
}

/// De uno a cuatro valores con la regla arriba, derecha, abajo, izquierda.
pub(crate) fn box_index(side: usize, given: usize) -> usize {
    match (side, given) {
        (i, n) if i < n => i,
        (3, n) if n >= 2 => 1,
        _ => 0,
    }
}

/// El texto de una abreviatura con las formas escritas de sus longhands. `parts` son los textos de
/// cada una (el escrito si lo hay) e `ids`, sus propiedades.
pub(crate) fn shorthand(serialized: &str, ids: &[LonghandId], parts: &[String]) -> String {
    let mut found = Vec::new();
    for (id, text) in ids.iter().zip(parts) {
        let toks = tokenize(text);
        found.extend(atoms(*id, View::new(&toks, 0)));
    }
    restore(serialized, &found, false, false)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class {
    Number,
    Percent,
    Length,
    Time,
    Angle,
    Resolution,
    Other,
}

/// Un numero (o palabra o funcion matematica que lo es) de lo escrito.
struct Atom {
    class: Class,
    /// `None`: una funcion que no se reduce a un numero.
    value: Option<f64>,
    text: String,
    math: bool,
}

/// Clase de una unidad y su factor a la canonica de la clase.
fn unit_class(unit: &str) -> (Class, f64) {
    match unit {
        "px" => (Class::Length, 1.0),
        "in" => (Class::Length, 96.0),
        "cm" => (Class::Length, 96.0 / 2.54),
        "mm" => (Class::Length, 96.0 / 25.4),
        "q" => (Class::Length, 96.0 / 101.6),
        "pt" => (Class::Length, 96.0 / 72.0),
        "pc" => (Class::Length, 16.0),
        "s" => (Class::Time, 1.0),
        "ms" => (Class::Time, 0.001),
        "deg" => (Class::Angle, 1.0),
        "grad" => (Class::Angle, 0.9),
        "rad" => (Class::Angle, 180.0 / std::f64::consts::PI),
        "turn" => (Class::Angle, 360.0),
        "dppx" | "x" => (Class::Resolution, 1.0),
        "dpi" => (Class::Resolution, 1.0 / 96.0),
        "dpcm" => (Class::Resolution, 2.54 / 96.0),
        _ => (Class::Other, 1.0),
    }
}

fn number_text(v: f32, unit: &str) -> String {
    let mut out = String::with_capacity(12 + unit.len());
    write_number(v, &mut out);
    out.extend(unit.chars().map(|c| c.to_ascii_lowercase()));
    out
}

/// Un tramo de tokens. El cierre de cada bloque se apunta con su indice en la lista entera:
/// `base` es el del primero del tramo.
#[derive(Clone, Copy)]
pub(crate) struct View<'a, 't> {
    toks: &'a [Tok<'t>],
    base: usize,
}

impl<'a, 't> View<'a, 't> {
    pub(crate) fn new(toks: &'a [Tok<'t>], base: usize) -> Self {
        Self { toks, base }
    }

    fn len(&self) -> usize {
        self.toks.len()
    }

    fn slice(&self, from: usize, to: usize) -> Self {
        let to = to.min(self.len());
        let from = from.min(to);
        Self { toks: &self.toks[from..to], base: self.base + from }
    }

    /// Fin (sin incluir) del componente que empieza en `i`: el token o el bloque entero.
    fn end(&self, i: usize) -> usize {
        let t = &self.toks[i];
        if !t.token.is_open() {
            return i + 1;
        }
        (t.close as usize).saturating_sub(self.base).saturating_add(1).clamp(i + 1, self.len())
    }

    /// Lo de dentro del bloque que ocupa de `i` a `end`.
    fn inside(&self, i: usize, end: usize) -> Self {
        let closed = end > i + 1 && self.toks[end - 1].token == Token::ParenClose;
        self.slice(i + 1, if closed { end - 1 } else { end })
    }

    /// El texto del componente que ocupa de `i` a `end`.
    fn text<'s>(&self, src: &'s str, i: usize, end: usize) -> &'s str {
        &src[self.toks[i].start as usize..self.toks[end - 1].end as usize]
    }
}

/// Los numeros de lo escrito, en orden.
fn atoms(id: LonghandId, view: View) -> Vec<Atom> {
    let words = keywords(id);
    let mut out = Vec::new();
    let mut i = 0;
    while i < view.len() {
        let atom = |class, value: f64, text| Atom { class, value: Some(value), text, math: false };
        match &view.toks[i].token {
            Token::Number { value, .. } => out.push(atom(Class::Number, (*value).into(), number_text(*value, ""))),
            Token::Percentage(v) => out.push(atom(Class::Percent, (*v).into(), number_text(*v, "%"))),
            Token::Dimension { value, unit } => {
                let unit = unit.to_ascii_lowercase();
                let (class, factor) = unit_class(&unit);
                out.push(atom(class, f64::from(*value) * factor, number_text(*value, &unit)));
            }
            Token::Ident(w) => {
                if let Some(&(word, class, value)) = words.iter().find(|k| w.eq_ignore_ascii_case(k.0)) {
                    out.push(atom(class, value.into(), word.into()));
                }
            }
            Token::Function(f) if is_math_function(f) => {
                let end = view.end(i);
                if let Some((text, constant)) = math(f, view.inside(i, end)) {
                    let (class, value) = constant.map_or((Class::Other, None), |(c, v)| (c, Some(v)));
                    out.push(Atom { class, value, text, math: true });
                }
                i = end;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    out
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-4 * a.abs().max(b.abs()).max(1.0)
}

/// `parsed` con cada numero cambiado por el escrito que vale lo mismo.
fn restore(parsed: &str, atoms: &[Atom], percent_is_number: bool, clamped: bool) -> String {
    let toks = tokenize(parsed);
    let view = View::new(&toks, 0);
    let mut used = vec![false; atoms.len()];
    let numeric = |t: &Token| matches!(t, Token::Number { .. } | Token::Percentage(_) | Token::Dimension { .. });
    let count = toks.iter().filter(|t| numeric(&t.token)).count();
    let mut out = String::with_capacity(parsed.len());
    let (mut i, mut k) = (0, 0);
    while i < toks.len() {
        let t = &toks[i];
        let end = if matches!(&t.token, Token::Function(f) if is_math_function(f)) { view.end(i) } else { i + 1 };
        let whole = view.text(parsed, i, end);
        let found = match &t.token {
            Token::Number { value, .. } => Some((Class::Number, f64::from(*value))),
            Token::Percentage(v) => Some((Class::Percent, f64::from(*v))),
            Token::Dimension { value, unit } => {
                let (class, factor) = unit_class(&unit.to_ascii_lowercase());
                Some((class, f64::from(*value) * factor))
            }
            _ => None,
        };
        let Some((class, value)) = found else {
            out.push_str(whole);
            i = end;
            continue;
        };
        let fits = |j: usize, used: &[bool]| {
            let a = &atoms[j];
            !used[j]
                && a.value.is_some_and(|v| {
                    (a.class == class && same(v, value)) || (percent_is_number && a.class == Class::Percent && class == Class::Number && same(v / 100.0, value))
                })
        };
        let by_place = (k < atoms.len() && fits(k, &used)).then_some(k);
        // En una lista muy larga solo vale el que esta en su sitio: buscar seria cuadratico.
        let anywhere = || if atoms.len() <= MAX_SEARCH { (0..atoms.len()).find(|&j| fits(j, &used)) } else { None };
        let pick = by_place.or_else(anywhere).or_else(|| {
            // Recortado al analizar (`calc(-1px)`, `opacity: 2`): si solo hay uno, es ese.
            (count == 1 && atoms.len() == 1 && (atoms[0].math || (clamped && atoms[0].class == Class::Number))).then_some(0)
        });
        match pick {
            Some(j) => {
                used[j] = true;
                out.push_str(&atoms[j].text);
            }
            None => out.push_str(whole),
        }
        (i, k) = (end, k + 1);
    }
    out
}

/// Nombres de funcion que no van en minusculas.
const FUNCTION_CASE: [&str; 14] = [
    "translateX",
    "translateY",
    "translateZ",
    "scaleX",
    "scaleY",
    "scaleZ",
    "rotateX",
    "rotateY",
    "rotateZ",
    "skewX",
    "skewY",
    "translate3d",
    "scale3d",
    "rotate3d",
];

/// Lo escrito con los espacios, numeros, unidades, nombres de funcion y `calc()` como los pone
/// Chrome. `lower`: tambien las palabras, donde todas son del lenguaje.
fn normalize(src: &str, toks: View, lower: bool) -> String {
    let mut out = String::new();
    write_list(src, toks, lower, "", 0, &mut out);
    out
}

fn write_list(src: &str, view: View, lower: bool, function: &str, depth: usize, out: &mut String) {
    let start = out.len();
    let mut space = false;
    let mut i = 0;
    while i < view.len() {
        let t = &view.toks[i];
        let end = view.end(i);
        match &t.token {
            Token::Whitespace => {
                space = out.len() > start;
                i = end;
                continue;
            }
            Token::Comma => {
                out.push(',');
                space = true;
                i = end;
                continue;
            }
            _ => {}
        }
        if matches!(t.token, Token::Delim('/')) {
            space = out.len() > start;
        }
        if space {
            out.push(' ');
        }
        space = matches!(t.token, Token::Delim('/'));
        let raw = view.text(src, i, end);
        match &t.token {
            // Un cero sin unidad donde va una longitud o un angulo.
            Token::Number { value: 0.0, .. } if function.starts_with("translate") || function == "perspective" => out.push_str("0px"),
            Token::Number { value: 0.0, .. } if function.starts_with("rotate") && function != "rotate3d" || function.starts_with("skew") => {
                out.push_str("0deg");
            }
            Token::Number { value, .. } => out.push_str(&number_text(*value, "")),
            Token::Percentage(v) if function.starts_with("scale") => out.push_str(&number_text(*v / 100.0, "")),
            Token::Percentage(v) => out.push_str(&number_text(*v, "%")),
            Token::Dimension { value, unit } => out.push_str(&number_text(*value, unit)),
            Token::Ident(w) if lower => out.extend(w.chars().map(|c| c.to_ascii_lowercase())),
            Token::Function(f) if is_math_function(f) => match math(f, view.inside(i, end)) {
                Some((text, _)) => out.push_str(&text),
                None => out.push_str(raw),
            },
            Token::Function(f) if depth < MAX_DEPTH => {
                let name = FUNCTION_CASE.iter().find(|n| f.eq_ignore_ascii_case(n)).map_or_else(|| f.to_ascii_lowercase(), |n| (*n).to_string());
                out.push_str(&name);
                out.push('(');
                write_list(src, view.inside(i, end), lower, &name, depth + 1, out);
                out.push(')');
            }
            _ => out.push_str(raw),
        }
        i = end;
    }
}

/// Si normalizar no cambiaria nada: minusculas, un espacio entre componentes, ningun numero con
/// ceros o signo de mas y ninguna funcion matematica.
fn canonical(text: &str) -> bool {
    let b = text.as_bytes();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        let before = i.checked_sub(1).map(|j| b[j]);
        let bad = match c {
            b'A'..=b'Z' | b'\t' | b'\n' | b'+' => true,
            b' ' => matches!(b.get(i + 1), Some(b' ' | b',' | b')')) || before == Some(b'('),
            b',' => b.get(i + 1) != Some(&b' '),
            b'.' => digit(i + 1) && !before.is_some_and(|p| p.is_ascii_digit()),
            b'0' => {
                let starts = !before.is_some_and(|p| p.is_ascii_digit() || p == b'.');
                let trailing = before.is_some() && !digit(i + 1) && {
                    let zeros = b[..=i].iter().rev().take_while(|x| **x == b'0').count();
                    let j = i + 1 - zeros;
                    let dot = b[..j].iter().rev().take_while(|x| x.is_ascii_digit()).count();
                    j > dot && b[j - dot - 1] == b'.'
                };
                (starts && digit(i + 1)) || trailing
            }
            b'(' => ["calc", "min", "max", "clamp"].iter().any(|f| text[..i].ends_with(f)),
            _ => false,
        };
        if bad {
            return false;
        }
        i += 1;
    }
    true
}

/// Terminos de una suma: unidad (vacia: numero; `%`; `px`, `s`, `deg` ya convertidas) y coeficiente.
type Terms = Vec<(String, f64)>;

enum Node {
    Sum(Terms),
    /// Una funcion que no se puede reducir, ya escrita.
    Func(String),
    /// `sibling-index()` o `sibling-count()` por un numero o una cantidad: unidad y coeficiente.
    Scaled(String, f64, String),
}

/// La posicion entre hermanos, que solo se sabe al calcular.
fn counts_siblings(name: &str) -> bool {
    name == "sibling-index()" || name == "sibling-count()"
}

fn scaled_text(unit: &str, k: f64, function: String) -> String {
    if unit.is_empty() && k == 1.0 { function } else { format!("{} * {function}", sum_text(vec![(unit.into(), k)])) }
}

fn add_term(terms: &mut Terms, unit: &str, v: f64) -> Option<()> {
    match terms.iter().position(|t| t.0 == unit) {
        Some(i) => terms[i].1 += v,
        None if terms.len() < MAX_TERMS => terms.push((unit.into(), v)),
        None => return None,
    }
    Some(())
}

fn leaf(unit: &str, v: f64) -> Node {
    Node::Sum(vec![(unit.into(), v)])
}

struct Expr<'a, 't> {
    view: View<'a, 't>,
    i: usize,
    depth: usize,
}

impl Expr<'_, '_> {
    fn skip_space(&mut self) {
        while self.view.toks.get(self.i).is_some_and(|t| t.token == Token::Whitespace) {
            self.i += 1;
        }
    }

    fn operator(&mut self, ops: [char; 2]) -> Option<char> {
        self.skip_space();
        match self.view.toks.get(self.i).map(|t| &t.token) {
            Some(Token::Delim(c)) if ops.contains(c) => {
                self.i += 1;
                Some(*c)
            }
            _ => None,
        }
    }

    fn sum(&mut self) -> Option<Node> {
        let mut acc = self.product()?;
        while let Some(op) = self.operator(['+', '-']) {
            let next = self.product()?;
            let (Node::Sum(mut a), Node::Sum(b)) = (acc, next) else { return None };
            for (unit, v) in b {
                add_term(&mut a, &unit, if op == '-' { -v } else { v })?;
            }
            acc = Node::Sum(a);
        }
        Some(acc)
    }

    fn product(&mut self) -> Option<Node> {
        let mut acc = self.value()?;
        while let Some(op) = self.operator(['*', '/']) {
            let next = self.value()?;
            let number = |n: &Node| match n {
                Node::Sum(t) if t.len() == 1 && t[0].0.is_empty() => Some(t[0].1),
                _ => None,
            };
            // Con la posicion entre hermanos queda el producto: `360deg * sibling-index()`.
            let amount = |n: &Node| match n {
                Node::Sum(t) if t.len() == 1 => Some(t[0].clone()),
                _ => None,
            };
            let product = match (&acc, &next) {
                (Node::Func(f), n) if counts_siblings(f) => amount(n).map(|(u, k)| (u, if op == '/' { 1.0 / k } else { k }, f.clone())),
                (n, Node::Func(f)) if counts_siblings(f) && op == '*' => amount(n).map(|(u, k)| (u, k, f.clone())),
                (Node::Scaled(u, k, f), n) => number(n).map(|x| (u.clone(), if op == '/' { k / x } else { k * x }, f.clone())),
                (n, Node::Scaled(u, k, f)) if op == '*' => number(n).map(|x| (u.clone(), k * x, f.clone())),
                _ => None,
            };
            if let Some((unit, k, f)) = product {
                acc = Node::Scaled(unit, k, f);
                continue;
            }
            let (terms, k) = match (number(&acc), number(&next)) {
                (_, Some(k)) => (acc, if op == '/' { 1.0 / k } else { k }),
                (Some(k), None) if op == '*' => (next, k),
                _ => return None,
            };
            let Node::Sum(mut terms) = terms else { return None };
            for t in &mut terms {
                t.1 *= k;
            }
            acc = Node::Sum(terms);
        }
        Some(acc)
    }

    fn value(&mut self) -> Option<Node> {
        self.skip_space();
        let view = self.view;
        let t = view.toks.get(self.i)?;
        let end = view.end(self.i);
        let node = match &t.token {
            Token::Number { value, .. } => leaf("", (*value).into()),
            Token::Percentage(v) => leaf("%", (*v).into()),
            Token::Dimension { value, unit } => {
                let unit = unit.to_ascii_lowercase();
                match unit_class(&unit) {
                    (Class::Length, f) => leaf("px", f64::from(*value) * f),
                    (Class::Time, f) => leaf("s", f64::from(*value) * f),
                    (Class::Angle, f) => leaf("deg", f64::from(*value) * f),
                    (Class::Resolution, f) => leaf("dppx", f64::from(*value) * f),
                    _ => leaf(&unit, (*value).into()),
                }
            }
            Token::Ident(w) if w.eq_ignore_ascii_case("pi") => leaf("", std::f64::consts::PI),
            Token::Ident(w) if w.eq_ignore_ascii_case("e") => leaf("", std::f64::consts::E),
            Token::ParenOpen => nested(view.inside(self.i, end), self.depth)?,
            Token::Function(f) if f.eq_ignore_ascii_case("calc") || f.eq_ignore_ascii_case("-webkit-calc") => nested(view.inside(self.i, end), self.depth)?,
            Token::Function(f) => function(f, view.inside(self.i, end), self.depth)?,
            _ => return None,
        };
        self.i = end;
        Some(node)
    }
}

fn nested(view: View, depth: usize) -> Option<Node> {
    if depth >= MAX_DEPTH {
        return None;
    }
    let mut e = Expr { view, i: 0, depth: depth + 1 };
    let node = e.sum()?;
    e.skip_space();
    (e.i >= view.len()).then_some(node)
}

/// `min()`, `max()` y `clamp()`: se calculan si todos son constantes de la misma unidad absoluta.
fn function(name: &str, view: View, depth: usize) -> Option<Node> {
    let name = name.to_ascii_lowercase();
    if matches!(&*name, "sibling-index" | "sibling-count") {
        return view.toks.iter().all(|t| t.token == Token::Whitespace).then(|| Node::Func(format!("{name}()")));
    }
    if !matches!(&*name, "min" | "max" | "clamp") || depth >= MAX_DEPTH {
        return None;
    }
    let mut args = Vec::new();
    let (mut from, mut i) = (0, 0);
    while i <= view.len() {
        if i == view.len() || view.toks[i].token == Token::Comma {
            args.push(nested(view.slice(from, i), depth + 1)?);
            from = i + 1;
            i += 1;
        } else {
            i = view.end(i);
        }
    }
    let constant = |n: &Node| match n {
        Node::Sum(t) if t.len() == 1 && matches!(&*t[0].0, "" | "px" | "s" | "deg" | "dppx") => Some((t[0].0.clone(), t[0].1)),
        _ => None,
    };
    let values: Vec<(String, f64)> = args.iter().filter_map(constant).collect();
    if values.len() == args.len() && values.windows(2).all(|w| w[0].0 == w[1].0) {
        let v = match (&*name, &values[..]) {
            ("min", [first, rest @ ..]) => rest.iter().fold(first.1, |a, b| a.min(b.1)),
            ("max", [first, rest @ ..]) => rest.iter().fold(first.1, |a, b| a.max(b.1)),
            ("clamp", [low, v, high]) => v.1.min(high.1).max(low.1),
            _ => return None,
        };
        return Some(leaf(&values[0].0, v));
    }
    let texts: Vec<String> = args
        .into_iter()
        .map(|a| match a {
            Node::Sum(t) => sum_text(t),
            Node::Func(s) => s,
            Node::Scaled(unit, k, f) => scaled_text(&unit, k, f),
        })
        .collect();
    Some(Node::Func(format!("{name}({})", texts.join(", "))))
}

/// Numero, porcentaje y despues las unidades por orden alfabetico, como los ordena Chrome.
fn sum_text(mut terms: Terms) -> String {
    let rank = |u: &str| match u {
        "" => 0,
        "%" => 1,
        _ => 2,
    };
    terms.sort_by(|a, b| (rank(&a.0), &a.0).cmp(&(rank(&b.0), &b.0)));
    let mut out = String::new();
    for (i, (unit, v)) in terms.iter().enumerate() {
        let mut v = *v as f32;
        if i > 0 {
            out.push_str(if v < 0.0 { " - " } else { " + " });
            v = v.abs();
        }
        write_number(v, &mut out);
        out.push_str(unit);
    }
    out
}

/// El texto de una funcion matematica como lo da Chrome y, si es una constante, cuanto vale.
/// `None` si usa algo que aqui no se simplifica.
fn math(name: &str, toks: View) -> Option<(String, Option<(Class, f64)>)> {
    let node = if name.eq_ignore_ascii_case("calc") || name.eq_ignore_ascii_case("-webkit-calc") { nested(toks, 0)? } else { function(name, toks, 0)? };
    Some(match node {
        Node::Sum(terms) => {
            let constant = match &terms[..] {
                [(u, v)] => Some(match &**u {
                    "" => (Class::Number, *v),
                    "%" => (Class::Percent, *v),
                    u => (unit_class(u).0, *v),
                }),
                _ => None,
            };
            (format!("calc({})", sum_text(terms)), constant)
        }
        Node::Func(text) => (text, None),
        Node::Scaled(unit, k, f) if unit.is_empty() && k == 1.0 => (f, None),
        Node::Scaled(unit, k, f) => (format!("calc({})", scaled_text(&unit, k, f)), None),
    })
}

/// Una capa de una posicion, cada eje como se escribe.
struct Position {
    x: String,
    y: String,
    z: Option<String>,
}

impl Position {
    fn all(&self) -> String {
        match &self.z {
            Some(z) => format!("{} {} {z}", self.x, self.y),
            None => format!("{} {}", self.x, self.y),
        }
    }
}

/// Las capas de una posicion escrita, o `None` si hay algo que no es una posicion.
fn position(src: &str, view: View, depth: bool) -> Option<Vec<Position>> {
    let mut layers = Vec::new();
    // Cada parte: (palabra clave, texto).
    let mut parts: Vec<(bool, String)> = Vec::new();
    let mut i = 0;
    loop {
        if i >= view.len() || view.toks[i].token == Token::Comma {
            layers.push(one_position(std::mem::take(&mut parts), depth)?);
            if i >= view.len() {
                return Some(layers);
            }
            i += 1;
            continue;
        }
        let end = view.end(i);
        match &view.toks[i].token {
            Token::Whitespace => {}
            Token::Ident(w) => {
                let w = w.to_ascii_lowercase();
                if !matches!(&*w, "left" | "right" | "top" | "bottom" | "center") {
                    return None;
                }
                parts.push((true, w));
            }
            Token::Number { value: 0.0, .. } => parts.push((false, "0px".into())),
            _ => parts.push((false, normalize(src, view.slice(i, end), true))),
        }
        if parts.len() > 4 {
            return None;
        }
        i = end;
    }
}

/// `depth`: la tercera parte es la profundidad de `transform-origin`.
fn one_position(mut parts: Vec<(bool, String)>, depth: bool) -> Option<Position> {
    let vertical = |p: &(bool, String)| p.0 && matches!(&*p.1, "top" | "bottom");
    let horizontal = |p: &(bool, String)| p.0 && matches!(&*p.1, "left" | "right");
    let center = || (true, "center".to_string());
    let z = (depth && parts.len() == 3).then(|| parts.pop()).flatten().map(|p| p.1);
    let (x, y) = match parts.len() {
        1 => {
            let p = parts.pop()?;
            if vertical(&p) { (center().1, p.1) } else { (p.1, center().1) }
        }
        2 => {
            let (b, a) = (parts.pop()?, parts.pop()?);
            if vertical(&a) || horizontal(&b) { (b.1, a.1) } else { (a.1, b.1) }
        }
        3 | 4 => {
            // Palabras con su separacion del borde.
            let mut groups: Vec<(bool, bool, String)> = Vec::new();
            for p in parts {
                match groups.last_mut() {
                    _ if p.0 => groups.push((horizontal(&p), vertical(&p), p.1)),
                    Some(g) => {
                        g.2.push(' ');
                        g.2.push_str(&p.1);
                    }
                    None => return None,
                }
            }
            if groups.len() != 2 {
                return None;
            }
            let (b, a) = (groups.pop()?, groups.pop()?);
            if a.1 || b.0 { (b.2, a.2) } else { (a.2, b.2) }
        }
        _ => return None,
    };
    Some(Position { x, y, z })
}
