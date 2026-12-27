//! Nombres internados (etiquetas y atributos). Comparar dos `Atom` es comparar dos `u32`.
//!
//! La tabla es por hilo y no se libera: solo debe usarse para nombres, no para valores.
//! Tiene un tope: superado [`MAX_ATOMS`] o [`MAX_ATOM_BYTES`], los nombres nuevos se reducen todos
//! a [`Atom::OVERFLOW`]. Solo una pagina hostil llega ahi, y solo estropea su propio contenido.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::marker::PhantomData;
use std::rc::Rc;

/// Nombres distintos que admite la tabla de un hilo.
pub const MAX_ATOMS: usize = 1 << 17;
/// Bytes de texto que admite la tabla de un hilo.
pub const MAX_ATOM_BYTES: usize = 8 << 20;
const OVERFLOW_NAME: &str = "sillar-nombre-descartado";

/// Nombre internado. No es `Send`: su indice solo vale en el hilo que lo creo.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Atom(u32, PhantomData<Rc<()>>);

#[derive(Default)]
struct Table {
    ids: HashMap<Rc<str>, u32>,
    /// Cada nombre y su [`name_hash`].
    names: Vec<(Rc<str>, u32)>,
    bytes: usize,
}

thread_local! {
    static TABLE: RefCell<Table> = RefCell::default();
}

/// FNV-1a sobre el texto en minusculas ASCII, el mismo de las tablas de los selectores.
fn name_hash(s: &str) -> u32 {
    s.bytes().fold(0x811c_9dc5, |h, b| (h ^ u32::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0193))
}

impl Atom {
    /// Sustituye a los nombres que ya no caben en la tabla.
    pub const OVERFLOW: Self = Self(u32::MAX, PhantomData);

    pub fn new(name: &str) -> Self {
        TABLE.with_borrow_mut(|t| {
            if let Some(&id) = t.ids.get(name) {
                return Self(id, PhantomData);
            }
            if t.names.len() >= MAX_ATOMS || t.bytes + name.len() > MAX_ATOM_BYTES {
                return Self::OVERFLOW;
            }
            t.bytes += name.len();
            let id = t.names.len() as u32;
            let name: Rc<str> = name.into();
            t.names.push((name.clone(), name_hash(&name)));
            t.ids.insert(name, id);
            Self(id, PhantomData)
        })
    }

    pub fn as_str(self) -> Rc<str> {
        TABLE.with_borrow(|t| match t.names.get(self.0 as usize) {
            Some(n) => n.0.clone(),
            None => OVERFLOW_NAME.into(),
        })
    }

    /// El FNV-1a de su texto en minusculas ASCII, ya calculado: los estilos lo piden de cada
    /// etiqueta y atributo de cada elemento que miran.
    pub fn name_hash(self) -> u32 {
        TABLE.with_borrow(|t| t.names.get(self.0 as usize).map(|n| n.1)).unwrap_or_else(|| name_hash(OVERFLOW_NAME))
    }
}

impl PartialEq<str> for Atom {
    fn eq(&self, other: &str) -> bool {
        TABLE.with_borrow(|t| t.names.get(self.0 as usize).map_or(OVERFLOW_NAME, |n| &n.0) == other)
    }
}

impl PartialEq<&str> for Atom {
    fn eq(&self, other: &&str) -> bool {
        *self == **other
    }
}

impl From<&str> for Atom {
    fn from(s: &str) -> Self {
        Self::new(s)
    }
}

impl fmt::Debug for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_str())
    }
}
