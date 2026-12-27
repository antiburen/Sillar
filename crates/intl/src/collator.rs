//! Algoritmo de colacion de Unicode con los pesos de la raiz de CLDR para latin, griego, cirilico, puntuacion y
//! simbolos comunes. El resto de escrituras se ordena por punto de codigo, detras de las anteriores. Sin
//! contracciones ni mas adaptacion por idioma que la `ñ` como letra propia.

use crate::data;
use sillar_js_base::strings::{Str, View};
use sillar_unicode as unicode;
use std::cmp::Ordering;
use std::sync::OnceLock;

pub struct Collator {
    pub locale: String,
    pub usage: &'static str,
    pub sensitivity: &'static str,
    pub ignore_punctuation: bool,
    pub numeric: bool,
    pub case_first: &'static str,
    /// La `ñ` va detras de la `n` como letra distinta.
    pub enye: bool,
}

/// Elemento de colacion: primario, secundario, terciario y si es variable.
type Ce = (u32, u8, u8, bool);

struct Table {
    cps: &'static [u8],
    index: &'static [u8],
    pool: &'static [u8],
    n: usize,
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(read_table)
}

fn read_table() -> Table {
    let b = data::table("col").bytes();
    let n = data::word(b, 0) as usize;
    let a = 4 + n * 2;
    let c = a + n * 4;
    if b.len() < c {
        return Table { cps: &[], index: &[], pool: &[], n: 0 };
    }
    Table { cps: &b[4..a], index: &b[a..c], pool: &b[c..], n }
}

impl Table {
    fn push(&self, cp: u32, out: &mut Vec<Ce>) {
        if cp <= 0xFFFF {
            let at = |i: usize| u32::from(u16::from_le_bytes([self.cps[i * 2], self.cps[i * 2 + 1]]));
            let (mut lo, mut hi) = (0, self.n);
            // La tabla empieza por todo el ASCII, cada caracter en su posicion: sin buscarlo.
            let direct = (cp as usize) < self.n && at(cp as usize) == cp;
            while lo < hi {
                let mid = if direct { cp as usize } else { (lo + hi) / 2 };
                match at(mid).cmp(&cp) {
                    Ordering::Equal => {
                        let e = data::word(self.index, mid);
                        for i in 0..(e & 7) as usize {
                            let ce = data::word(self.pool, (e >> 3) as usize + i);
                            out.push((ce >> 16, (ce >> 8) as u8, (ce >> 1) as u8 & 0x1F, ce & 1 != 0));
                        }
                        return;
                    }
                    Ordering::Less => lo = mid + 1,
                    Ordering::Greater => hi = mid,
                }
            }
        }
        // Sin peso propio: por punto de codigo, detras de todo lo conocido.
        out.push((0x2_0000 + cp, 1, 2, false));
    }
}

/// Las unidades por debajo de esta (latin, griego y cirilico) tienen sus elementos hechos.
const READY: u16 = 0x530;

/// La unidad da sus elementos sin mirar a las que la rodean: esta entre las hechas y no es un combinante,
/// que la forma normal cambia de sitio. Lo que descompone empieza siempre por una letra base.
fn simple(u: u16) -> bool {
    u < READY && !matches!(u, 0x300..=0x36F | 0x483..=0x489)
}

fn digit(u: u16) -> bool {
    (0x30..=0x39).contains(&u)
}

/// Los elementos de cada unidad de las primeras, ya descompuesta.
struct Units {
    at: Vec<(u16, u8)>,
    ces: Vec<Ce>,
    /// El peso primario de las que dan exactamente uno; 0 en las demas.
    primary: Vec<u32>,
}

impl Units {
    fn of(&self, u: u16) -> &[Ce] {
        let (start, len) = self.at.get(usize::from(u)).copied().unwrap_or((0, 0));
        self.ces.get(usize::from(start)..usize::from(start) + usize::from(len)).unwrap_or(&[])
    }
}

/// Se hacen la primera vez que se compara: unos 25 KiB por proceso.
fn units() -> &'static Units {
    static UNITS: OnceLock<Units> = OnceLock::new();
    UNITS.get_or_init(|| {
        let t = table();
        let mut u = Units { at: Vec::with_capacity(usize::from(READY)), ces: Vec::new(), primary: Vec::with_capacity(usize::from(READY)) };
        for unit in 0..u32::from(READY) {
            let start = u.ces.len();
            // Con la misma clase de iterador en las tres llamadas, la forma normal se compila una sola vez.
            for cp in unicode::normalize(vec![unit].into_iter(), false, false) {
                t.push(cp, &mut u.ces);
            }
            u.at.push((start as u16, (u.ces.len() - start) as u8));
            let mut weights = u.ces[start..].iter().map(|c| c.0).filter(|p| *p != 0);
            let first = weights.next();
            u.primary.push(if weights.next().is_none() { first.unwrap_or(0) } else { 0 });
        }
        u
    })
}

/// Los elementos de un texto, de uno en uno y sin construir nada. Se para (`stopped`) ante lo que hay que
/// mirar con sus vecinos: eso solo lo sabe hacer [`Collator::elements`].
struct Walk<'a> {
    c: &'a Collator,
    units: &'static Units,
    s: View<'a>,
    at: usize,
    /// Lo que queda por dar de la ultima unidad.
    ready: &'static [Ce],
    /// Cifras de un numero que quedan por dar (`from..to`) y si falta decir cuantas son.
    digits: (usize, usize, bool),
    after_variable: bool,
    stopped: bool,
}

impl<'a> Walk<'a> {
    fn new(c: &'a Collator, units: &'static Units, s: View<'a>, at: usize) -> Self {
        Walk { c, units, s, at, ready: &[], digits: (0, 0, false), after_variable: false, stopped: false }
    }

    fn raw(&mut self) -> Option<Ce> {
        loop {
            if let Some((first, rest)) = self.ready.split_first() {
                self.ready = rest;
                return Some(*first);
            }
            let (from, to, count) = self.digits;
            if from < to {
                if count {
                    self.digits.2 = false;
                    return Some(((to - from) as u32, 0, 0, false));
                }
                self.digits.0 += 1;
                return Some((1 + u32::from(self.s.at(from)?) - 0x30, 0, 0, false));
            }
            let u = self.s.at(self.at)?;
            if !simple(u) {
                self.stopped = true;
                return None;
            }
            let units: &'static Units = self.units;
            if self.c.numeric && digit(u) {
                // Numero: peso del cero, cuantas cifras y las cifras.
                let mut end = self.at;
                while self.s.at(end).is_some_and(digit) {
                    end += 1;
                }
                let mut first = self.at;
                while first + 1 < end && self.s.at(first) == Some(0x30) {
                    first += 1;
                }
                self.at = end;
                self.digits = (first, end, true);
                return Some((units.of(0x30).first().map_or(1, |z| z.0), 1, 2, false));
            }
            self.at += 1;
            // `n`, `N` y sus formas con tilde.
            if self.c.enye && matches!(u, 0x4E | 0x6E | 0xD1 | 0xF1) {
                // Con un combinante detras, que la tilde quede pegada depende de cual sea.
                if self.s.at(self.at).is_some_and(|next| !simple(next)) {
                    self.stopped = true;
                    return None;
                }
                if u > 0x7F
                    && let Some(&(p, secondary, tertiary, _)) = units.of(u).first()
                {
                    return Some((p + 1, secondary, tertiary, false));
                }
            }
            self.ready = units.of(u);
        }
    }
}

impl Iterator for Walk<'_> {
    type Item = Ce;

    fn next(&mut self) -> Option<Ce> {
        loop {
            let ce = self.raw()?;
            if self.c.ignore_punctuation {
                // Variables desplazados: desaparecen junto con los ignorables que los siguen.
                if ce.3 {
                    self.after_variable = true;
                    continue;
                }
                if ce.0 == 0 && self.after_variable {
                    continue;
                }
                self.after_variable = false;
            }
            return Some(ce);
        }
    }
}

/// Unidades iguales al principio de los dos.
fn common(a: View, b: View) -> usize {
    match (a, b) {
        (View::L1(a), View::L1(b)) => a.iter().zip(b).take_while(|(x, y)| x == y).count(),
        _ => (0..a.len().min(b.len())).take_while(|&i| a.at(i) == b.at(i)).count(),
    }
}

fn code_points(v: View, mut i: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(v.len() - i.min(v.len()));
    while let Some((c, n)) = v.code_point(i) {
        out.push(c);
        i += n;
    }
    out
}

impl Collator {
    /// Los elementos del texto desde la unidad `from`.
    fn elements(&self, t: &Table, s: View, from: usize) -> Vec<Ce> {
        let mut cps = code_points(s, from);
        if cps.iter().any(|&c| c >= 0xC0) {
            cps = unicode::normalize(cps.into_iter(), false, false);
        }
        let mut out = Vec::with_capacity(cps.len() + 4);
        let mut i = 0;
        while i < cps.len() {
            let c = cps[i];
            if self.numeric && is_digit_cp(c) {
                let mut j = i;
                while j < cps.len() && is_digit_cp(cps[j]) {
                    j += 1;
                }
                let mut k = i;
                while k + 1 < j && cps[k] == 0x30 {
                    k += 1;
                }
                // Numero: peso del cero, cuantas cifras y las cifras.
                let mut zero = Vec::new();
                t.push(0x30, &mut zero);
                let lead = zero.first().map_or(1, |z| z.0);
                out.push((lead, 1, 2, false));
                out.push(((j - k) as u32, 0, 0, false));
                for &d in &cps[k..j] {
                    out.push((1 + d - 0x30, 0, 0, false));
                }
                i = j;
                continue;
            }
            if self.enye && matches!(c, 0x6E | 0x4E) {
                // La tilde puede venir detras de marcas de clase menor (el punto de debajo): como ICU, se toma
                // saltandolas.
                let mut j = i + 1;
                while cps.get(j).is_some_and(|&m| below_tilde(m)) {
                    j += 1;
                }
                if cps.get(j) == Some(&0x303) {
                    cps[i + 1..=j].rotate_right(1);
                }
            }
            if self.enye && matches!(c, 0x6E | 0x4E) && cps.get(i + 1) == Some(&0x303) {
                let mut base = Vec::new();
                t.push(c, &mut base);
                if let Some(&(p, s, ter, _)) = base.first() {
                    out.push((p + 1, s, ter, false));
                }
                i += 2;
                continue;
            }
            t.push(c, &mut out);
            i += 1;
        }
        if self.ignore_punctuation {
            // Variables desplazados: desaparecen junto con los ignorables que los siguen.
            let mut after = false;
            out.retain(|ce| {
                if ce.3 {
                    after = true;
                    false
                } else if ce.0 == 0 && after {
                    false
                } else {
                    after = false;
                    true
                }
            });
        }
        out
    }

    /// El peso primario de la unidad en `at`, si es uno solo y no depende de lo que la rodea.
    fn lone_primary(&self, units: &Units, s: View, at: usize) -> Option<u32> {
        let u = s.at(at)?;
        let p = *units.primary.get(usize::from(u))?;
        if p == 0 || !simple(u) || self.numeric && digit(u) {
            return None;
        }
        if self.enye && matches!(u, 0x4E | 0x6E | 0xD1 | 0xF1) {
            return s.at(at + 1).is_none_or(simple).then(|| p + u32::from(u > 0x7F));
        }
        Some(p)
    }

    /// Se puede comparar desde `at`: lo de delante da los mismos elementos venga lo que venga detras.
    fn splits(&self, s: View, at: usize) -> bool {
        s.at(at).is_none_or(simple) && !(self.numeric && at > 0 && s.at(at - 1).is_some_and(digit) && s.at(at).is_some_and(digit))
    }

    pub fn compare(&self, a: &Str, b: &Str) -> Ordering {
        let (x, y) = (a.view(), b.view());
        let mut from = common(x, y);
        if from == x.len() && from == y.len() {
            return Ordering::Equal;
        }
        // Lo comun del principio pesa lo mismo en los dos: se salta, hasta donde no dependa de lo que sigue.
        if self.ignore_punctuation {
            from = 0;
        }
        while from > 0 && !(self.splits(x, from) && self.splits(y, from)) {
            from -= 1;
        }
        let units = units();
        // Mientras cada unidad de uno y otro da un solo peso primario, van a la par.
        let mut level = from;
        if !self.ignore_punctuation {
            while let (Some(p), Some(q)) = (self.lone_primary(units, x, level), self.lone_primary(units, y, level)) {
                if p != q {
                    return p.cmp(&q);
                }
                level += 1;
            }
        }
        // La primera diferencia de peso primario suele decidir, y aparece sin recorrer el resto.
        let (mut i, mut j) = (Walk::new(self, units, x, level), Walk::new(self, units, y, level));
        loop {
            let (p, q) = (i.find(|c| c.0 != 0), j.find(|c| c.0 != 0));
            if i.stopped || j.stopped {
                break;
            }
            match (p, q) {
                // Iguales en lo primario: si cuentan mas niveles, se miran con los elementos enteros.
                (None, None) if self.sensitivity == "base" => return Ordering::Equal,
                (None, None) => break,
                (p, q) => {
                    let o = p.map(|c| c.0).cmp(&q.map(|c| c.0));
                    if o != Ordering::Equal {
                        return o;
                    }
                }
            }
        }
        let t = table();
        let (x, y) = (self.elements(t, x, from), self.elements(t, y, from));
        x.iter().map(|c| c.0).filter(|v| *v != 0).cmp(y.iter().map(|c| c.0).filter(|v| *v != 0)).then_with(|| self.beyond_primary(&x, &y))
    }

    /// Los niveles que deciden entre dos textos de igual peso primario.
    fn beyond_primary(&self, a: &[Ce], b: &[Ce]) -> Ordering {
        if self.sensitivity == "base" {
            return Ordering::Equal;
        }
        let level = |f: &dyn Fn(Ce) -> u32| a.iter().map(|&c| f(c)).filter(|v| *v != 0).cmp(b.iter().map(|&c| f(c)).filter(|v| *v != 0));
        let upper_first = self.case_first == "upper";
        let case = move |c: Ce| match (c.2, upper_first) {
            _ if c.0 == 0 => 0,
            (0, _) => 0,
            (8..=12, true) => 1,
            (_, true) => 2,
            (8..=12, false) => 2,
            _ => 1,
        };
        if self.sensitivity == "case" {
            return level(&case);
        }
        let o = level(&|c| u32::from(c.1));
        if o != Ordering::Equal || self.sensitivity == "accent" {
            return o;
        }
        let o = level(&case);
        if o != Ordering::Equal {
            return o;
        }
        level(&|c| u32::from(c.2))
    }
}

/// Una marca de clase de combinacion menor que la de la tilde: la forma normal la pone delante.
fn below_tilde(m: u32) -> bool {
    m >= 0x300 && m != 0x303 && unicode::normalize(vec![0x303, m].into_iter(), false, false).first() == Some(&m)
}

fn is_digit_cp(c: u32) -> bool {
    (0x30..=0x39).contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Comparar con los textos enteros convertidos en elementos, sin atajos: la referencia.
    fn whole(c: &Collator, a: &Str, b: &Str) -> Ordering {
        let t = table();
        let (x, y) = (c.elements(t, a.view(), 0), c.elements(t, b.view(), 0));
        let primary = x.iter().map(|c| c.0).filter(|v| *v != 0).cmp(y.iter().map(|c| c.0).filter(|v| *v != 0));
        primary.then_with(|| c.beyond_primary(&x, &y))
    }

    /// Lo que se da por hecho de las unidades sencillas: ningun combinante anterior las atraviesa ni se cuela
    /// entre ellas y lo que las precede.
    #[test]
    fn simple_units_start_with_a_base_letter() {
        for u in (0..READY).filter(|&u| simple(u)) {
            let alone = unicode::normalize(std::iter::once(u32::from(u)), false, false);
            // U+0345 tiene la clase mas alta: detras de el, cualquier combinante pasaria delante.
            let after = unicode::normalize([0x345, u32::from(u)].into_iter(), false, false);
            assert_eq!(after[0], 0x345, "{u:#x}");
            assert_eq!(after[1..], alone[..], "{u:#x}");
        }
    }

    /// Textos al azar, en todas las variantes: el resultado es el de la referencia.
    #[test]
    fn shortcuts_give_what_whole_elements_give() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        println!("semilla {seed:#x}");
        let mut rnd = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        // Cifras y ceros, puntuacion, ignorables, la tilde suelta y compuesta, combinantes de varias clases,
        // griego, cirilico, otras escrituras y sustitutos (sueltos tambien).
        let alphabet: &[u16] = &[
            0, 9, 0x20, 0x21, 0x27, 0x2D, 0x2E, 0x5F, 0x30, 0x31, 0x32, 0x39, 0x41, 0x61, 0x45, 0x65, 0x4E, 0x6E, 0x6F, 0x7A, 0x7F, 0xA0, 0xAD, 0xA8, 0xB2,
            0xBD, 0xC0, 0xE0, 0xE1, 0xC9, 0xE9, 0xD1, 0xF1, 0xDF, 0xE6, 0xF8, 0x131, 0x152, 0x1C4, 0x1F9, 0x2B0, 0x2C6, 0x2FF, 0x37E, 0x386, 0x3AC, 0x3B1,
            0x391, 0x439, 0x451, 0x430, 0x52F, 0x300, 0x301, 0x303, 0x308, 0x323, 0x345, 0x483, 0x530, 0x5B0, 0x1FB3, 0x2010, 0x2019, 0x212A, 0x212B, 0x3042,
            0x4E00, 0xD83D, 0xDE00, 0xFB01, 0xFF21,
        ];
        // La mitad de las veces sin lo que obliga a ir por el camino largo.
        let plain: Vec<u16> = alphabet.iter().copied().filter(|&u| simple(u)).collect();
        let mut pairs = 0;
        while pairs < 60_000 {
            let c = Collator {
                locale: String::new(),
                usage: "sort",
                sensitivity: ["base", "accent", "case", "variant"][rnd(4)],
                ignore_punctuation: rnd(3) == 0,
                numeric: rnd(3) == 0,
                case_first: ["upper", "lower", "false"][rnd(3)],
                enye: rnd(2) == 0,
            };
            for _ in 0..200 {
                let from = if rnd(2) == 0 { &plain[..] } else { alphabet };
                let mut word = |most: usize| -> Vec<u16> {
                    let n = rnd(most);
                    (0..n).map(|_| from[rnd(from.len())]).collect()
                };
                let prefix = word(6);
                let (mut a, mut b) = (prefix.clone(), prefix);
                a.extend(word(5));
                b.extend(word(5));
                let (a, b) = (Str::from_u16(&a), Str::from_u16(&b));
                for (x, y) in [(&a, &b), (&b, &a), (&a, &a)] {
                    assert_eq!(
                        c.compare(x, y),
                        whole(&c, x, y),
                        "{:?} {:?} {} ip={} num={} cf={} enye={}",
                        x.to_units(),
                        y.to_units(),
                        c.sensitivity,
                        c.ignore_punctuation,
                        c.numeric,
                        c.case_first,
                        c.enye
                    );
                }
                // Canonicamente equivalentes: iguales, se escriban como se escriban.
                let decomposed = unicode::normalize(code_points(a.view(), 0).into_iter(), false, false);
                let mut units = Vec::new();
                for cp in decomposed {
                    match char::from_u32(cp) {
                        Some(ch) => units.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
                        None => units.push(cp as u16),
                    }
                }
                assert_eq!(c.compare(&a, &Str::from_u16(&units)), Ordering::Equal, "{:?} {units:?}", a.to_units());
                pairs += 1;
            }
        }
    }
}
