//! Motor de expresiones regulares propio: compila a un programa y lo ejecuta
//! por backtracking con pila explicita y presupuesto de pasos.

use crate::regexp_strings::{Class, MAX_STRING_UNITS, Strings, Trie, Value, changed_by_fold, fold_set};
use crate::strings::View;
use std::collections::{HashMap, HashSet};

/// Pasos maximos por busqueda: corta los patrones catastroficos.
#[doc(hidden)] // interno de sillar-js
pub const STEP_LIMIT: u64 = 12_000_000;
/// Los que se suman por cada unidad del texto cuando quien busca puede cortar la busqueda: lo que
/// cuesta un patron lineal crece con el.
const STEPS_PER_UNIT: u64 = 16;
/// Pasos entre dos preguntas de si hay que dejarlo (un par de milisegundos).
const POLL_STEPS: u64 = 1 << 16;
/// Entradas maximas en la pila de retroceso: 64 MiB, a 16 bytes cada una. Algo menos que una
/// potencia de dos para que el vector no llegue a doblarse otra vez.
const STACK_LIMIT: usize = (1 << 22) - 1024;
/// Entradas que la pila conserva de una busqueda a otra.
const KEPT_STACK: usize = 1 << 16;
/// Anidamiento maximo de grupos y clases.
const MAX_DEPTH: u32 = 256;
/// Tamano maximo del patron en unidades.
const MAX_PATTERN: usize = 1 << 20;
const INF: u32 = u32::MAX;

type Set = Vec<(u32, u32)>;

#[derive(Debug)]
enum Node {
    Empty,
    Char(u32),
    Any,
    Class(u32, bool),
    /// Clase `v` con cadenas: su numero en `classes`.
    Strings(u32),
    Seq(Vec<Node>),
    Alt(Vec<Node>),
    Group(Box<Node>, Option<u32>),
    /// `(?ims-ims:...)`: banderas que se ponen y que se quitan dentro.
    Modify(u8, u8, Box<Node>),
    BackRef(u32),
    NamedRef(Vec<u16>),
    Start,
    End,
    WordB(bool),
    Look(bool, bool, Box<Node>),
    /// cuerpo, min, max, voraz, primer grupo, ultimo grupo (exclusivo)
    Repeat(Box<Node>, u32, u32, bool, u32, u32),
}

#[derive(Clone, Copy, Debug)]
enum I {
    Char(u32, bool),
    CharFold(u32, bool),
    /// (hacia atras, `s`)
    Any(bool, bool),
    Class(u32, bool, bool),
    /// La coincidencia mas larga de `tries`, y las demas si hay que volver: (arbol, `i`).
    Strings(u32, bool),
    /// `^` y `$`, con `m`.
    Start(bool),
    End(bool),
    /// (negada, `i`)
    WordB(bool, bool),
    Save(u32),
    /// Prueba primero el primer destino.
    Split(u32, u32),
    Jmp(u32),
    /// (grupo, hacia atras, `i`)
    BackRef(u32, bool, bool),
    /// negado, fin
    Look(bool, u32),
    LookEnd,
    SetReg(u32, u32),
    Mark(u32),
    /// contador, min, max; seguido de Split(cuerpo, salida) o Split(salida, cuerpo)
    RepCheck(u32, u32, u32),
    /// contador, marca, min
    RepInc(u32, u32, u32),
    /// Falla si la iteracion no consumio nada.
    EmptyCheck(u32),
    ClearCaps(u32, u32),
    /// Repeticion voraz del caracter de la instruccion siguiente: (min, max).
    Run(u32, u32),
    /// Repeticion voraz sin retroceso dentro de cada iteracion: su numero en `dets`.
    Det(u32),
    Match,
}

/// Cuerpo de una repeticion que no se puede seguir de dos formas: alternativas que son caracteres
/// seguidos, sin capturas, y que no empiezan por el mismo. Basta con recordar donde acaba cada
/// iteracion, y las que miden igual ocupan una sola entrada de la pila. Todo el cuerpo puede ser un
/// grupo que captura: se queda con la ultima iteracion.
#[derive(Debug)]
struct Det {
    /// Las instrucciones de un caracter de cada alternativa.
    alts: Vec<Vec<I>>,
    min: u32,
    max: u32,
    greedy: bool,
    /// El grupo que rodea al cuerpo.
    cap: Option<u32>,
}

#[derive(Clone, Copy, Default, Debug)]
#[doc(hidden)] // interno de sillar-js
pub struct Flags {
    pub indices: bool,
    pub global: bool,
    pub icase: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sets: bool,
    pub sticky: bool,
}

#[derive(Debug)]
#[doc(hidden)] // interno de sillar-js
pub struct Regex {
    prog: Vec<I>,
    dets: Vec<Det>,
    sets: Vec<Set>,
    tries: Vec<Trie>,
    pub ncaps: u32,
    pub names: Vec<(Vec<u16>, u32)>,
    pub flags: Flags,
    nregs: u32,
    /// Unidades Latin1 por las que puede empezar una coincidencia; las demas se prueban siempre.
    first: Option<Bits>,
    /// Solo puede coincidir al principio de la cadena.
    anchored: bool,
    /// Si empieza por una repeticion voraz sin tope de un caracter (`\w+@`, `\s+$`) y nada de lo que
    /// sigue depende de donde empezo, la instruccion de ese caracter: ver [`Regex::skip_run`].
    lead: Option<u32>,
    /// Caracteres Latin1 de cada conjunto, ya con la equivalencia de mayusculas.
    bits: Vec<Bits>,
    /// Los conjuntos que se comparan sin distinguir mayusculas.
    folds: Vec<bool>,
}

/// Conjunto de unidades Latin1.
#[derive(Clone, Copy, Debug, Default)]
struct Bits([u64; 4]);
impl Bits {
    const ALL: Bits = Bits([u64::MAX; 4]);
    #[inline(always)]
    fn has(&self, c: u8) -> bool {
        self.0[c as usize / 64] >> (c % 64) & 1 != 0
    }
    fn of(f: impl Fn(u32) -> bool) -> Bits {
        let mut b = Bits::default();
        for c in (0..256u32).filter(|&c| f(c)) {
            b.0[c as usize / 64] |= 1 << (c % 64);
        }
        b
    }
    fn join(&mut self, o: Bits) {
        for (a, b) in self.0.iter_mut().zip(o.0) {
            *a |= b;
        }
    }
}

/// Caracteres por alternativa y alternativas como mucho en una [`Det`].
const MAX_DET_ATOMS: usize = 16;

const MOD_I: u8 = 1;
const MOD_M: u8 = 2;
const MOD_S: u8 = 4;

/// Las banderas dentro de `(?add-remove:...)`.
fn modified(mut fl: Flags, add: u8, remove: u8) -> Flags {
    for (bit, flag) in [(MOD_I, &mut fl.icase), (MOD_M, &mut fl.multiline), (MOD_S, &mut fl.dot_all)] {
        *flag = (*flag || add & bit != 0) && remove & bit == 0;
    }
    fl
}

/// Los caracteres de `n` si es uno solo y siempre uno.
fn atom_set(n: &Node, fl: Flags, sets: &[Set]) -> Option<Set> {
    Some(match n {
        &Node::Char(c) => vec![(c, c)],
        Node::Any if fl.dot_all => complement(&Set::new()),
        Node::Any => complement(&vec![(10, 10), (13, 13), (0x2028, 0x2029)]),
        &Node::Class(i, neg) if neg => complement(&sets[i as usize]),
        &Node::Class(i, _) => sets[i as usize].clone(),
        Node::Group(b, None) => atom_set(b, fl, sets)?,
        _ => return None,
    })
}

/// Una alternativa entre caracteres sueltos, como `(?:a|b)` o `(?:.|\n)`, es una clase: casa lo
/// mismo y no deja retroceso. Con `i` no se toca.
fn merge_classes(n: &mut Node, fl: Flags, sets: &mut Vec<Set>) {
    match n {
        Node::Seq(v) => v.iter_mut().for_each(|x| merge_classes(x, fl, sets)),
        Node::Alt(v) => {
            v.iter_mut().for_each(|x| merge_classes(x, fl, sets));
            if fl.icase {
                return;
            }
            if let Some(all) = v.iter().map(|x| atom_set(x, fl, sets)).collect::<Option<Vec<Set>>>() {
                sets.push(norm(all.concat()));
                *n = Node::Class(sets.len() as u32 - 1, false);
            }
        }
        Node::Group(b, _) | Node::Look(_, _, b) | Node::Repeat(b, ..) => merge_classes(b, fl, sets),
        &mut Node::Modify(add, remove, ref mut b) => merge_classes(b, modified(fl, add, remove), sets),
        _ => {}
    }
}

/// `n` sin los grupos que no capturan que lo envuelven.
fn ungrouped(n: &Node) -> &Node {
    match n {
        Node::Group(b, None) => ungrouped(b),
        other => other,
    }
}

/// Anade a `out` los caracteres sueltos de `n` en orden; false si tiene otra cosa.
fn sequence_of<'n>(n: &'n Node, out: &mut Vec<&'n Node>) -> bool {
    match n {
        Node::Char(_) | Node::Any | Node::Class(..) => {
            out.push(n);
            out.len() <= MAX_DET_ATOMS
        }
        Node::Seq(v) => v.iter().all(|x| sequence_of(x, out)),
        Node::Group(b, None) => sequence_of(b, out),
        _ => false,
    }
}

/// Las alternativas de `body`, si con ellas vale una [`Det`].
fn deterministic<'n>(body: &'n Node, fl: Flags, sets: &[Set]) -> Option<Vec<Vec<&'n Node>>> {
    let alternatives = match body {
        Node::Group(b, None) => return deterministic(b, fl, sets),
        Node::Alt(v) => v.as_slice(),
        one => std::slice::from_ref(one),
    };
    // Con `i` no se sabe por que caracteres empieza cada una; con una sola no hace falta.
    if alternatives.len() > MAX_DET_ATOMS || (fl.icase && alternatives.len() > 1) {
        return None;
    }
    let mut seen = Set::new();
    let mut out = Vec::with_capacity(alternatives.len());
    for alternative in alternatives {
        let mut atoms = Vec::new();
        if !sequence_of(alternative, &mut atoms) {
            return None;
        }
        let first = atom_set(atoms.first()?, fl, sets)?;
        if !intersect(&seen, &first).is_empty() {
            return None;
        }
        seen.extend(first);
        seen = norm(seen);
        out.push(atoms);
    }
    Some(out)
}

/// Anade a `out` los comienzos posibles de `n`; true si puede no consumir nada.
fn starts(n: &Node, fl: Flags, sets: &[Bits], out: &mut Bits) -> bool {
    match n {
        Node::Empty | Node::Start | Node::End | Node::WordB(_) | Node::Look(..) => true,
        Node::Strings(_) => {
            out.join(Bits::ALL);
            true
        }
        &Node::Char(c) => {
            out.join(Bits::of(|x| x == c || fl.icase && canon(x, fl.unicode) == canon(c, fl.unicode)));
            false
        }
        Node::Any => {
            out.join(Bits::ALL);
            false
        }
        &Node::Modify(add, remove, ref b) => starts(b, modified(fl, add, remove), sets, out),
        &Node::Class(i, neg) => {
            let b = sets[i as usize];
            out.join(Bits(b.0.map(|w| if neg { !w } else { w })));
            false
        }
        Node::Seq(v) => v.iter().all(|x| starts(x, fl, sets, out)),
        Node::Alt(v) => v.iter().fold(false, |e, x| starts(x, fl, sets, out) | e),
        Node::Group(b, _) => starts(b, fl, sets, out),
        Node::Repeat(b, min, ..) => starts(b, fl, sets, out) | (*min == 0),
        Node::BackRef(_) | Node::NamedRef(_) => {
            out.join(Bits::ALL);
            true
        }
    }
}

/// Caracteres equivalentes a otros sin distinguir mayusculas a los que no se llega desde ellos con
/// las conversiones de mayusculas y minusculas (`ſ` y `s`, el signo kelvin y `k`, `µ` y `μ`).
const ODD_FOLDS: [u32; 61] = [
    0xB5, 0x17F, 0x1C5, 0x1C8, 0x1CB, 0x1F2, 0x345, 0x3C2, 0x3D0, 0x3D1, 0x3D5, 0x3D6, 0x3F0, 0x3F1, 0x3F4, 0x3F5, 0x1C80, 0x1C81, 0x1C82, 0x1C83, 0x1C84,
    0x1C85, 0x1C86, 0x1C87, 0x1C88, 0x1E9B, 0x1E9E, 0x1F88, 0x1F89, 0x1F8A, 0x1F8B, 0x1F8C, 0x1F8D, 0x1F8E, 0x1F8F, 0x1F98, 0x1F99, 0x1F9A, 0x1F9B, 0x1F9C,
    0x1F9D, 0x1F9E, 0x1F9F, 0x1FA8, 0x1FA9, 0x1FAA, 0x1FAB, 0x1FAC, 0x1FAD, 0x1FAE, 0x1FAF, 0x1FBC, 0x1FBE, 0x1FCC, 0x1FD3, 0x1FE3, 0x1FFC, 0x2126, 0x212A,
    0x212B, 0xFB05,
];

/// Anade a `s` lo que hace falta para que [`in_set`] encuentre las equivalencias de [`ODD_FOLDS`].
fn close_odd_folds(s: &mut Set, unicode: bool) {
    let extra: Vec<(u32, u32)> = ODD_FOLDS.iter().filter(|&&x| contains(s, x)).map(|&x| canon(x, unicode)).map(|k| (k, k)).collect();
    if !extra.is_empty() {
        s.extend(extra);
        *s = norm(std::mem::take(s));
    }
}

/// `c` pertenece al conjunto `s`, con equivalencia de mayusculas si procede.
fn in_set(s: &Set, c: u32, fl: Flags) -> bool {
    if contains(s, c) {
        return true;
    }
    if !fl.icase {
        return false;
    }
    let u = fl.unicode;
    let k = canon(c, u);
    [k, lower(c), upper(c), lower(k), upper(k)].into_iter().any(|x| canon(x, u) == k && contains(s, x))
}

/// Memoria de trabajo que se conserva entre busquedas.
#[derive(Default)]
#[doc(hidden)] // interno de sillar-js
pub struct Scratch {
    /// Capturas de la ultima coincidencia: pares inicio/fin (`NONE` si no participan).
    pub caps: Vec<usize>,
    regs: Vec<usize>,
    stack: Vec<Bt>,
}

/// Por que una busqueda se queda sin respuesta.
#[doc(hidden)] // interno de sillar-js
#[derive(Debug, PartialEq, Eq)]
pub enum Halt {
    /// Agoto los pasos o la pila de retroceso.
    Limit,
    /// Lo pidio quien buscaba.
    Stopped,
}

struct P<'a> {
    s: &'a [u16],
    i: usize,
    u: bool,
    v: bool,
    /// Sin distinguir mayusculas en el punto que se lee.
    icase: bool,
    named: bool,
    ngroups: u32,
    caps: u32,
    names: Vec<(Vec<u16>, u32)>,
    /// Nombres de grupo que ya pueden participar junto a lo que se lee.
    seen: HashSet<Vec<u16>>,
    sets: Vec<Set>,
    /// Las clases con cadenas y lo que llevan gastado de [`MAX_STRING_UNITS`].
    classes: Vec<Class>,
    string_units: usize,
    depth: u32,
}

/// Une dos conjuntos de nombres; false si alguno se repite.
fn merge(into: &mut HashSet<Vec<u16>>, mut from: HashSet<Vec<u16>>) -> bool {
    if from.len() > into.len() {
        std::mem::swap(into, &mut from);
    }
    from.into_iter().all(|n| into.insert(n))
}

type R<T> = Result<T, String>;

fn e<T>(m: &str) -> R<T> {
    Err(m.into())
}

fn norm(mut s: Set) -> Set {
    s.sort_unstable();
    let mut out: Set = Vec::with_capacity(s.len());
    for (a, b) in s {
        match out.last_mut() {
            Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}
fn complement(s: &Set) -> Set {
    let mut out = Vec::new();
    let mut next = 0u32;
    for &(a, b) in s {
        if a > next {
            out.push((next, a - 1));
        }
        next = b + 1;
    }
    if next <= 0x10FFFF {
        out.push((next, 0x10FFFF));
    }
    out
}
fn intersect(a: &Set, b: &Set) -> Set {
    let mut u = complement(a);
    u.extend(complement(b));
    complement(&norm(u))
}
fn contains(s: &Set, c: u32) -> bool {
    let i = s.partition_point(|r| r.1 < c);
    i < s.len() && s[i].0 <= c
}
fn digits() -> Set {
    vec![(48, 57)]
}
fn word() -> Set {
    vec![(48, 57), (65, 90), (95, 95), (97, 122)]
}
fn space() -> Set {
    vec![
        (9, 13),
        (32, 32),
        (0xA0, 0xA0),
        (0x1680, 0x1680),
        (0x2000, 0x200A),
        (0x2028, 0x2029),
        (0x202F, 0x202F),
        (0x205F, 0x205F),
        (0x3000, 0x3000),
        (0xFEFF, 0xFEFF),
    ]
}
fn is_word(c: u32) -> bool {
    c < 128 && ((c as u8).is_ascii_alphanumeric() || c == 95)
}
fn is_nl(c: u32) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}
fn single(mut it: impl Iterator<Item = char>, c: u32) -> u32 {
    match (it.next(), it.next()) {
        (Some(x), None) => x as u32,
        _ => c,
    }
}
fn upper(c: u32) -> u32 {
    char::from_u32(c).map_or(c, |ch| single(ch.to_uppercase(), c))
}
fn lower(c: u32) -> u32 {
    char::from_u32(c).map_or(c, |ch| single(ch.to_lowercase(), c))
}
pub(crate) fn canon(c: u32, unicode: bool) -> u32 {
    if c < 128 {
        return if unicode { (c as u8).to_ascii_lowercase() as u32 } else { (c as u8).to_ascii_uppercase() as u32 };
    }
    let u = upper(c);
    if unicode {
        // Equivalencias simples que no salen de las conversiones de mayusculas.
        match c {
            // La i sin punto no es equivalente a ninguna (solo en turco).
            0x131 => c,
            0x1FD3 => 0x390,
            0x1FE3 => 0x3B0,
            0xFB05 => 0xFB06,
            0x1E9E => 0xDF,
            _ => lower(u),
        }
    } else if u < 128 {
        c
    } else {
        u
    }
}

enum ClassAtom {
    Char(u32),
    Set(Set),
}

impl P<'_> {
    fn peek(&self) -> Option<u32> {
        if self.u {
            return View::U16(self.s).code_point(self.i).map(|x| x.0);
        }
        self.s.get(self.i).map(|&c| c as u32)
    }
    fn unit(&self, k: usize) -> u32 {
        self.s.get(self.i + k).map_or(u32::MAX, |&c| c as u32)
    }
    fn bump(&mut self) -> Option<u32> {
        if self.u {
            let (c, n) = View::U16(self.s).code_point(self.i)?;
            self.i += n;
            return Some(c);
        }
        let c = *self.s.get(self.i)?;
        self.i += 1;
        Some(c as u32)
    }
    fn eat(&mut self, c: u8) -> bool {
        let r = self.unit(0) == c as u32;
        if r {
            self.i += 1;
        }
        r
    }
    fn enter(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { e("Regular expression too deeply nested") } else { Ok(()) }
    }
    fn add_set(&mut self, s: Set) -> u32 {
        self.sets.push(norm(s));
        self.sets.len() as u32 - 1
    }

    fn disjunction(&mut self) -> R<Node> {
        self.enter()?;
        // Un nombre puede repetirse en alternativas distintas, pero no en la misma.
        let outer = std::mem::take(&mut self.seen);
        let mut all = HashSet::new();
        let mut alts = Vec::new();
        loop {
            alts.push(self.alternative()?);
            let mine = std::mem::take(&mut self.seen);
            if all.is_empty() {
                all = mine;
            } else {
                // Repetirse entre alternativas vale.
                let (small, mut big) = if mine.len() > all.len() { (all, mine) } else { (mine, all) };
                big.extend(small);
                all = big;
            }
            if !self.eat(b'|') {
                break;
            }
        }
        self.seen = outer;
        if !merge(&mut self.seen, all) {
            return e("Duplicate capture group name");
        }
        self.depth -= 1;
        Ok(if alts.len() == 1 { alts.pop().unwrap_or(Node::Empty) } else { Node::Alt(alts) })
    }
    fn alternative(&mut self) -> R<Node> {
        let mut seq = Vec::new();
        while let Some(c) = self.peek() {
            if c == 124 || c == 41 {
                break;
            }
            seq.push(self.term()?);
        }
        Ok(match seq.len() {
            0 => Node::Empty,
            1 => seq.pop().unwrap_or(Node::Empty),
            _ => Node::Seq(seq),
        })
    }

    fn term(&mut self) -> R<Node> {
        let caps0 = self.caps;
        let c = self.peek().unwrap_or(0);
        let mut quantifiable = true;
        let atom = match c {
            94 => {
                self.i += 1;
                quantifiable = false;
                Node::Start
            }
            36 => {
                self.i += 1;
                quantifiable = false;
                Node::End
            }
            40 => {
                self.i += 1;
                if self.eat(b'?') {
                    let k = self.unit(0);
                    let k2 = self.unit(1);
                    if k == 58 {
                        self.i += 1;
                        let d = self.disjunction()?;
                        self.close()?;
                        Node::Group(Box::new(d), None)
                    } else if k == 61 || k == 33 {
                        self.i += 1;
                        let d = self.disjunction()?;
                        self.close()?;
                        quantifiable = !self.u;
                        Node::Look(true, k == 33, Box::new(d))
                    } else if k == 60 && (k2 == 61 || k2 == 33) {
                        self.i += 2;
                        let d = self.disjunction()?;
                        self.close()?;
                        quantifiable = false;
                        Node::Look(false, k2 == 33, Box::new(d))
                    } else if k == 60 {
                        self.i += 1;
                        let name = self.group_name()?;
                        if !self.seen.insert(name.clone()) {
                            return e("Duplicate capture group name");
                        }
                        self.caps += 1;
                        let idx = self.caps;
                        self.names.push((name, idx));
                        let d = self.disjunction()?;
                        self.close()?;
                        Node::Group(Box::new(d), Some(idx))
                    } else {
                        let add = self.modifiers()?;
                        let remove = if self.eat(b'-') { self.modifiers()? } else { 0 };
                        if !self.eat(b':') || add & remove != 0 || add | remove == 0 {
                            return e("Invalid group");
                        }
                        let outer = self.icase;
                        self.icase = (outer || add & MOD_I != 0) && remove & MOD_I == 0;
                        let d = self.disjunction()?;
                        self.icase = outer;
                        self.close()?;
                        Node::Modify(add, remove, Box::new(d))
                    }
                } else {
                    self.caps += 1;
                    let idx = self.caps;
                    let d = self.disjunction()?;
                    self.close()?;
                    Node::Group(Box::new(d), Some(idx))
                }
            }
            41 => return e("Unmatched ')'"),
            46 => {
                self.i += 1;
                Node::Any
            }
            91 => {
                self.i += 1;
                if self.v {
                    let (v, neg) = self.class_v()?;
                    self.class_node(v, neg)
                } else {
                    let (set, neg) = self.class()?;
                    Node::Class(self.add_set(set), neg)
                }
            }
            42 | 43 | 63 => return e("Nothing to repeat"),
            123 => {
                if self.u {
                    return e("Nothing to repeat");
                }
                let save = self.i;
                if self.braces()?.is_some() {
                    return e("Nothing to repeat");
                }
                self.i = save + 1;
                Node::Char(c)
            }
            125 | 93 if self.u => return e("Lone quantifier brackets"),
            92 => {
                self.i += 1;
                match self.unit(0) {
                    98 => {
                        self.i += 1;
                        quantifiable = false;
                        Node::WordB(false)
                    }
                    66 => {
                        self.i += 1;
                        quantifiable = false;
                        Node::WordB(true)
                    }
                    u32::MAX => return e("\\ at end of pattern"),
                    _ => self.atom_escape()?,
                }
            }
            _ => {
                self.bump();
                Node::Char(c)
            }
        };
        let Some((min, max)) = self.quantifier()? else { return Ok(atom) };
        if !quantifiable {
            return e("Nothing to repeat");
        }
        let greedy = !self.eat(b'?');
        Ok(Node::Repeat(Box::new(atom), min, max, greedy, caps0 + 1, self.caps + 1))
    }
    /// Las letras `i`, `m` y `s` de un modificador, sin repetir.
    fn modifiers(&mut self) -> R<u8> {
        let mut set = 0;
        loop {
            let bit = match char::from_u32(self.unit(0)) {
                Some('i') => MOD_I,
                Some('m') => MOD_M,
                Some('s') => MOD_S,
                _ => return Ok(set),
            };
            if set & bit != 0 {
                return e("Repeated flag in modifiers");
            }
            set |= bit;
            self.i += 1;
        }
    }
    fn close(&mut self) -> R<()> {
        if self.eat(b')') { Ok(()) } else { e("Unterminated group") }
    }

    fn quantifier(&mut self) -> R<Option<(u32, u32)>> {
        Ok(match self.unit(0) {
            42 => {
                self.i += 1;
                Some((0, INF))
            }
            43 => {
                self.i += 1;
                Some((1, INF))
            }
            63 => {
                self.i += 1;
                Some((0, 1))
            }
            123 => {
                let save = self.i;
                let r = self.braces()?;
                if r.is_none() {
                    if self.u {
                        return e("Incomplete quantifier");
                    }
                    self.i = save;
                }
                r
            }
            _ => None,
        })
    }
    /// `{n}`, `{n,}` o `{n,m}`; None si no tiene esa forma.
    fn braces(&mut self) -> R<Option<(u32, u32)>> {
        self.i += 1;
        let Some(min) = self.decimal() else { return Ok(None) };
        let mut max = min;
        if self.eat(b',') {
            max = if self.unit(0) == 125 {
                INF
            } else {
                match self.decimal() {
                    Some(m) => m,
                    None => return Ok(None),
                }
            };
        }
        if !self.eat(b'}') {
            return Ok(None);
        }
        if min > max {
            return e("numbers out of order in {} quantifier");
        }
        Ok(Some((min, max)))
    }
    fn decimal(&mut self) -> Option<u32> {
        let st = self.i;
        let mut v = 0u32;
        while let Some(d) = char::from_u32(self.unit(0)).and_then(|c| c.to_digit(10)) {
            v = v.saturating_mul(10).saturating_add(d).min(INF - 1);
            self.i += 1;
        }
        (self.i > st).then_some(v)
    }
    fn hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for k in 0..n {
            v = v * 16 + char::from_u32(self.unit(k)).and_then(|c| c.to_digit(16))?;
        }
        self.i += n;
        Some(v)
    }

    fn group_name(&mut self) -> R<Vec<u16>> {
        let mut name: Vec<u16> = Vec::new();
        loop {
            let Some((mut c, mut n)) = View::U16(self.s).code_point(self.i) else {
                return e("Invalid capture group name");
            };
            if c == 62 {
                self.i += 1;
                break;
            }
            if c == 92 && self.unit(1) == 117 {
                self.i += 2;
                c = self.unicode_escape(true).ok_or("Invalid Unicode escape")?;
                n = 0;
            }
            let ok = if name.is_empty() { crate::lexer::is_id_start(c) } else { crate::lexer::is_id_continue(c) };
            if !ok {
                return e("Invalid capture group name");
            }
            self.i += n;
            if c >= 0x10000 {
                name.push((0xD800 + ((c - 0x10000) >> 10)) as u16);
                name.push((0xDC00 + ((c - 0x10000) & 0x3FF)) as u16);
            } else {
                name.push(c as u16);
            }
        }
        if name.is_empty() {
            return e("Invalid capture group name");
        }
        Ok(name)
    }

    /// Tras `\u`. Con `braces` admite `{...}` y pares de surrogates.
    fn unicode_escape(&mut self, braces: bool) -> Option<u32> {
        if braces && self.unit(0) == 123 {
            let save = self.i;
            self.i += 1;
            let mut v = 0u32;
            let mut n = 0;
            while let Some(d) = char::from_u32(self.unit(0)).and_then(|c| c.to_digit(16)) {
                v = (v * 16 + d).min(0x110000);
                n += 1;
                self.i += 1;
            }
            if n == 0 || v > 0x10FFFF || !self.eat(b'}') {
                self.i = save;
                return None;
            }
            return Some(v);
        }
        let a = self.hex(4)?;
        if braces && (0xD800..0xDC00).contains(&a) && self.unit(0) == 92 && self.unit(1) == 117 {
            let save = self.i;
            self.i += 2;
            match self.hex(4) {
                Some(b) if (0xDC00..0xE000).contains(&b) => {
                    return Some(0x10000 + ((a - 0xD800) << 10) + (b - 0xDC00));
                }
                _ => self.i = save,
            }
        }
        Some(a)
    }

    /// Escape de caracter comun a atomos y clases; el `\` ya se consumio.
    fn char_escape(&mut self, in_class: bool) -> R<u32> {
        let c = self.unit(0);
        let simple = match c {
            102 => 12,
            110 => 10,
            114 => 13,
            116 => 9,
            118 => 11,
            _ => 0,
        };
        if simple != 0 {
            self.i += 1;
            return Ok(simple);
        }
        match c {
            99 => {
                let l = self.unit(1);
                let letter = l < 128 && (l as u8).is_ascii_alphabetic();
                if letter || (in_class && !self.u && l < 128 && ((l as u8).is_ascii_digit() || l == 95)) {
                    self.i += 2;
                    return Ok(l & 31);
                }
                if self.u {
                    return e("Invalid unicode escape");
                }
                // Se deja la barra como literal.
                Ok(92)
            }
            48 if !(48..58).contains(&self.unit(1)) => {
                self.i += 1;
                Ok(0)
            }
            48..=55 if !self.u => {
                let mut v = 0;
                let mut n = 0;
                while n < 3 && (48..56).contains(&self.unit(0)) && v * 8 + self.unit(0) - 48 <= 255 {
                    v = v * 8 + self.unit(0) - 48;
                    self.i += 1;
                    n += 1;
                }
                Ok(v)
            }
            48..=57 if self.u => e("Invalid class escape"),
            120 => {
                self.i += 1;
                match self.hex(2) {
                    Some(v) => Ok(v),
                    None if self.u => e("Invalid escape"),
                    None => Ok(120),
                }
            }
            117 => {
                self.i += 1;
                match self.unicode_escape(self.u) {
                    Some(v) => Ok(v),
                    None if self.u => e("Invalid Unicode escape"),
                    None => Ok(117),
                }
            }
            u32::MAX => e("\\ at end of pattern"),
            _ => {
                if self.u {
                    let syntax = c < 128 && b"^$\\.*+?()[]{}|/".contains(&(c as u8));
                    // Con `v`, dentro de una clase se admiten ademas los signos de puntuacion dobles.
                    let punct = self.v && in_class && c < 128 && b"&-!#%,:;<=>@`~".contains(&(c as u8));
                    if !(syntax || punct || (c == 45 && in_class)) {
                        return e("Invalid escape");
                    }
                } else if c == 107 && self.named {
                    return e("Invalid named reference");
                }
                Ok(self.bump().unwrap_or(0))
            }
        }
    }

    /// `\d`, `\w`, `\s`, `\p{..}` y sus negados; None si no es un escape de clase.
    fn class_escape(&mut self) -> R<Option<Set>> {
        let c = self.unit(0);
        let set = match c | 32 {
            100 => digits(),
            119 => {
                let mut w = word();
                // Con `iu`, la `s` larga y el signo kelvin son letras (y `\W` no las incluye).
                if self.icase && self.u {
                    w.extend_from_slice(&[(0x17F, 0x17F), (0x212A, 0x212A)]);
                    w = norm(w);
                }
                w
            }
            115 => space(),
            112 if self.u => {
                self.i += 1;
                if !self.eat(b'{') {
                    return e("Invalid property name");
                }
                let st = self.i;
                while self.unit(0) != 125 {
                    if self.unit(0) == u32::MAX {
                        return e("Invalid property name");
                    }
                    self.i += 1;
                }
                let text = String::from_utf16_lossy(&self.s[st..self.i]);
                self.i += 1;
                let (name, value) = match text.split_once('=') {
                    Some((n, v)) => (n, Some(v)),
                    None => (text.as_str(), None),
                };
                let Some(s) = crate::unicode::property(name, value) else {
                    return e("Invalid property name");
                };
                let s = self.leaf(s);
                return Ok(Some(if c == 80 { self.negate(s) } else { s }));
            }
            _ => return Ok(None),
        };
        self.i += 1;
        let set = self.leaf(set);
        Ok(Some(if c < 97 { self.negate(set) } else { set }))
    }

    fn atom_escape(&mut self) -> R<Node> {
        let c = self.unit(0);
        if (49..58).contains(&c) {
            let save = self.i;
            let n = self.decimal().unwrap_or(0);
            if n <= self.ngroups {
                return Ok(Node::BackRef(n));
            }
            if self.u {
                return e("Invalid escape");
            }
            self.i = save;
            if c >= 56 {
                self.i += 1;
                return Ok(Node::Char(c));
            }
        }
        if c == 107 && (self.named || self.u) {
            self.i += 1;
            if !self.eat(b'<') {
                return e("Invalid named reference");
            }
            return Ok(Node::NamedRef(self.group_name()?));
        }
        if let Some(v) = self.string_property()? {
            return Ok(self.class_node(v, false));
        }
        if let Some(s) = self.class_escape()? {
            return Ok(Node::Class(self.add_set(s), false));
        }
        Ok(Node::Char(self.char_escape(false)?))
    }

    fn class_atom(&mut self) -> R<ClassAtom> {
        if self.eat(b'\\') {
            if let Some(s) = self.class_escape()? {
                return Ok(ClassAtom::Set(s));
            }
            if self.unit(0) == 98 {
                self.i += 1;
                return Ok(ClassAtom::Char(8));
            }
            return Ok(ClassAtom::Char(self.char_escape(true)?));
        }
        match self.bump() {
            Some(c) => Ok(ClassAtom::Char(c)),
            None => e("Unterminated character class"),
        }
    }

    fn class(&mut self) -> R<(Set, bool)> {
        let neg = self.eat(b'^');
        let mut set = Set::new();
        loop {
            if self.unit(0) == u32::MAX {
                return e("Unterminated character class");
            }
            if self.eat(b']') {
                break;
            }
            let a = self.class_atom()?;
            if self.unit(0) == 45 && self.unit(1) != 93 && self.unit(1) != u32::MAX {
                self.i += 1;
                let b = self.class_atom()?;
                match (a, b) {
                    (ClassAtom::Char(x), ClassAtom::Char(y)) => {
                        if x > y {
                            return e("Range out of order in character class");
                        }
                        set.push((x, y));
                    }
                    (a, b) => {
                        if self.u {
                            return e("Invalid character class");
                        }
                        set.push((45, 45));
                        for x in [a, b] {
                            match x {
                                ClassAtom::Char(c) => set.push((c, c)),
                                ClassAtom::Set(s) => set.extend(s),
                            }
                        }
                    }
                }
                continue;
            }
            match a {
                ClassAtom::Char(c) => set.push((c, c)),
                ClassAtom::Set(s) => set.extend(s),
            }
        }
        Ok((norm(set), neg))
    }

    /// `MaybeSimpleCaseFolding`: en `v` sin distinguir mayusculas los conjuntos solo llevan la
    /// forma plegada, para que las operaciones entre ellos comparen como se casa.
    fn leaf(&self, set: Set) -> Set {
        if self.v && self.icase { fold_set(norm(set)) } else { set }
    }

    /// `CharacterComplement`: con lo anterior, el universo tampoco tiene lo que se pliega a otro.
    fn negate(&self, mut set: Set) -> Set {
        if self.v && self.icase {
            set.extend_from_slice(changed_by_fold());
        }
        complement(&norm(set))
    }

    fn class_node(&mut self, v: Value, neg: bool) -> Node {
        let set = self.add_set(v.set);
        if v.strings.is_empty() {
            return Node::Class(set, neg);
        }
        self.classes.push(Class { set, strings: v.strings });
        Node::Strings(self.classes.len() as u32 - 1)
    }

    /// Una cadena de una propiedad o de `\q{...}`: la de un caracter va al conjunto. Con `i` se
    /// guarda ya sin mayusculas, para que la union y la resta comparen como se casa.
    fn add_string(&mut self, v: &mut Value, mut s: Vec<u32>) -> R<()> {
        self.spend(s.len() + 1)?;
        if self.icase {
            s.iter_mut().for_each(|c| *c = canon(*c, self.u));
        }
        if let [c] = s[..] {
            v.set.push((c, c));
            return Ok(());
        }
        v.strings.insert(s);
        v.may = true;
        Ok(())
    }

    fn spend(&mut self, units: usize) -> R<()> {
        self.string_units = self.string_units.saturating_add(units);
        if self.string_units > MAX_STRING_UNITS { e("Regular expression too large") } else { Ok(()) }
    }

    /// Tras una `\`, `p{...}` de una propiedad de cadenas, que solo vale en modo `v` y sin negar.
    /// Si es otra cosa no consume nada.
    fn string_property(&mut self) -> R<Option<Value>> {
        let c = self.unit(0);
        if !self.v || (c != 112 && c != 80) || self.unit(1) != 123 {
            return Ok(None);
        }
        let rest = &self.s[self.i + 2..];
        // El nombre mas largo tiene 27 letras.
        let Some(len) = rest.iter().take(32).position(|&c| c == 125) else { return Ok(None) };
        let Some(p) = sillar_unicode::string_property(&String::from_utf16_lossy(&rest[..len])) else { return Ok(None) };
        if c == 80 {
            return e("Invalid property name");
        }
        self.i += len + 3;
        self.spend(p.ranges.len())?;
        let mut v = Value { set: self.leaf(p.ranges), strings: Strings::new(), may: true };
        for s in p.strings {
            self.add_string(&mut v, s)?;
        }
        Ok(Some(v))
    }

    /// `\q{a|bc|}`, tras la `q`.
    fn class_strings(&mut self) -> R<Value> {
        if !self.eat(b'{') {
            return e("Invalid escape");
        }
        let mut v = Value::default();
        let mut s = Vec::new();
        loop {
            match self.unit(0) {
                u32::MAX => return e("Invalid escape"),
                end @ (124 | 125) => {
                    self.i += 1;
                    let done = std::mem::take(&mut s);
                    v.may |= done.is_empty();
                    self.add_string(&mut v, done)?;
                    if end == 125 {
                        return Ok(v);
                    }
                }
                c0 => {
                    let c1 = self.unit(1);
                    if reserved_v(c0, c1) {
                        return e("Invalid character in character class");
                    }
                    match self.class_atom()? {
                        ClassAtom::Char(c) => s.push(c),
                        ClassAtom::Set(_) => return e("Invalid escape"),
                    }
                }
            }
        }
    }

    fn operand_v(&mut self) -> R<Value> {
        let plain = |set| Value { set, ..Value::default() };
        if self.eat(b'[') {
            self.enter()?;
            let (mut v, neg) = self.class_v()?;
            self.depth -= 1;
            if neg {
                v = plain(self.negate(v.set));
            }
            return Ok(v);
        }
        if self.unit(0) == 92 {
            if self.unit(1) == 113 {
                self.i += 2;
                return self.class_strings();
            }
            self.i += 1;
            if let Some(v) = self.string_property()? {
                return Ok(v);
            }
            self.i -= 1;
        }
        let (c0, c1) = (self.unit(0), self.unit(1));
        if reserved_v(c0, c1) {
            return e("Invalid character in character class");
        }
        let a = self.class_atom()?;
        let ClassAtom::Char(x) = a else {
            let ClassAtom::Set(s) = a else { return e("Invalid character class") };
            return Ok(plain(s));
        };
        if self.unit(0) == 45 && self.unit(1) != 45 {
            self.i += 1;
            if self.unit(0) < 128 && b"()[]{}/-|".contains(&(self.unit(0) as u8)) {
                return e("Invalid character class");
            }
            let ClassAtom::Char(y) = self.class_atom()? else { return e("Invalid character class") };
            if x > y {
                return e("Range out of order in character class");
            }
            return Ok(plain(self.leaf(vec![(x, y)])));
        }
        Ok(plain(self.leaf(vec![(x, x)])))
    }

    /// El contenido de una clase `v` hasta su `]`, y si empieza por `^`.
    fn class_v(&mut self) -> R<(Value, bool)> {
        let neg = self.eat(b'^');
        let mut v = Value::default();
        let mut op = 0u32;
        let mut first = true;
        loop {
            if self.unit(0) == u32::MAX {
                return e("Unterminated character class");
            }
            if self.eat(b']') {
                break;
            }
            let two = (self.unit(0), self.unit(1));
            if !first && (two == (45, 45) || two == (38, 38)) {
                if op != 0 && op != two.0 {
                    return e("Invalid set operation in character class");
                }
                op = two.0;
                self.i += 2;
                let r = self.operand_v()?;
                let right = norm(r.set);
                let left = norm(v.set);
                if op == 45 {
                    v.set = intersect(&left, &complement(&right));
                    r.strings.iter().for_each(|s| _ = v.strings.remove(s));
                } else {
                    v.set = intersect(&left, &right);
                    v.strings.retain(|s| r.strings.contains(s));
                    v.may &= r.may;
                }
                continue;
            }
            if op != 0 {
                return e("Invalid set operation in character class");
            }
            let mut r = self.operand_v()?;
            v.set.append(&mut r.set);
            v.strings.append(&mut r.strings);
            v.may |= r.may;
            first = false;
        }
        v.set = norm(v.set);
        if neg && v.may {
            return e("Negated character class may contain strings");
        }
        Ok((v, neg))
    }
}

/// Lo que en una clase `v` no puede ir sin escapar: la puntuacion de la sintaxis y los pares
/// reservados.
fn reserved_v(c0: u32, c1: u32) -> bool {
    let is = |c: u32, set: &[u8]| c < 128 && set.contains(&(c as u8));
    is(c0, b"()[]{}/-|") || (c0 == c1 && is(c0, b"&!#$%*+,.:;<=>?@^`~"))
}

struct C<'a> {
    prog: Vec<I>,
    dets: Vec<Det>,
    sets: &'a [Set],
    classes: &'a [Class],
    tries: Vec<Trie>,
    nregs: u32,
    flags: Flags,
    /// Grupos de cada nombre.
    names: HashMap<&'a [u16], Vec<u32>>,
    folds: Vec<bool>,
}

impl C<'_> {
    fn reg(&mut self) -> u32 {
        self.nregs += 1;
        self.nregs - 1
    }
    fn here(&self) -> u32 {
        self.prog.len() as u32
    }
    fn emit(&mut self, n: &Node, back: bool) -> R<()> {
        match n {
            Node::Empty => {}
            &Node::Char(c) => {
                let u = self.flags.unicode;
                self.prog.push(if self.flags.icase { I::CharFold(canon(c, u), back) } else { I::Char(c, back) });
            }
            Node::Any => self.prog.push(I::Any(back, self.flags.dot_all)),
            &Node::Class(s, neg) => {
                self.folds[s as usize] = self.flags.icase;
                self.prog.push(I::Class(s, neg, back));
            }
            &Node::Strings(id) => {
                let class = &self.classes[id as usize];
                let t = self.tries.iter().position(|t| t.class == id && t.back == back).unwrap_or_else(|| {
                    self.tries.push(Trie::new(id, class, back));
                    self.tries.len() - 1
                });
                self.folds[class.set as usize] = self.flags.icase;
                self.prog.push(I::Strings(t as u32, self.flags.icase));
            }
            &Node::Modify(add, remove, ref b) => {
                let outer = self.flags;
                self.flags = modified(outer, add, remove);
                self.emit(b, back)?;
                self.flags = outer;
            }
            Node::Seq(v) => {
                if back {
                    for x in v.iter().rev() {
                        self.emit(x, back)?;
                    }
                } else {
                    for x in v {
                        self.emit(x, back)?;
                    }
                }
            }
            Node::Alt(v) => {
                let mut jumps = Vec::new();
                for (i, x) in v.iter().enumerate() {
                    if i + 1 < v.len() {
                        let split = self.here();
                        self.prog.push(I::Split(split + 1, 0));
                        self.emit(x, back)?;
                        jumps.push(self.here());
                        self.prog.push(I::Jmp(0));
                        let next = self.here();
                        self.prog[split as usize] = I::Split(split + 1, next);
                    } else {
                        self.emit(x, back)?;
                    }
                }
                let end = self.here();
                for j in jumps {
                    self.prog[j as usize] = I::Jmp(end);
                }
            }
            Node::Group(b, None) => self.emit(b, back)?,
            Node::Group(b, Some(i)) => {
                self.prog.push(I::Save(i * 2 + back as u32));
                self.emit(b, back)?;
                self.prog.push(I::Save(i * 2 + !back as u32));
            }
            &Node::BackRef(i) => self.prog.push(I::BackRef(i, back, self.flags.icase)),
            Node::NamedRef(name) => {
                let Some(groups) = self.names.get(name.as_slice()) else {
                    return e("Invalid named capture referenced");
                };
                // Como mucho participa uno de los del mismo nombre; los demas no consumen nada.
                for &g in groups {
                    self.prog.push(I::BackRef(g, back, self.flags.icase));
                }
                if self.prog.len() > MAX_PATTERN {
                    return e("Regular expression too large");
                }
            }
            Node::Start => self.prog.push(I::Start(self.flags.multiline)),
            Node::End => self.prog.push(I::End(self.flags.multiline)),
            &Node::WordB(neg) => self.prog.push(I::WordB(neg, self.flags.icase)),
            Node::Look(ahead, neg, b) => {
                let at = self.here();
                self.prog.push(I::Look(*neg, 0));
                self.emit(b, !ahead)?;
                self.prog.push(I::LookEnd);
                self.prog[at as usize] = I::Look(*neg, self.here());
            }
            &Node::Repeat(ref b, min, max, greedy, c0, c1) => {
                if max == 0 {
                    return Ok(());
                }
                let split = |body: u32, exit: u32| if greedy { I::Split(body, exit) } else { I::Split(exit, body) };
                let b = ungrouped(b);
                let one = matches!(b, Node::Char(_) | Node::Any | Node::Class(..));
                if one && greedy && !back {
                    self.prog.push(I::Run(min, max));
                    return self.emit(b, back);
                }
                if one && min <= 1 && (max == INF || (min == 0 && max == 1)) {
                    if min == 1 {
                        self.emit(b, back)?;
                    }
                    let at = self.here();
                    self.prog.push(I::Jmp(0));
                    self.emit(b, back)?;
                    if max == INF {
                        self.prog.push(I::Jmp(at));
                    }
                    self.prog[at as usize] = split(at + 1, self.here());
                    return Ok(());
                }
                let (cap, body) = match b {
                    Node::Group(inner, Some(g)) => (Some(*g), ungrouped(inner)),
                    other => (None, other),
                };
                if !back
                    && max > 1
                    && let Some(alternatives) = deterministic(body, self.flags, self.sets)
                {
                    let mut alts = Vec::with_capacity(alternatives.len());
                    for atoms in alternatives {
                        let start = self.prog.len();
                        for atom in atoms {
                            self.emit(atom, false)?;
                        }
                        alts.push(self.prog.split_off(start));
                    }
                    self.dets.push(Det { alts, min, max, greedy, cap });
                    self.prog.push(I::Det(self.dets.len() as u32 - 1));
                    return Ok(());
                }
                let clear = |s: &mut Self| {
                    if c1 > c0 {
                        s.prog.push(I::ClearCaps(c0, c1));
                    }
                };
                if min == 0 && (max == INF || max == 1) {
                    let mark = self.reg();
                    let at = self.here();
                    self.prog.push(I::Jmp(0));
                    clear(self);
                    self.prog.push(I::Mark(mark));
                    self.emit(b, back)?;
                    self.prog.push(I::EmptyCheck(mark));
                    if max == INF {
                        self.prog.push(I::Jmp(at));
                    }
                    self.prog[at as usize] = split(at + 1, self.here());
                    return Ok(());
                }
                let (cnt, mark) = (self.reg(), self.reg());
                self.prog.push(I::SetReg(cnt, 0));
                let at = self.here();
                self.prog.push(I::RepCheck(cnt, min, max));
                self.prog.push(I::Jmp(0));
                clear(self);
                self.prog.push(I::Mark(mark));
                self.emit(b, back)?;
                self.prog.push(I::RepInc(cnt, mark, min));
                self.prog.push(I::Jmp(at));
                self.prog[at as usize + 1] = split(at + 2, self.here());
            }
        }
        Ok(())
    }
}

#[doc(hidden)] // interno de sillar-js
pub fn parse_flags(flags: &[u16]) -> Option<Flags> {
    let mut f = Flags::default();
    for &c in flags {
        let slot = match c as u8 as char {
            _ if c > 127 => return None,
            'd' => &mut f.indices,
            'g' => &mut f.global,
            'i' => &mut f.icase,
            'm' => &mut f.multiline,
            's' => &mut f.dot_all,
            'u' => &mut f.unicode,
            'v' => &mut f.sets,
            'y' => &mut f.sticky,
            _ => return None,
        };
        if *slot {
            return None;
        }
        *slot = true;
    }
    if f.unicode && f.sets {
        return None;
    }
    Some(f)
}

#[doc(hidden)] // interno de sillar-js
pub fn compile(pattern: &[u16], flags: &[u16]) -> Result<Regex, String> {
    let Some(mut fl) = parse_flags(flags) else { return e("Invalid flags") };
    if pattern.len() > MAX_PATTERN {
        return e("Regular expression too large");
    }
    let v = fl.sets;
    fl.unicode |= v;
    // Recuento previo de grupos de captura.
    let (mut ngroups, mut named, mut in_class, mut i) = (0, false, false, 0);
    while i < pattern.len() {
        match pattern[i] {
            92 => i += 1,
            91 => in_class = true,
            93 => in_class = false,
            40 if !in_class => {
                if pattern.get(i + 1) != Some(&63) {
                    ngroups += 1;
                } else if pattern.get(i + 2) == Some(&60) && !matches!(pattern.get(i + 3), Some(61 | 33)) {
                    ngroups += 1;
                    named = true;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let (names, seen, sets) = (Vec::new(), HashSet::new(), Vec::new());
    let mut p =
        P { s: pattern, i: 0, u: fl.unicode, v, icase: fl.icase, named, ngroups, caps: 0, names, seen, sets, classes: Vec::new(), string_units: 0, depth: 0 };
    let mut root = p.disjunction()?;
    if p.i < pattern.len() {
        return e("Unmatched ')'");
    }
    let mut groups: HashMap<&[u16], Vec<u32>> = HashMap::new();
    for (name, g) in &p.names {
        groups.entry(name.as_slice()).or_default().push(*g);
    }
    merge_classes(&mut root, fl, &mut p.sets);
    let folds = vec![false; p.sets.len()];
    let mut c =
        C { prog: vec![I::Save(0)], dets: Vec::new(), sets: &p.sets, classes: &p.classes, tries: Vec::new(), nregs: 0, flags: fl, names: groups, folds };
    c.emit(&root, false)?;
    c.prog.push(I::Save(1));
    c.prog.push(I::Match);
    let (prog, dets, tries, nregs, folds) = (c.prog, c.dets, c.tries, c.nregs, c.folds);
    for (s, &icase) in p.sets.iter_mut().zip(&folds) {
        if icase {
            close_odd_folds(s, fl.unicode);
        }
    }
    let bits: Vec<Bits> = p.sets.iter().zip(&folds).map(|(s, &icase)| Bits::of(|c| in_set(s, c, Flags { icase, ..fl }))).collect();
    let mut first = Bits::default();
    let first = if starts(&root, fl, &bits, &mut first) { None } else { Some(first) };
    let anchored = !fl.multiline
        && match &root {
            Node::Start => true,
            Node::Seq(v) => matches!(v.first(), Some(Node::Start)),
            _ => false,
        };
    let lead = lead(&prog);
    Ok(Regex { prog, dets, sets: p.sets, tries, ncaps: p.caps + 1, names: p.names, flags: fl, nregs, first, anchored, lead, bits, folds })
}

/// El caracter de la repeticion con la que empieza `prog`, tras abrir grupos, si es voraz, sin
/// tope y sin referencias atras, que mirarian donde empezo.
fn lead(prog: &[I]) -> Option<u32> {
    let at = prog.iter().position(|i| !matches!(i, I::Save(_)))?;
    let unbounded = matches!(prog[at], I::Run(_, INF));
    (unbounded && !prog.iter().any(|i| matches!(i, I::BackRef(..)))).then_some(at as u32 + 1)
}

/// Lo que queda por probar o por deshacer. Ocupa 16 bytes: las posiciones caben en 32 bits, que
/// una cadena no pasa de 2^28 unidades.
enum Bt {
    Branch(u32, u32),
    Cap(u32, u32),
    Reg(u32, u32),
    Caps(Box<Snapshot>),
    /// Repeticion voraz: (continuacion, posicion minima, posicion actual).
    Run(u32, u32, u32),
    /// Lo mismo cuando cada iteracion mide lo que dice el [`Bt::Stride`] de debajo.
    Strides(u32, u32, u32),
    /// (lo que mide cada iteracion, lo que mide la que acaba en la posicion minima o 0 si no la hay)
    Stride(u32, u32),
    /// Repeticion perezosa: (la instruccion, posicion, iteraciones hechas), para hacer otra.
    More(u32, u32, u32),
}
const _: () = assert!(std::mem::size_of::<Bt>() <= 16);

/// Las capturas de antes de una mirada.
struct Snapshot(Vec<usize>);

/// Una posicion o un contador para la pila; [`NONE`] se conserva.
#[inline]
fn pack(v: usize) -> u32 {
    v.min(u32::MAX as usize) as u32
}
#[inline]
fn unpack(v: u32) -> usize {
    if v == u32::MAX { NONE } else { v as usize }
}

#[doc(hidden)] // interno de sillar-js
pub const NONE: usize = usize::MAX;

struct M<'a, 'p> {
    re: &'a Regex,
    s: View<'a>,
    caps: Vec<usize>,
    regs: Vec<usize>,
    stack: Vec<Bt>,
    steps: u64,
    limit: u64,
    /// Los pasos a los que toca mirar el limite y preguntar.
    check_at: u64,
    stop: Option<&'p mut dyn FnMut() -> bool>,
}

impl M<'_, '_> {
    #[cold]
    fn checkpoint(&mut self) -> Result<(), Halt> {
        if self.steps > self.limit || self.stack.len() > STACK_LIMIT {
            return Err(Halt::Limit);
        }
        if self.stop.as_mut().is_some_and(|stop| stop()) {
            return Err(Halt::Stopped);
        }
        self.check_at = (self.steps + POLL_STEPS).min(self.limit + 1);
        Ok(())
    }
    /// Si el caracter `c` es el que pide `atom`, una instruccion de un solo caracter.
    #[inline]
    fn atom_matches(&self, atom: I, c: u32) -> bool {
        match atom {
            I::Char(x, _) => c == x,
            I::CharFold(x, _) => canon(c, self.re.flags.unicode) == x,
            I::Any(_, dot_all) => dot_all || !is_nl(c),
            I::Class(set, neg, _) => self.in_class(set, c) != neg,
            _ => false,
        }
    }
    /// Donde acaba la secuencia de caracteres `atoms` desde `pos`, si esta.
    #[inline]
    fn sequence(&self, atoms: &[I], mut pos: usize) -> Option<usize> {
        for &atom in atoms {
            let (c, next) = self.fwd(pos)?;
            if !self.atom_matches(atom, c) {
                return None;
            }
            pos += next;
        }
        Some(pos)
    }
    #[inline]
    fn fwd(&self, pos: usize) -> Option<(u32, usize)> {
        if self.re.flags.unicode {
            return self.s.code_point(pos);
        }
        self.s.at(pos).map(|c| (c as u32, 1))
    }
    #[inline]
    fn bwd(&self, pos: usize) -> Option<(u32, usize)> {
        if pos == 0 {
            return None;
        }
        let c = self.s.at(pos - 1)? as u32;
        if self.re.flags.unicode
            && (0xDC00..0xE000).contains(&c)
            && pos >= 2
            && let Some(h) = self.s.at(pos - 2)
            && (0xD800..0xDC00).contains(&h)
        {
            return Some((0x10000 + ((h as u32 - 0xD800) << 10) + (c - 0xDC00), 2));
        }
        Some((c, 1))
    }
    #[inline]
    fn read(&self, pos: usize, back: bool) -> Option<(u32, usize)> {
        if back { self.bwd(pos).map(|(c, n)| (c, pos - n)) } else { self.fwd(pos).map(|(c, n)| (c, pos + n)) }
    }
    #[inline]
    fn in_class(&self, set: u32, c: u32) -> bool {
        if c < 256 {
            return self.re.bits[set as usize].has(c as u8);
        }
        let icase = self.re.folds[set as usize];
        in_set(&self.re.sets[set as usize], c, Flags { icase, ..self.re.flags })
    }
    /// Con `i` en modo Unicode, la `s` larga y el signo kelvin cuentan como letras.
    fn word_at(&self, pos: usize, icase: bool) -> bool {
        self.s.at(pos).is_some_and(|c| is_word(c as u32) || icase && self.re.flags.unicode && matches!(c, 0x17F | 0x212A))
    }

    /// Ejecuta desde `pc`; al terminar deja la pila en su nivel inicial.
    fn run(&mut self, mut pc: u32, mut pos: usize) -> Result<Option<usize>, Halt> {
        let base = self.stack.len();
        let fl = self.re.flags;
        loop {
            self.steps += 1;
            if self.steps >= self.check_at || self.stack.len() > STACK_LIMIT {
                self.checkpoint()?;
            }
            let ok = match self.re.prog[pc as usize] {
                I::Char(c, back) => match self.read(pos, back) {
                    Some((x, p)) if x == c => {
                        pos = p;
                        true
                    }
                    _ => false,
                },
                I::CharFold(c, back) => match self.read(pos, back) {
                    Some((x, p)) if canon(x, fl.unicode) == c => {
                        pos = p;
                        true
                    }
                    _ => false,
                },
                I::Any(back, dot_all) => match self.read(pos, back) {
                    Some((x, p)) if dot_all || !is_nl(x) => {
                        pos = p;
                        true
                    }
                    _ => false,
                },
                I::Class(set, neg, back) => match self.read(pos, back) {
                    Some((x, p)) if self.in_class(set, x) != neg => {
                        pos = p;
                        true
                    }
                    _ => false,
                },
                I::Strings(t, icase) => match self.strings(pc, t, pos, icase) {
                    Some(end) => {
                        pos = end;
                        true
                    }
                    None => false,
                },
                I::Start(m) => pos == 0 || (m && self.s.at(pos - 1).is_some_and(|c| is_nl(c as u32))),
                I::End(m) => pos == self.s.len() || (m && self.s.at(pos).is_some_and(|c| is_nl(c as u32))),
                I::WordB(neg, icase) => {
                    let a = pos > 0 && self.word_at(pos - 1, icase);
                    (a != self.word_at(pos, icase)) != neg
                }
                I::Save(slot) => {
                    self.stack.push(Bt::Cap(slot, pack(self.caps[slot as usize])));
                    self.caps[slot as usize] = pos;
                    true
                }
                I::Split(a, b) => {
                    self.stack.push(Bt::Branch(b, pack(pos)));
                    pc = a;
                    continue;
                }
                I::Jmp(a) => {
                    pc = a;
                    continue;
                }
                I::BackRef(i, back, icase) => {
                    let (a, b) = (self.caps[i as usize * 2], self.caps[i as usize * 2 + 1]);
                    if a == NONE || b == NONE {
                        true
                    } else {
                        let n = b - a;
                        let st = if back { pos.checked_sub(n) } else { (pos + n <= self.s.len()).then_some(pos) };
                        match st {
                            Some(st)
                                if (0..n).all(|k| {
                                    let (x, y) = (self.s.at(a + k).unwrap_or(0) as u32, self.s.at(st + k).unwrap_or(0) as u32);
                                    x == y || (icase && canon(x, fl.unicode) == canon(y, fl.unicode))
                                }) =>
                            {
                                self.steps += n as u64;
                                pos = if back { st } else { pos + n };
                                true
                            }
                            _ => false,
                        }
                    }
                }
                I::Look(neg, end) => {
                    let snapshot = self.caps.clone();
                    let r = self.run(pc + 1, pos)?;
                    if r.is_some() != neg {
                        if neg {
                            self.caps = snapshot;
                        } else {
                            self.stack.push(Bt::Caps(Box::new(Snapshot(snapshot))));
                        }
                        pc = end;
                        continue;
                    }
                    if neg {
                        self.caps = snapshot;
                    }
                    false
                }
                I::LookEnd | I::Match => {
                    // Se descartan las alternativas pendientes: el resultado es atomico.
                    self.stack.truncate(base);
                    return Ok(Some(pos));
                }
                I::Run(min, max) => {
                    let atom = self.re.prog[pc as usize + 1];
                    let (mut n, mut lo) = (0u32, pos);
                    if let (View::L1(b), I::Class(set, neg, _)) = (self.s, atom)
                        && pos <= b.len()
                    {
                        // Texto Latin1 y clase: recuento directo sobre los bytes.
                        let bits = &self.re.bits[set as usize];
                        let end = b.len().min(pos.saturating_add(max as usize));
                        n = b[pos..end].iter().position(|&c| bits.has(c) == neg).unwrap_or(end - pos) as u32;
                        lo = pos + min.min(n) as usize;
                        pos += n as usize;
                    } else {
                        while n < max
                            && let Some((c, p)) = self.read(pos, false)
                        {
                            if !self.atom_matches(atom, c) {
                                break;
                            }
                            pos = p;
                            n += 1;
                            if n == min {
                                lo = pos;
                            }
                        }
                    }
                    self.steps += n as u64 / 4;
                    if n < min {
                        false
                    } else {
                        if pos > lo {
                            self.stack.push(Bt::Run(pc + 2, pack(lo), pack(pos)));
                        }
                        pc += 2;
                        continue;
                    }
                }
                I::Det(d) => {
                    let re = self.re;
                    let det = &re.dets[d as usize];
                    let want = if det.greedy { det.max } else { det.min };
                    // `floor`: donde acaba la iteracion `min`. Las que miden como la ultima empiezan
                    // en `from`, y `before` mide la que acaba alli.
                    let (mut n, mut floor, mut from) = (0u32, (det.min == 0).then_some(pos), pos);
                    let (mut stride, mut before) = (0usize, 0usize);
                    // Para volver atras de la repeticion entera: lo que el grupo tenia antes.
                    if let Some(g) = det.cap {
                        for slot in [g * 2, g * 2 + 1] {
                            self.stack.push(Bt::Cap(slot, pack(self.caps[slot as usize])));
                        }
                    }
                    while n < want
                        && let Some(end) = det.alts.iter().find_map(|a| self.sequence(a, pos))
                    {
                        if end - pos != stride {
                            if det.greedy {
                                self.push_strides(pc + 1, floor, from, pos, stride, before);
                            }
                            (before, from, stride) = (stride, pos, end - pos);
                        }
                        pos = end;
                        n = n.saturating_add(1);
                        if n == det.min {
                            floor = Some(pos);
                        }
                        self.steps += 1;
                        if self.steps >= self.check_at || self.stack.len() > STACK_LIMIT {
                            self.checkpoint()?;
                        }
                    }
                    self.capture(det.cap, pos, stride);
                    if det.greedy {
                        self.push_strides(pc + 1, floor, from, pos, stride, before);
                    } else if n >= det.min && n < det.max {
                        self.stack.push(Bt::More(pc, pack(pos), n));
                    }
                    n >= det.min
                }
                I::SetReg(r, v) => {
                    self.stack.push(Bt::Reg(r, pack(self.regs[r as usize])));
                    self.regs[r as usize] = v as usize;
                    true
                }
                I::Mark(r) => {
                    self.stack.push(Bt::Reg(r, pack(self.regs[r as usize])));
                    self.regs[r as usize] = pos;
                    true
                }
                I::RepCheck(r, min, max) => {
                    let n = self.regs[r as usize];
                    if n < min as usize {
                        pc += 2;
                        continue;
                    }
                    if max != INF && n >= max as usize {
                        // Salida: el destino que no es el cuerpo.
                        let I::Split(a, b) = self.re.prog[pc as usize + 1] else { return Err(Halt::Limit) };
                        pc = if a == pc + 2 { b } else { a };
                        continue;
                    }
                    true
                }
                I::RepInc(r, mark, min) => {
                    let n = self.regs[r as usize];
                    if self.regs[mark as usize] == pos && n >= min as usize {
                        false
                    } else {
                        self.stack.push(Bt::Reg(r, pack(n)));
                        self.regs[r as usize] = n + 1;
                        true
                    }
                }
                I::EmptyCheck(mark) => self.regs[mark as usize] != pos,
                I::ClearCaps(a, b) => {
                    for slot in a * 2..b * 2 {
                        if self.caps[slot as usize] != NONE {
                            self.stack.push(Bt::Cap(slot, pack(self.caps[slot as usize])));
                            self.caps[slot as usize] = NONE;
                        }
                    }
                    true
                }
            };
            if ok {
                pc += 1;
                continue;
            }
            // Retroceso.
            loop {
                if self.stack.len() <= base {
                    return Ok(None);
                }
                match self.stack.pop() {
                    Some(Bt::Branch(p, s)) => {
                        pc = p;
                        pos = s as usize;
                        break;
                    }
                    Some(Bt::Cap(i, v)) => self.caps[i as usize] = unpack(v),
                    Some(Bt::Reg(i, v)) => self.regs[i as usize] = unpack(v),
                    Some(Bt::Caps(c)) => self.caps = c.0,
                    Some(Bt::Run(p, lo, hi)) => {
                        // Se cede un caracter y se prueba la continuacion.
                        let hi = hi as usize;
                        pos = hi - self.bwd(hi).map_or(1, |x| x.1);
                        if pos > lo as usize {
                            self.stack.push(Bt::Run(p, lo, pack(pos)));
                        }
                        pc = p;
                        break;
                    }
                    Some(Bt::Strides(p, lo, hi)) => {
                        // Se cede una iteracion.
                        let Some(&Bt::Stride(stride, at_lo)) = self.stack.last() else { return Err(Halt::Limit) };
                        pos = (hi - stride) as usize;
                        let more = pos > lo as usize;
                        if more {
                            self.stack.push(Bt::Strides(p, lo, pack(pos)));
                        }
                        // La instruccion de antes de la continuacion es la repeticion.
                        if let I::Det(d) = self.re.prog[p as usize - 1] {
                            let last = if more { stride } else { at_lo };
                            self.capture(self.re.dets[d as usize].cap, pos, last as usize);
                        }
                        pc = p;
                        break;
                    }
                    Some(Bt::Stride(..)) => {}
                    Some(Bt::More(p, at, n)) => {
                        let re = self.re;
                        let I::Det(d) = re.prog[p as usize] else { return Err(Halt::Limit) };
                        let det = &re.dets[d as usize];
                        let at = at as usize;
                        if let Some(end) = det.alts.iter().find_map(|a| self.sequence(a, at)) {
                            let n = n.saturating_add(1);
                            self.capture(det.cap, end, end - at);
                            if n < det.max {
                                self.stack.push(Bt::More(p, pack(end), n));
                            }
                            (pc, pos) = (p + 1, end);
                            break;
                        }
                    }
                    None => return Ok(None),
                }
            }
        }
    }
}

impl M<'_, '_> {
    /// Las coincidencias de la clase con cadenas `t` en `pos`: devuelve donde acaba la mas larga y
    /// apila las demas para seguir en `pc + 1`, de la mas corta (la vacia) a la segunda.
    fn strings(&mut self, pc: u32, t: u32, pos: usize, icase: bool) -> Option<usize> {
        let re = self.re;
        let t = &re.tries[t as usize];
        let mut longest = t.empty.then_some(pos);
        let (mut node, mut at) = (0, pos);
        let mut read = 0;
        while let Some((c, next)) = self.read(at, t.back) {
            if read == 0 && self.in_class(t.set, c) {
                self.push_end(pc, &mut longest, next);
            }
            let c = if icase { canon(c, re.flags.unicode) } else { c };
            let Some(child) = t.step(node, c) else { break };
            (node, at) = (child, next);
            read += 1;
            // Las del arbol miden dos o mas: la de un caracter ya la ha visto el conjunto.
            if t.ends(node) {
                self.push_end(pc, &mut longest, at);
            }
        }
        self.steps += read;
        longest
    }

    fn push_end(&mut self, pc: u32, longest: &mut Option<usize>, end: usize) {
        if let Some(shorter) = longest.replace(end) {
            self.stack.push(Bt::Branch(pc + 1, pack(shorter)));
        }
    }

    /// Apunta las iteraciones de `stride` unidades que van de `from` a `to`, de las que se pueden
    /// ceder las que no bajen de `floor`. `before` mide la iteracion que acaba en `from`.
    fn push_strides(&mut self, pc: u32, floor: Option<usize>, from: usize, to: usize, stride: usize, before: usize) {
        if let Some(floor) = floor
            && stride > 0
            && to > floor.max(from)
        {
            let at_lo = if floor > from { stride } else { before };
            self.stack.push(Bt::Stride(pack(stride), pack(at_lo)));
            self.stack.push(Bt::Strides(pc, pack(floor.max(from)), pack(to)));
        }
    }

    /// El grupo de una repeticion se queda con la iteracion de `len` unidades que acaba en `end`;
    /// con 0 no ha habido ninguna.
    #[inline]
    fn capture(&mut self, group: Option<u32>, end: usize, len: usize) {
        if let Some(g) = group {
            let (a, b) = if len == 0 { (NONE, NONE) } else { (end - len, end) };
            self.caps[g as usize * 2] = a;
            self.caps[g as usize * 2 + 1] = b;
        }
    }
}

impl Regex {
    /// Bytes ocupados por el programa.
    pub fn bytes(&self) -> usize {
        let dets = self.dets.iter().flat_map(|d| &d.alts).map(|a| a.len() * std::mem::size_of::<I>() + 24).sum::<usize>();
        let tries: usize = self.tries.iter().map(Trie::bytes).sum();
        self.prog.len() * std::mem::size_of::<I>() + dets + tries + self.sets.iter().map(|s| s.len() * 8 + 56).sum::<usize>() + 128
    }
    /// Busca desde `start`; con `sticky` solo prueba en esa posicion. Si hay
    /// coincidencia deja las capturas en `sc.caps`. A `stop` se le pregunta cada poco si hay que
    /// dejarlo; solo entonces crece el presupuesto de pasos con el texto.
    pub fn exec(&self, s: View<'_>, start: usize, sticky: bool, sc: &mut Scratch, stop: Option<&mut dyn FnMut() -> bool>) -> Result<bool, Halt> {
        let limit = STEP_LIMIT + if stop.is_some() { s.len() as u64 * STEPS_PER_UNIT } else { 0 };
        let (caps, regs, stack) = (std::mem::take(&mut sc.caps), std::mem::take(&mut sc.regs), std::mem::take(&mut sc.stack));
        let mut m = M { re: self, s, caps, regs, stack, steps: 0, limit, check_at: POLL_STEPS.min(limit + 1), stop };
        m.caps.clear();
        m.caps.resize(self.ncaps as usize * 2, NONE);
        m.regs.clear();
        m.regs.resize(self.nregs as usize, 0);
        let r = self.search(&mut m, start, sticky);
        m.stack.clear();
        m.stack.shrink_to(256);
        (sc.caps, sc.regs, sc.stack) = (m.caps, m.regs, m.stack);
        // Una pila grande no se queda reservada hasta la siguiente busqueda.
        if sc.stack.capacity() > KEPT_STACK {
            sc.stack.clear();
            sc.stack.shrink_to(KEPT_STACK);
        }
        r
    }
    fn search(&self, m: &mut M<'_, '_>, start: usize, sticky: bool) -> Result<bool, Halt> {
        let s = m.s;
        let mut at = start;
        // En modo Unicode no se empieza en mitad de un par de surrogates.
        if self.flags.unicode && at > 0 && at < s.len() && s.code_point(at - 1).is_some_and(|c| c.1 == 2) {
            at -= 1;
        }
        while at <= s.len() {
            if let Some(f) = &self.first
                && !sticky
            {
                // Salto a la primera unidad por la que puede empezar.
                let next = match s {
                    View::L1(b) => b[at..].iter().position(|&c| f.has(c)),
                    View::U16(b) => b[at..].iter().position(|&c| c > 255 || f.has(c as u8)),
                };
                match next {
                    Some(k) => at += k,
                    None => return Ok(false),
                }
            }
            m.stack.clear();
            m.caps.fill(NONE);
            if m.run(0, at)?.is_some() {
                return Ok(true);
            }
            if sticky || self.anchored {
                break;
            }
            if let Some(atom) = self.lead {
                at = self.skip_run(m, atom, at);
            }
            at += match s.code_point(at) {
                Some((_, n)) if self.flags.unicode => n,
                _ => 1,
            };
            m.steps += 1;
        }
        Ok(false)
    }
    /// Donde acaba la repeticion inicial que se probo desde `at`. Desde cada posicion que ella
    /// recorre solo se puede llegar a finales ya probados desde `at`, asi que ninguna coincide.
    fn skip_run(&self, m: &mut M<'_, '_>, atom: u32, mut at: usize) -> usize {
        let atom = self.prog[atom as usize];
        let from = at;
        while let Some((c, n)) = m.fwd(at)
            && m.atom_matches(atom, c)
        {
            at += n;
        }
        m.steps += (at - from) as u64 / 4;
        at
    }
}
