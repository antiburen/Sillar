//! Las cadenas de las clases de `v` (`\q{...}` y propiedades como `RGI_Emoji`): el valor que se va
//! construyendo al leer la clase y el arbol de prefijos con el que se casa.

use crate::regexp::canon;
use std::collections::{BTreeSet, VecDeque};
use std::sync::LazyLock;

/// Cadenas de dos o mas caracteres, o ninguno: las de uno son parte del conjunto.
pub(crate) type Strings = BTreeSet<Vec<u32>>;

/// Caracteres de cadenas (y rangos de propiedades) que un patron puede llegar a manejar: cada
/// `\p{RGI_Emoji}` son unos 13 000.
pub(crate) const MAX_STRING_UNITS: usize = 1 << 19;

/// Lo que vale un operando de una clase `v`.
#[derive(Default)]
pub(crate) struct Value {
    pub set: Vec<(u32, u32)>,
    pub strings: Strings,
    /// `MayContainStrings`: lo dice la forma de lo escrito, no lo que quede en `strings`.
    pub may: bool,
}

/// Los caracteres que, sin distinguir mayusculas, se pliegan a otro, con ese otro. Los que tienen
/// mayusculas y minusculas acaban antes de U+20000.
static FOLDS: LazyLock<Vec<(u32, u32)>> = LazyLock::new(|| (0..0x20000).filter_map(|c| Some((c, canon(c, true))).filter(|&(c, k)| c != k)).collect());

static CHANGED: LazyLock<Vec<(u32, u32)>> = LazyLock::new(|| {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for &(c, _) in FOLDS.iter() {
        match out.last_mut() {
            Some(last) if last.1 + 1 == c => last.1 = c,
            _ => out.push((c, c)),
        }
    }
    out
});

/// Los rangos de lo que [`fold_set`] cambia: en `v` con `i` no estan en el universo.
pub(crate) fn changed_by_fold() -> &'static [(u32, u32)] {
    &CHANGED
}

/// El conjunto `set`, ordenado y sin solapes, con cada caracter por su forma plegada. Cuesta lo
/// que sea menor: recorrer el conjunto o recorrer los que se pliegan.
pub(crate) fn fold_set(set: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    let size: u64 = set.iter().map(|&(a, b)| u64::from(b - a) + 1).sum();
    let mut folded = Vec::new();
    if size <= 64 {
        folded.extend(set.iter().flat_map(|&(a, b)| a..=b).map(|c| canon(c, true)).map(|k| (k, k)));
    } else {
        // Lo que no cambia, mas la forma plegada de lo que si.
        let changed = &*CHANGED;
        let mut skip = 0;
        for (mut a, b) in set.iter().copied() {
            while changed.get(skip).is_some_and(|x| x.1 < a) {
                skip += 1;
            }
            let mut i = skip;
            while let Some(&(x, y)) = changed.get(i)
                && x <= b
            {
                if x > a {
                    folded.push((a, x - 1));
                }
                a = y + 1;
                i += 1;
            }
            if a <= b {
                folded.push((a, b));
            }
        }
        let inside = |c: u32| set.get(set.partition_point(|r| r.1 < c)).is_some_and(|r| r.0 <= c);
        folded.extend(FOLDS.iter().filter(|f| inside(f.0)).map(|f| (f.1, f.1)));
    }
    folded
}

/// Una clase con cadenas ya leida.
#[derive(Debug)]
pub(crate) struct Class {
    /// Su conjunto de caracteres sueltos.
    pub set: u32,
    pub strings: Strings,
}

#[derive(Debug, Default)]
struct Node {
    /// Sus aristas en `edges`.
    first: u32,
    len: u32,
    end: bool,
}

/// Arbol de prefijos de las cadenas de una clase, en el sentido en que se lee el texto.
#[derive(Debug)]
pub(crate) struct Trie {
    nodes: Vec<Node>,
    /// (caracter, nodo), ordenadas por caracter dentro de cada nodo.
    edges: Vec<(u32, u32)>,
    pub class: u32,
    pub set: u32,
    pub back: bool,
    /// Contiene la cadena vacia.
    pub empty: bool,
}

impl Trie {
    /// `back` lee cada cadena desde el final. Se construye por niveles, sin recursion.
    pub fn new(class: u32, c: &Class, back: bool) -> Trie {
        let mut strings: Vec<Vec<u32>> = c.strings.iter().filter(|s| !s.is_empty()).cloned().collect();
        if back {
            strings.iter_mut().for_each(|s| s.reverse());
            strings.sort_unstable();
        }
        let mut t = Trie { nodes: vec![Node::default()], edges: Vec::new(), class, set: c.set, back, empty: c.strings.contains(&Vec::new()) };
        // (nodo, las cadenas que pasan por el, cuanto llevan en comun)
        let mut queue = VecDeque::from([(0usize, 0usize, strings.len(), 0usize)]);
        while let Some((node, mut lo, hi, depth)) = queue.pop_front() {
            if lo < hi && strings[lo].len() == depth {
                t.nodes[node].end = true;
                lo += 1;
            }
            t.nodes[node].first = t.edges.len() as u32;
            while lo < hi {
                let c = strings[lo][depth];
                let next = lo + strings[lo..hi].partition_point(|s| s[depth] == c);
                let child = t.nodes.len();
                t.nodes.push(Node::default());
                t.edges.push((c, child as u32));
                t.nodes[node].len += 1;
                queue.push_back((child, lo, next, depth + 1));
                lo = next;
            }
        }
        t
    }

    /// El nodo al que se llega desde `node` con `c`.
    #[inline]
    pub fn step(&self, node: u32, c: u32) -> Option<u32> {
        let n = &self.nodes[node as usize];
        let edges = &self.edges[n.first as usize..(n.first + n.len) as usize];
        edges.binary_search_by_key(&c, |e| e.0).ok().map(|i| edges[i].1)
    }

    /// Si en `node` acaba una cadena.
    #[inline]
    pub fn ends(&self, node: u32) -> bool {
        self.nodes[node as usize].end
    }

    pub fn bytes(&self) -> usize {
        self.nodes.len() * std::mem::size_of::<Node>() + self.edges.len() * 8 + 64
    }
}
