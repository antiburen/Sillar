//! Cadenas JS: unidades UTF-16 con almacenamiento Latin1 cuando es posible.
//! Invariante: una cadena `U16`, o un trozo de ella, contiene al menos una unidad mayor que 0xFF.

use crate::value::StrId;
use std::rc::Rc;

const INLINE: usize = 22;

/// Largo a partir del cual un trozo comparte la memoria de su cadena en vez de copiarse.
const SHARE_MIN: usize = 256;

#[derive(Clone)]
#[doc(hidden)] // interno de sillar-js
pub enum Str {
    Inline(u8, [u8; INLINE]),
    L1(Rc<[u8]>),
    /// Con la posicion de su ultima unidad mayor que 0xFF.
    U16(u32, Rc<[u16]>),
    /// Un trozo de otra cadena, sin copiarlo ([`Str::sub`]).
    Slice(Rc<Slice>),
    /// Concatenacion pendiente; solo existe dentro del heap.
    Rope(StrId, StrId, u32, bool),
}

/// Al menos [`SHARE_MIN`] unidades y la mitad de la cadena entera, de la que asi nunca se retiene
/// mas del doble de lo que se usa. Siempre apunta a la entera, nunca a otro trozo.
#[doc(hidden)] // interno de sillar-js
pub struct Slice {
    whole: Whole,
    start: u32,
    len: u32,
    /// Si la entera es ancha, una unidad mayor que 0xFF de dentro del trozo y la ultima de la
    /// entera (posiciones en ella): los trozos de este las heredan sin volver a buscar.
    wide: u32,
    last_wide: u32,
}

#[derive(Clone)]
enum Whole {
    L1(Rc<[u8]>),
    U16(Rc<[u16]>),
}

impl Slice {
    fn view(&self) -> View<'_> {
        let (a, b) = (self.start as usize, (self.start + self.len) as usize);
        match &self.whole {
            Whole::L1(x) => View::L1(&x[a..b]),
            Whole::U16(x) => View::U16(&x[a..b]),
        }
    }
}

/// La posicion de una unidad mayor que 0xFF, buscada desde los dos extremos a la vez: lo que
/// cuesta es la distancia a la mas cercana a uno de ellos.
fn find_wide(u: &[u16]) -> Option<usize> {
    let n = u.len();
    (0..n.div_ceil(2)).find_map(|i| if u[i] > 255 { Some(i) } else { (u[n - 1 - i] > 255).then(|| n - 1 - i) })
}

#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-js
pub enum View<'a> {
    L1(&'a [u8]),
    U16(&'a [u16]),
}

impl Str {
    pub const EMPTY: Str = Str::Inline(0, [0; INLINE]);

    pub fn from_l1(b: &[u8]) -> Str {
        if b.len() <= INLINE {
            let mut a = [0; INLINE];
            a[..b.len()].copy_from_slice(b);
            Str::Inline(b.len() as u8, a)
        } else {
            Str::L1(b.into())
        }
    }
    /// Concatenacion que cabe en la propia celda.
    pub fn join_inline(a: &Str, b: &Str) -> Option<Str> {
        let (View::L1(x), View::L1(y)) = (a.view(), b.view()) else { return None };
        let n = x.len() + y.len();
        if n > INLINE {
            return None;
        }
        let mut out = [0; INLINE];
        out[..x.len()].copy_from_slice(x);
        out[x.len()..n].copy_from_slice(y);
        Some(Str::Inline(n as u8, out))
    }
    /// `self` y el entero `n` seguidos (con `int_first`, primero el numero), si el resultado cabe
    /// en la celda y `self` es estrecha y no esta vacia; si no, `None`.
    #[inline]
    pub fn join_int(&self, n: i64, int_first: bool) -> Option<Str> {
        let View::L1(text) = self.view() else { return None };
        let digits = int_len(n);
        let len = text.len() + digits;
        if text.is_empty() || len > INLINE {
            return None;
        }
        let mut out = [0; INLINE];
        let (at_text, at_int) = if int_first { (digits, 0) } else { (0, text.len()) };
        out[at_text..at_text + text.len()].copy_from_slice(text);
        write_int(n, &mut out[at_int..at_int + digits]);
        Some(Str::Inline(len as u8, out))
    }
    /// Entero en decimal.
    pub fn from_int(n: i64) -> Str {
        let mut out = [0; INLINE];
        let mut i = INLINE;
        let mut x = n.unsigned_abs();
        loop {
            i -= 1;
            out[i] = b'0' + (x % 10) as u8;
            x /= 10;
            if x == 0 {
                break;
            }
        }
        if n < 0 {
            i -= 1;
            out[i] = b'-';
        }
        out.copy_within(i.., 0);
        let len = INLINE - i;
        out[len..].fill(0);
        Str::Inline(len as u8, out)
    }
    pub fn from_u16(u: &[u16]) -> Str {
        if let Some(last) = u.iter().rposition(|&c| c > 255) {
            return Str::U16(last as u32, u.into());
        }
        if u.len() <= INLINE {
            let mut a = [0; INLINE];
            for (d, s) in a.iter_mut().zip(u) {
                *d = *s as u8;
            }
            return Str::Inline(u.len() as u8, a);
        }
        Str::L1(u.iter().map(|&c| c as u8).collect())
    }
    pub fn from_utf8(s: &str) -> Str {
        if s.is_ascii() {
            return Str::from_l1(s.as_bytes());
        }
        let mut b = StrBuf::with_capacity(s.len());
        for c in s.chars() {
            b.push_char(c as u32);
        }
        b.finish()
    }
    pub fn len(&self) -> usize {
        match self {
            Str::Inline(n, _) => *n as usize,
            Str::L1(b) => b.len(),
            Str::U16(_, b) => b.len(),
            Str::Slice(s) => s.len as usize,
            Str::Rope(_, _, n, _) => *n as usize,
        }
    }
    #[inline]
    pub fn view(&self) -> View<'_> {
        match self {
            Str::Inline(n, b) => View::L1(&b[..(*n as usize).min(INLINE)]),
            Str::L1(b) => View::L1(b),
            Str::U16(_, b) => View::U16(b),
            Str::Slice(s) => s.view(),
            Str::Rope(..) => View::L1(&[]),
        }
    }
    #[inline]
    pub fn at(&self, i: usize) -> Option<u16> {
        self.view().at(i)
    }
    pub fn sub(&self, a: usize, b: usize) -> Str {
        if a == 0 && b == self.len() {
            return self.clone();
        }
        if b - a >= SHARE_MIN
            && let Some(s) = self.share(a, b)
        {
            return s;
        }
        match self.view() {
            View::L1(s) => Str::from_l1(&s[a..b]),
            View::U16(s) => Str::from_u16(&s[a..b]),
        }
    }
    /// El trozo `a..b` sobre la misma memoria; `None` si toca copiarlo.
    fn share(&self, a: usize, b: usize) -> Option<Str> {
        let (whole, from, wide, last_wide) = match self {
            Str::L1(x) => (Whole::L1(x.clone()), 0, 0, 0),
            Str::U16(last, x) => (Whole::U16(x.clone()), 0, *last, *last),
            Str::Slice(s) => (s.whole.clone(), s.start as usize, s.wide, s.last_wide),
            _ => return None,
        };
        let (a, b) = (from + a, from + b);
        let total = match &whole {
            Whole::L1(x) => x.len(),
            Whole::U16(x) => x.len(),
        };
        if (b - a) * 2 < total {
            return None;
        }
        // Un trozo de una ancha sin unidades anchas se copia estrecho.
        let wide = match &whole {
            Whole::L1(_) => 0,
            Whole::U16(x) => {
                let inside = |p: u32| (a..b).contains(&(p as usize));
                if inside(wide) {
                    wide
                } else if inside(last_wide) {
                    last_wide
                } else if (last_wide as usize) < a {
                    return None;
                } else {
                    (find_wide(&x[a..b])? + a) as u32
                }
            }
        };
        Some(Str::Slice(Rc::new(Slice { whole, start: a as u32, len: (b - a) as u32, wide, last_wide })))
    }
    /// La misma cadena con memoria propia: la de un trozo retiene la cadena entera.
    pub fn owned(self) -> Str {
        match &self {
            Str::Slice(s) => match s.view() {
                View::L1(x) => Str::from_l1(x),
                View::U16(x) => Str::from_u16(x),
            },
            _ => self,
        }
    }
    /// Si sus unidades son de 16 bits.
    pub fn is_wide(&self) -> bool {
        match self {
            Str::Rope(_, _, _, wide) => *wide,
            _ => matches!(self.view(), View::U16(_)),
        }
    }
    /// Lo que pide de memoria al crearse: un trozo, solo su ficha; la memoria es de la entera,
    /// que ya esta contada.
    pub fn new_bytes(&self) -> usize {
        match self {
            Str::Slice(_) => std::mem::size_of::<Slice>() + 16,
            _ => self.ext_bytes(),
        }
    }
    /// Bytes fuera de la celda del heap. Un trozo que dura cuenta lo suyo, como si fuera una
    /// copia: puede ser lo unico que retenga la entera.
    pub fn ext_bytes(&self) -> usize {
        match self {
            Str::L1(b) => b.len() + 16,
            Str::U16(_, b) => b.len() * 2 + 16,
            Str::Slice(s) => s.len as usize * if matches!(s.whole, Whole::U16(_)) { 2 } else { 1 } + 16,
            _ => 0,
        }
    }
    pub fn eq_ascii(&self, s: &str) -> bool {
        matches!(self.view(), View::L1(b) if b == s.as_bytes())
    }
    pub fn to_units(&self) -> Vec<u16> {
        self.view().to_units()
    }
}
impl std::fmt::Display for Str {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.view().to_utf8())
    }
}
impl PartialEq for Str {
    fn eq(&self, o: &Str) -> bool {
        self.view() == o.view()
    }
}

impl PartialEq for View<'_> {
    fn eq(&self, o: &Self) -> bool {
        match (self, o) {
            (View::L1(a), View::L1(b)) => a == b,
            (View::U16(a), View::U16(b)) => a == b,
            _ => false,
        }
    }
}

impl<'a> View<'a> {
    #[inline]
    pub fn len(self) -> usize {
        match self {
            View::L1(b) => b.len(),
            View::U16(b) => b.len(),
        }
    }
    #[inline]
    pub fn at(self, i: usize) -> Option<u16> {
        match self {
            View::L1(b) => b.get(i).map(|&c| c as u16),
            View::U16(b) => b.get(i).copied(),
        }
    }
    pub fn slice(self, a: usize, b: usize) -> View<'a> {
        match self {
            View::L1(s) => View::L1(&s[a..b]),
            View::U16(s) => View::U16(&s[a..b]),
        }
    }
    pub fn iter(self) -> impl Iterator<Item = u16> + 'a {
        (0..self.len()).map(move |i| self.at(i).unwrap_or(0))
    }
    /// Punto de codigo en `i` y unidades que ocupa (los surrogates sueltos valen por si mismos).
    pub fn code_point(self, i: usize) -> Option<(u32, usize)> {
        let a = self.at(i)? as u32;
        if (0xD800..0xDC00).contains(&a)
            && let Some(b) = self.at(i + 1)
            && (0xDC00..0xE000).contains(&b)
        {
            return Some((0x10000 + ((a - 0xD800) << 10) + (b as u32 - 0xDC00), 2));
        }
        Some((a, 1))
    }
    pub fn to_units(self) -> Vec<u16> {
        match self {
            View::L1(b) => b.iter().map(|&c| c as u16).collect(),
            View::U16(b) => b.to_vec(),
        }
    }
    pub fn to_utf8(self) -> String {
        match self {
            View::L1(b) => match std::str::from_utf8(b) {
                // En ASCII (lo comun) los bytes valen tal cual: una copia.
                Ok(s) if b.is_ascii() => s.to_owned(),
                _ => b.iter().map(|&c| c as char).collect(),
            },
            View::U16(b) => String::from_utf16_lossy(b),
        }
    }
    pub fn find(self, pat: View<'_>, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), pat.len());
        if m == 0 {
            return (from <= n).then_some(from);
        }
        if m > n || from > n - m {
            return None;
        }
        match (self, pat) {
            (View::L1(h), View::L1(p)) => find_in(h, p, from),
            (View::U16(h), View::U16(p)) => find_in(h, p, from),
            (View::U16(h), View::L1(p)) => {
                let p: Vec<u16> = p.iter().map(|&c| c as u16).collect();
                find_in(h, &p, from)
            }
            (View::L1(_), View::U16(_)) => None,
        }
    }
    pub fn rfind(self, pat: View<'_>, from: usize) -> Option<usize> {
        let (n, m) = (self.len(), pat.len());
        if m > n {
            return None;
        }
        (0..=from.min(n - m)).rev().find(|&i| self.matches_at(pat, i))
    }
    pub fn matches_at(self, pat: View<'_>, i: usize) -> bool {
        if i + pat.len() > self.len() {
            return false;
        }
        match (self, pat) {
            (View::L1(h), View::L1(p)) => &h[i..i + p.len()] == p,
            (View::U16(h), View::U16(p)) => &h[i..i + p.len()] == p,
            _ => (0..pat.len()).all(|k| self.at(i + k) == pat.at(k)),
        }
    }
    pub fn cmp(self, o: View<'_>) -> std::cmp::Ordering {
        match (self, o) {
            (View::L1(a), View::L1(b)) => a.cmp(b),
            (View::U16(a), View::U16(b)) => a.cmp(b),
            _ => self.iter().cmp(o.iter()),
        }
    }
}

/// Busqueda con tabla de saltos (Horspool) para patrones largos: evita el caso
/// cuadratico trivial en entradas normales.
fn find_in<T: Copy + PartialEq + Into<u32>>(h: &[T], p: &[T], from: usize) -> Option<usize> {
    let (n, m) = (h.len(), p.len());
    let first = p[0];
    if m < 8 || n - from < 64 {
        let mut i = from;
        while i + m <= n {
            let k = h[i..=n - m].iter().position(|&c| c == first)?;
            i += k;
            if h[i..i + m] == *p {
                return Some(i);
            }
            i += 1;
        }
        return None;
    }
    let mut skip = [m; 256];
    for (i, &c) in p[..m - 1].iter().enumerate() {
        skip[(c.into() & 255) as usize] = m - 1 - i;
    }
    let mut i = from;
    while i + m <= n {
        if h[i + m - 1] == p[m - 1] && h[i..i + m] == *p {
            return Some(i);
        }
        i += skip[(h[i + m - 1].into() & 255) as usize];
    }
    None
}

/// Las unidades del texto. El analisis se compila una vez para cada anchura: asi ningun
/// caracter paga por mirar cual es.
#[doc(hidden)] // interno de sillar-js
pub trait Unit: Copy + Into<u16> {
    fn view(s: &[Self]) -> View<'_>;
    fn text(s: &[Self]) -> Str;
}
impl Unit for u8 {
    fn view(s: &[u8]) -> View<'_> {
        View::L1(s)
    }
    fn text(s: &[u8]) -> Str {
        Str::from_l1(s)
    }
}
impl Unit for u16 {
    fn view(s: &[u16]) -> View<'_> {
        View::U16(s)
    }
    fn text(s: &[u16]) -> Str {
        Str::from_u16(s)
    }
}

/// Caracteres de `n` en decimal, con su signo.
fn int_len(n: i64) -> usize {
    n.unsigned_abs().checked_ilog10().map_or(1, |d| d as usize + 1) + usize::from(n < 0)
}

/// Escribe `n` en `out`, que mide [`int_len`].
#[inline]
fn write_int(n: i64, out: &mut [u8]) {
    let mut x = n.unsigned_abs();
    let digits = &mut out[usize::from(n < 0)..];
    for d in digits.iter_mut().rev() {
        *d = b'0' + (x % 10) as u8;
        x /= 10;
    }
    if n < 0 {
        out[0] = b'-';
    }
}

/// Constructor incremental de cadenas.
#[doc(hidden)] // interno de sillar-js
pub enum StrBuf {
    L1(Vec<u8>),
    U16(Vec<u16>),
}

impl StrBuf {
    pub fn new() -> StrBuf {
        StrBuf::L1(Vec::new())
    }
    pub fn with_capacity(n: usize) -> StrBuf {
        StrBuf::L1(Vec::with_capacity(n))
    }
    pub fn len(&self) -> usize {
        match self {
            StrBuf::L1(v) => v.len(),
            StrBuf::U16(v) => v.len(),
        }
    }
    fn widen(&mut self) -> &mut Vec<u16> {
        if let StrBuf::L1(v) = self {
            let mut w = Vec::with_capacity(v.capacity());
            w.extend(v.iter().map(|&c| c as u16));
            *self = StrBuf::U16(w);
        }
        match self {
            StrBuf::U16(v) => v,
            StrBuf::L1(_) => unreachable!(),
        }
    }
    #[inline]
    pub fn push(&mut self, u: u16) {
        match self {
            StrBuf::L1(v) if u < 256 => v.push(u as u8),
            StrBuf::U16(v) => v.push(u),
            _ => self.widen().push(u),
        }
    }
    pub fn push_char(&mut self, c: u32) {
        if c >= 0x10000 {
            self.push((0xD800 + ((c - 0x10000) >> 10)) as u16);
            self.push((0xDC00 + ((c - 0x10000) & 0x3FF)) as u16);
        } else {
            self.push(c as u16);
        }
    }
    pub fn push_ascii(&mut self, s: &str) {
        match self {
            StrBuf::L1(v) => v.extend_from_slice(s.as_bytes()),
            StrBuf::U16(v) => v.extend(s.bytes().map(|c| c as u16)),
        }
    }
    /// `s` entre comillas y con los escapes de JSON (`JSON.stringify`).
    pub fn push_quoted(&mut self, s: View<'_>) {
        self.push(34);
        let n = s.len();
        if let (StrBuf::L1(out), View::L1(b)) = (&mut *self, s)
            && !b.iter().any(|&c| c < 32 || c == 34 || c == 92)
        {
            out.extend_from_slice(b);
            out.push(34);
            return;
        }
        for i in 0..n {
            let c = s.at(i).unwrap_or(0);
            match c {
                34 => self.push_ascii("\\\""),
                92 => self.push_ascii("\\\\"),
                8 => self.push_ascii("\\b"),
                12 => self.push_ascii("\\f"),
                10 => self.push_ascii("\\n"),
                13 => self.push_ascii("\\r"),
                9 => self.push_ascii("\\t"),
                0..=31 => self.push_ascii(&format!("\\u{c:04x}")),
                0xD800..=0xDBFF if s.at(i + 1).is_some_and(|d| (0xDC00..0xE000).contains(&d)) => self.push(c),
                0xDC00..=0xDFFF if i > 0 && s.at(i - 1).is_some_and(|d| (0xD800..0xDC00).contains(&d)) => self.push(c),
                0xD800..=0xDFFF => self.push_ascii(&format!("\\u{c:04x}")),
                _ => self.push(c),
            }
        }
        self.push(34);
    }
    /// Un entero en decimal, sin crear antes su cadena.
    #[inline]
    pub fn push_int(&mut self, n: i64) {
        let mut out = [0; 20];
        let len = int_len(n);
        write_int(n, &mut out[..len]);
        match self {
            StrBuf::L1(v) => v.extend(out[..len].iter().copied()),
            StrBuf::U16(v) => v.extend(out[..len].iter().map(|&c| u16::from(c))),
        }
    }
    pub fn push_view(&mut self, s: View<'_>) {
        match (&mut *self, s) {
            (StrBuf::L1(v), View::L1(b)) => v.extend_from_slice(b),
            (StrBuf::U16(v), View::L1(b)) => v.extend(b.iter().map(|&c| c as u16)),
            (StrBuf::U16(v), View::U16(b)) => v.extend_from_slice(b),
            (StrBuf::L1(_), View::U16(b)) => self.widen().extend_from_slice(b),
        }
    }
    pub fn push_buf(&mut self, b: &StrBuf) {
        match b {
            StrBuf::L1(v) => self.push_view(View::L1(v)),
            StrBuf::U16(v) => self.push_view(View::U16(v)),
        }
    }
    pub fn push_str(&mut self, s: &Str) {
        self.push_view(s.view());
    }
    pub fn finish(self) -> Str {
        match self {
            StrBuf::L1(v) => Str::from_l1(&v),
            StrBuf::U16(v) => Str::from_u16(&v),
        }
    }
}

/// Espacio en blanco o fin de linea segun ECMAScript.
#[doc(hidden)] // interno de sillar-js
pub fn is_space(c: u16) -> bool {
    matches!(c, 9..=13 | 32 | 0xA0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}
#[doc(hidden)] // interno de sillar-js
pub fn is_newline(c: u16) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}
#[doc(hidden)] // interno de sillar-js
pub fn trim(s: &Str, start: bool, end: bool) -> Str {
    let v = s.view();
    let (mut a, mut b) = (0, v.len());
    while start && a < b && v.at(a).is_some_and(is_space) {
        a += 1;
    }
    while end && b > a && v.at(b - 1).is_some_and(is_space) {
        b -= 1;
    }
    s.sub(a, b)
}

impl Default for Str {
    fn default() -> Str {
        Str::EMPTY
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base(s: &Str) -> usize {
        match s.view() {
            View::L1(x) => x.as_ptr().addr(),
            View::U16(x) => x.as_ptr().addr(),
        }
    }

    /// Los enteros escritos sin crear su cadena dicen lo mismo que la biblioteca estandar, solos
    /// (`push_int`, en un texto estrecho y en uno ancho) y junto a otra cadena (`join_int`).
    #[test]
    fn un_entero_se_escribe_sin_cadena_intermedia() {
        let mut cases = vec![0, i64::MAX, i64::MIN];
        for p in 0..19 {
            let t = 10i64.pow(p);
            cases.extend([t - 1, t, t + 1, -t, 1 - t]);
        }
        let prefix = Str::from_l1(b"k");
        for n in cases {
            for wide in [false, true] {
                let mut b = StrBuf::new();
                if wide {
                    b.push(0x20AC);
                }
                b.push_int(n);
                let want = format!("{}{n}", if wide { "\u{20AC}" } else { "" });
                assert!(b.finish() == Str::from_utf8(&want), "{n}");
            }
            for int_first in [false, true] {
                let want = if int_first { format!("{n}k") } else { format!("k{n}") };
                let got = prefix.join_int(n, int_first);
                assert_eq!(got.map(|s| s.to_string()), (want.len() <= INLINE).then_some(want), "{n}");
            }
        }
        // Lo justo para la celda, una unidad de mas, y las cadenas que no toca.
        let long = Str::from_l1(&[b'a'; INLINE - 2]);
        assert_eq!(long.join_int(42, false).map(|s| s.len()), Some(INLINE));
        assert!(long.join_int(-42, false).is_none());
        assert!(Str::EMPTY.join_int(1, false).is_none() && Str::from_u16(&[0x20AC]).join_int(1, true).is_none());
    }

    /// Un trozo grande comparte la memoria de la entera (antes se copiaba) y un trozo de un trozo
    /// apunta a la entera; el que no llega a la mitad de ella se copia.
    #[test]
    fn un_trozo_grande_no_se_copia() {
        for (unit, root) in [(1, Str::from_l1(&[b'a'; 1000])), (2, Str::from_u16(&[0x20AC; 1000]))] {
            let a = root.sub(10, 1000);
            let b = a.sub(10, 900);
            let c = b.sub(5, 700);
            assert_eq!((base(&a), base(&b), base(&c)), (base(&root) + 10 * unit, base(&root) + 20 * unit, base(&root) + 25 * unit));
            assert!(matches!(c, Str::Slice(_)) && c.len() == 695 && c.ext_bytes() == 695 * unit + 16);
            assert!(!matches!(c.sub(0, 400), Str::Slice(_)) && !matches!(root.sub(0, 255), Str::Slice(_)));
            assert!(matches!(c.clone().owned(), Str::L1(_) | Str::U16(..)) && c.clone().owned() == c);
        }
    }

    /// Un trozo de una ancha sin unidades anchas es una cadena estrecha, igual a la de siempre.
    #[test]
    fn un_trozo_sin_unidades_anchas_se_copia_estrecho() {
        let mut u = vec![b'a' as u16; 2000];
        for at in [0, 700, 1999] {
            u[at] = 0x20AC;
        }
        let root = Str::from_u16(&u);
        let cases = [(1, 699, false), (701, 1999, false), (0, 1500, true), (500, 2000, true), (650, 1800, true), (100, 1998, true)];
        for (a, b, wide) in cases {
            let cut = root.sub(a, b);
            assert_eq!((cut.is_wide(), cut.len()), (wide, b - a), "{a}..{b}");
            assert!(cut == Str::from_u16(&u[a..b]), "{a}..{b}");
            // Y los trozos de ese trozo, igual.
            let inner = cut.sub(2, b - a - 300);
            assert!(inner == Str::from_u16(&u[a + 2..b - 300]), "{a}..{b}");
            assert_eq!(inner.is_wide(), u[a + 2..b - 300].iter().any(|&c| c > 255));
        }
        assert_eq!(find_wide(&u[1..699]), None);
        assert_eq!((find_wide(&u[1..701]), find_wide(&u[..3]), find_wide(&[])), (Some(699), Some(0), None));
    }
}
