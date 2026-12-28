//! Rayas de los huecos (css-gaps-1): las listas de anchos, estilos y colores de `column-rule` y
//! `row-rule`, con `repeat()`, y sus demas propiedades.
//!
//! Lo que mide una lista es dato de la pagina: tiene tope de entradas, y los `repeat()` no se
//! despliegan mas que hasta los huecos que haya.

use crate::calc::LengthPercentage;
use crate::color::Color;
use crate::context::Ctx;
use crate::parser::Parser;
use crate::properties::{LonghandId, PropertyValue, parse_value};
use crate::shorthand::ShorthandId;
use crate::util::lower;
use crate::values::{BorderStyle, CssValue, Length, keywords, parsers as ps};
use std::fmt::Debug;
use std::iter::repeat_n;
use std::rc::Rc;

/// Entradas de una lista, valores de un `repeat()`, y lo que sale de repetir al interpolar.
const MAX_ITEMS: usize = 1024;
const MAX_REPEAT: f32 = 10_000.0;

keywords! {
    /// `column-rule-break` y `row-rule-break`: donde se corta la raya.
    RuleBreak { Normal = "normal", None = "none", Intersection = "intersection" }
    RuleVisibility { Normal = "normal", All = "all", Around = "around", Between = "between" }
    /// Cual de los dos ejes se pinta encima.
    RuleOverlap { RowOverColumn = "row-over-column", ColumnOverRow = "column-over-row" }
}

#[derive(Clone, PartialEq, Debug)]
pub enum GapItem<T> {
    One(T),
    Repeat(u32, Rc<[T]>),
    /// `repeat(auto, ...)`: llena los huecos que no toman los de antes y despues.
    Auto(Rc<[T]>),
}

impl<T> GapItem<T> {
    fn values(&self) -> &[T] {
        match self {
            Self::One(v) => std::slice::from_ref(v),
            Self::Repeat(_, v) | Self::Auto(v) => v,
        }
    }

    fn shape(&self) -> (u8, usize, usize) {
        let kind = match self {
            Self::One(_) => 0,
            Self::Repeat(..) => 1,
            Self::Auto(_) => 2,
        };
        (kind, self.times(), self.values().len())
    }

    fn times(&self) -> usize {
        match self {
            Self::Repeat(n, _) => *n as usize,
            _ => 1,
        }
    }
}

/// Lo que puede ir en una lista.
pub trait GapValue: CssValue + Debug + 'static {
    /// La lista inicial, de una sola entrada.
    const INITIAL: &'static [GapItem<Self>];
    fn parse_one(p: &mut Parser, cx: &Ctx) -> Option<Self>;
}

impl GapValue for Length {
    const INITIAL: &'static [GapItem<Self>] = &[GapItem::One(Length(3.0))];
    fn parse_one(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        ps::border_width(p, cx)
    }
}

impl GapValue for BorderStyle {
    const INITIAL: &'static [GapItem<Self>] = &[GapItem::One(BorderStyle::None)];
    fn parse_one(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        Self::parse(p, cx)
    }
}

impl GapValue for Color {
    const INITIAL: &'static [GapItem<Self>] = &[GapItem::One(Color::Current)];
    fn parse_one(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        <Self as CssValue>::parse(p, cx)
    }
}

/// Los valores de una lista sin `auto`, con sus `repeat()` desplegados.
fn flat<T>(items: &[GapItem<T>]) -> impl DoubleEndedIterator<Item = &T> + Clone {
    items.iter().flat_map(each)
}

fn each<T>(item: &GapItem<T>) -> std::iter::Flatten<std::iter::RepeatN<std::slice::Iter<'_, T>>> {
    repeat_n(item.values().iter(), item.times()).flatten()
}

/// Lo de antes del `auto`, lo que repite y lo de despues; `None` si no cabe desplegado.
type Parts<T> = (Vec<T>, Option<Rc<[T]>>, Vec<T>);

/// El valor de una de las propiedades de lista; `None` es la inicial.
#[derive(Clone, PartialEq, Debug)]
pub struct GapList<T>(Option<Rc<[GapItem<T>]>>);

impl<T: GapValue> GapList<T> {
    pub const INITIAL: Self = Self(None);

    fn new(items: Vec<GapItem<T>>) -> Self {
        Self((items != T::INITIAL).then(|| items.into()))
    }

    pub fn items(&self) -> &[GapItem<T>] {
        self.0.as_deref().unwrap_or(T::INITIAL)
    }

    pub fn first(&self) -> &T {
        &self.items()[0].values()[0]
    }

    pub fn any(&self, f: impl Fn(&T) -> bool) -> bool {
        self.items().iter().any(|i| i.values().iter().any(&f))
    }

    #[doc(hidden)] // interno de sillar-css
    pub fn map(&self, f: impl Fn(&T) -> T) -> Self {
        let many = |v: &[T]| v.iter().map(&f).collect();
        let item = |i: &GapItem<T>| match i {
            GapItem::One(v) => GapItem::One(f(v)),
            GapItem::Repeat(n, v) => GapItem::Repeat(*n, many(v)),
            GapItem::Auto(v) => GapItem::Auto(many(v)),
        };
        Self::new(self.items().iter().map(item).collect())
    }

    /// El valor de cada uno de `n` huecos: la lista se repite hasta cubrirlos; con `auto`, lo de
    /// antes va a los primeros, lo de despues a los ultimos y lo repetido a los del medio.
    pub fn expand(&self, n: usize) -> Vec<T> {
        let items = self.items();
        let Some(at) = items.iter().position(|i| matches!(i, GapItem::Auto(_))) else {
            return flat(items).cycle().take(n).cloned().collect();
        };
        let mut out: Vec<T> = flat(&items[..at]).take(n).cloned().collect();
        let tail: Vec<&T> = flat(&items[at + 1..]).rev().take(n - out.len()).collect();
        let middle = n - out.len() - tail.len();
        out.extend(items[at].values().iter().cycle().take(middle).cloned());
        out.extend(tail.into_iter().rev().cloned());
        out
    }

    fn parts(&self) -> Option<Parts<T>> {
        let items = self.items();
        let fixed = |items: &[GapItem<T>]| {
            let v: Vec<T> = flat(items).take(MAX_ITEMS + 1).cloned().collect();
            (v.len() <= MAX_ITEMS).then_some(v)
        };
        Some(match items.iter().position(|i| matches!(i, GapItem::Auto(_))) {
            None => (fixed(items)?, None, Vec::new()),
            Some(at) => (fixed(&items[..at])?, Some(items[at].values().into()), fixed(&items[at + 1..])?),
        })
    }

    /// Junta dos listas entrada a entrada ("repeatable list": hasta el minimo comun multiplo).
    /// Con `auto` hacen falta los dos, y lo de antes y lo de despues del mismo largo.
    fn combine(&self, other: &Self, f: &dyn Fn(&T, &T) -> Option<T>) -> Option<Self> {
        let pairs = |a: &[T], b: &[T], len: usize| (0..len).map(|i| f(&a[i % a.len()], &b[i % b.len()])).collect::<Option<Vec<T>>>();
        let lcm = |a: usize, b: usize| {
            let (mut x, mut y) = (a, b);
            while y != 0 {
                (x, y) = (y, x % y);
            }
            (a / x).checked_mul(b).filter(|n| *n <= MAX_ITEMS)
        };
        let (a, b) = (self.parts()?, other.parts()?);
        let ones = |v: Vec<T>| v.into_iter().map(GapItem::One);
        Some(Self::new(match (a.1, b.1) {
            (None, None) => ones(pairs(&a.0, &b.0, lcm(a.0.len(), b.0.len())?)?).collect(),
            (Some(x), Some(y)) if a.0.len() == b.0.len() && a.2.len() == b.2.len() => {
                let lead = pairs(&a.0, &b.0, a.0.len())?;
                let middle = pairs(&x, &y, lcm(x.len(), y.len())?)?;
                let tail = pairs(&a.2, &b.2, a.2.len())?;
                ones(lead).chain([GapItem::Auto(middle.into())]).chain(ones(tail)).collect()
            }
            _ => return None,
        }))
    }
}

/// `repeat(n | auto, ...)`, o un valor suelto.
fn item<T>(p: &mut Parser, cx: &Ctx, one: &dyn Fn(&mut Parser, &Ctx) -> Option<T>) -> Option<GapItem<T>> {
    let Some(mut f) = p.function("repeat") else {
        return one(p, cx).map(GapItem::One);
    };
    let count = if f.keyword("auto") {
        None
    } else {
        let n = crate::calc::parse_integer(&mut f, cx).filter(|n| *n >= 1)?;
        Some((n as f32).min(MAX_REPEAT) as u32)
    };
    if !f.comma() {
        return None;
    }
    let values: Rc<[T]> = f.comma_list(|p| one(p, cx)).filter(|v| v.len() <= MAX_ITEMS)?.into();
    f.at_end().then(|| match count {
        Some(n) => GapItem::Repeat(n, values),
        None => GapItem::Auto(values),
    })
}

/// Una lista separada por comas, con un `repeat(auto)` como mucho.
fn items<T>(p: &mut Parser, cx: &Ctx, one: &dyn Fn(&mut Parser, &Ctx) -> Option<T>) -> Option<Vec<GapItem<T>>> {
    let v = p.comma_list(|p| item(p, cx, one))?;
    let autos = v.iter().filter(|i| matches!(i, GapItem::Auto(_))).count();
    // El tope es de valores escritos, tambien los de dentro de los `repeat()`.
    (autos <= 1 && v.iter().map(|i| i.values().len()).sum::<usize>() <= MAX_ITEMS).then_some(v)
}

fn write_item<T>(item: &GapItem<T>, out: &mut String, one: &dyn Fn(usize, &mut String)) {
    let count = match item {
        GapItem::One(_) => return one(0, out),
        GapItem::Repeat(n, _) => n.to_string(),
        GapItem::Auto(_) => "auto".into(),
    };
    out.push_str("repeat(");
    out.push_str(&count);
    for i in 0..item.values().len() {
        out.push_str(", ");
        one(i, out);
    }
    out.push(')');
}

impl<T: GapValue> CssValue for GapList<T> {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        items(p, cx, &T::parse_one).map(Self::new)
    }

    fn write(&self, out: &mut String) {
        for (i, item) in self.items().iter().enumerate() {
            if i > 0 {
                out.push_str(", ");
            }
            write_item(item, out, &|n, out| item.values()[n].write(out));
        }
    }

    fn lerp(&self, other: &Self, t: f32) -> Option<Self> {
        self.combine(other, &|a, b| if a == b { Some(a.clone()) } else { a.lerp(b, t) })
    }

    fn add(&self, over: &Self) -> Option<Self> {
        self.combine(over, &T::add)
    }

    fn accumulate(&self, over: &Self) -> Option<Self> {
        self.combine(over, &T::accumulate)
    }
}

/// Una raya de la forma corta: `<ancho> || <estilo> || <color>`.
type Rule = (Option<Length>, Option<BorderStyle>, Option<Color>);

fn rule(p: &mut Parser, cx: &Ctx) -> Option<Rule> {
    fn part<T: GapValue>(slot: &mut Option<T>, p: &mut Parser, cx: &Ctx) -> bool {
        if slot.is_none() {
            *slot = p.attempt(|p| T::parse_one(p, cx));
            return slot.is_some();
        }
        false
    }
    let mut r: Rule = (None, None, None);
    let mut any = false;
    while part(&mut r.0, p, cx) || part(&mut r.1, p, cx) || part(&mut r.2, p, cx) {
        any = true;
    }
    any.then_some(r)
}

/// `column-rule`, `row-rule` y `rule`: una lista de rayas, repartida en las tres listas.
pub(crate) fn parse_rules(p: &mut Parser, cx: &Ctx) -> Option<(GapList<Length>, GapList<BorderStyle>, GapList<Color>)> {
    fn pick<T: GapValue>(list: &[GapItem<Rule>], get: impl Fn(&Rule) -> Option<T>) -> GapList<T> {
        let value = |r: &Rule| get(r).unwrap_or_else(|| T::INITIAL[0].values()[0].clone());
        let item = |i: &GapItem<Rule>| match i {
            GapItem::One(r) => GapItem::One(value(r)),
            GapItem::Repeat(n, r) => GapItem::Repeat(*n, r.iter().map(value).collect()),
            GapItem::Auto(r) => GapItem::Auto(r.iter().map(value).collect()),
        };
        GapList::new(list.iter().map(item).collect())
    }
    let v = items(p, cx, &rule)?;
    Some((pick(&v, |r| r.0), pick(&v, |r| r.1), pick(&v, |r| r.2.clone())))
}

/// La forma corta de tres listas, si tienen la misma forma. `join` junta las partes de una raya.
pub(crate) fn write_rules(
    w: &GapList<Length>,
    s: &GapList<BorderStyle>,
    c: &GapList<Color>,
    join: &dyn Fn(&Length, &BorderStyle, &Color) -> String,
) -> Option<String> {
    let (w, s, c) = (w.items(), s.items(), c.items());
    let same = w.len() == s.len() && w.len() == c.len() && w.iter().zip(s).zip(c).all(|((w, s), c)| w.shape() == s.shape() && w.shape() == c.shape());
    if !same {
        return None;
    }
    let mut out = String::new();
    for (i, item) in w.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        write_item(item, &mut out, &|n, out| out.push_str(&join(&item.values()[n], &s[i].values()[n], &c[i].values()[n])));
    }
    Some(out)
}

/// `*-rule-inset-*`: cuanto se mete hacia dentro cada extremo.
#[derive(Clone, PartialEq, Debug)]
pub enum RuleInset {
    Zero,
    Length(Rc<LengthPercentage>),
    /// `overlap-join`: en un cruce, hasta cubrir la raya que cruza.
    OverlapJoin,
}

impl RuleInset {
    fn new(v: LengthPercentage) -> Self {
        if v == LengthPercentage::Px(0.0) { Self::Zero } else { Self::Length(Rc::new(v)) }
    }

    /// Lo que mide; `None` con `overlap-join`.
    pub fn get(&self) -> Option<LengthPercentage> {
        match self {
            Self::Zero => Some(LengthPercentage::Px(0.0)),
            Self::Length(v) => Some((**v).clone()),
            Self::OverlapJoin => None,
        }
    }

    #[doc(hidden)] // interno de sillar-css
    pub fn map(&self, f: impl Fn(LengthPercentage) -> LengthPercentage) -> Self {
        self.get().map_or(Self::OverlapJoin, |v| Self::new(f(v)))
    }
}

impl CssValue for RuleInset {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("overlap-join") {
            return Some(Self::OverlapJoin);
        }
        LengthPercentage::parse(p, cx).map(Self::new)
    }

    fn write(&self, out: &mut String) {
        match self.get() {
            Some(v) => CssValue::write(&v, out),
            None => out.push_str("overlap-join"),
        }
    }

    fn lerp(&self, o: &Self, t: f32) -> Option<Self> {
        use LengthPercentage::{Percent, Px};
        // El 0 inicial frente a un porcentaje es `0%` (lo que esperan las pruebas de WPT).
        let (a, b) = match (self.get()?, o.get()?) {
            (Px(0.0), b @ Percent(_)) => (Percent(0.0), b),
            (a @ Percent(_), Px(0.0)) => (a, Percent(0.0)),
            ends => ends,
        };
        CssValue::lerp(&a, &b, t).map(Self::new)
    }

    fn add(&self, o: &Self) -> Option<Self> {
        CssValue::add(&self.get()?, &o.get()?).map(Self::new)
    }
}

/// Si el valor de `column-rule` o `row-rule` es una sola raya, sin listas.
pub(crate) fn is_single(p: &mut Parser, cx: &Ctx) -> bool {
    rule(p, cx).is_some() && p.at_end()
}

/// Las formas cortas que no son una sola raya. `ids` son las longhands, las de columnas primero.
pub(crate) fn parse_shorthand(sh: ShorthandId, p: &mut Parser, cx: &Ctx) -> Option<Vec<(LonghandId, PropertyValue)>> {
    use PropertyValue as V;
    use ShorthandId as S;
    let ids = sh.longhands();
    let rules = |p: &mut Parser| {
        let (w, s, c) = parse_rules(p, cx)?;
        Some([V::column_rule_width(w), V::column_rule_style(s), V::column_rule_color(c)])
    };
    // Las de los dos ejes leen una vez y asignan lo mismo a cada uno.
    let both = |values: Vec<PropertyValue>| ids.iter().zip(values.into_iter().cycle()).map(|(id, v)| (*id, retarget(v, *id))).collect();
    Some(match sh {
        S::ColumnRule | S::RowRule | S::Rule => both(rules(p)?.into()),
        S::RuleWidth | S::RuleStyle | S::RuleColor | S::RuleBreak | S::RuleVisibilityItems => {
            let v = parse_value(ids[0], p, cx)?;
            both(vec![v])
        }
        S::ColumnRuleInsetStart | S::ColumnRuleInsetEnd | S::RowRuleInsetStart | S::RowRuleInsetEnd | S::RuleInsetStart | S::RuleInsetEnd => {
            both(vec![V::column_rule_inset_cap_start(RuleInset::parse(p, cx)?)])
        }
        _ => {
            // `<inicio> <fin>?`, y en la de todo, `/` y lo mismo para los cruces.
            let pair = |p: &mut Parser| {
                let a = RuleInset::parse(p, cx)?;
                let b = p.attempt(|p| RuleInset::parse(p, cx)).unwrap_or_else(|| a.clone());
                Some([a, b])
            };
            let first = pair(p)?;
            let all = matches!(sh, S::ColumnRuleInset | S::RowRuleInset | S::RuleInset);
            let second = if all && p.delim('/') { pair(p)? } else { first.clone() };
            let values: Vec<PropertyValue> = first.into_iter().chain(second).take(if all { 4 } else { 2 }).map(V::column_rule_inset_cap_start).collect();
            both(values)
        }
    })
}

/// El mismo valor para otra longhand de su familia.
fn retarget(v: PropertyValue, id: LonghandId) -> PropertyValue {
    use LonghandId as L;
    use PropertyValue as V;
    match v {
        V::column_rule_width(x) | V::row_rule_width(x) if id == L::row_rule_width => V::row_rule_width(x),
        V::column_rule_style(x) | V::row_rule_style(x) if id == L::row_rule_style => V::row_rule_style(x),
        V::column_rule_color(x) | V::row_rule_color(x) if id == L::row_rule_color => V::row_rule_color(x),
        V::column_rule_break(x) if id == L::row_rule_break => V::row_rule_break(x),
        V::column_rule_visibility_items(x) if id == L::row_rule_visibility_items => V::row_rule_visibility_items(x),
        V::column_rule_inset_cap_start(x) => match id {
            L::column_rule_inset_cap_end => V::column_rule_inset_cap_end(x),
            L::column_rule_inset_junction_start => V::column_rule_inset_junction_start(x),
            L::column_rule_inset_junction_end => V::column_rule_inset_junction_end(x),
            L::row_rule_inset_cap_start => V::row_rule_inset_cap_start(x),
            L::row_rule_inset_cap_end => V::row_rule_inset_cap_end(x),
            L::row_rule_inset_junction_start => V::row_rule_inset_junction_start(x),
            L::row_rule_inset_junction_end => V::row_rule_inset_junction_end(x),
            _ => V::column_rule_inset_cap_start(x),
        },
        v => v,
    }
}

/// Si alguna de las tres listas de un eje tiene mas de un valor.
pub(crate) fn is_list(values: &[PropertyValue]) -> bool {
    use PropertyValue as V;
    values.iter().any(|v| match v {
        V::column_rule_width(l) | V::row_rule_width(l) => !matches!(l.items(), [GapItem::One(_)]),
        V::column_rule_style(l) | V::row_rule_style(l) => !matches!(l.items(), [GapItem::One(_)]),
        V::column_rule_color(l) | V::row_rule_color(l) => !matches!(l.items(), [GapItem::One(_)]),
        _ => false,
    })
}

/// La forma corta de un eje cuyas tres longhands son listas.
pub(crate) fn serialize_list(values: &[PropertyValue], computed: bool) -> Option<String> {
    use PropertyValue as V;
    let [V::column_rule_width(w) | V::row_rule_width(w), V::column_rule_style(s) | V::row_rule_style(s), V::column_rule_color(c) | V::row_rule_color(c)] =
        values
    else {
        return None;
    };
    // Como con una sola raya: lo inicial se calla (computado, solo el estilo).
    write_rules(w, s, c, &|w, s, c| {
        let mut parts = Vec::with_capacity(3);
        if computed || *w != Length(3.0) {
            parts.push(w.to_css());
        }
        if *s != BorderStyle::None {
            parts.push(s.to_css());
        }
        if computed || *c != Color::Current {
            parts.push(c.to_css());
        }
        if parts.is_empty() { w.to_css() } else { parts.join(" ") }
    })
}

/// La forma corta de dos valores `inicio fin`.
pub(crate) fn pair(a: &str, b: &str) -> String {
    if a == b { a.into() } else { format!("{a} {b}") }
}
