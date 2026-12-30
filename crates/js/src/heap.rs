//! Heap por arenas con handles indexados, shapes compartidos y GC mark-sweep
//! con marcado iterativo.

use crate::bigint::Big;
use crate::bytecode::{Handler, Op, UpDesc};
use crate::intern::Interns;
use crate::regexp::Regex;
use crate::slots::{self, SPARE, SPARE_BYTES, Slots};
use crate::strings::{Str, StrBuf, View};
use crate::value::*;
use sillar_js_mem::ThinVec;
use sillar_shmem::LinearBytes;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

ids!(CodeId);

/// Longitud maxima de una cadena en unidades UTF-16.
pub(crate) const MAX_STR_LEN: usize = 1 << 28;
/// Por debajo de esta longitud la concatenacion copia en vez de crear un rope.
const ROPE_MIN: usize = 40;
/// Largo hasta el que las piezas de una plantilla se copian de una vez en una cadena plana.
const JOIN_MAX: usize = 256;
/// Piezas como mucho que se juntan de una vez.
pub(crate) const JOIN_PARTS: usize = 16;
/// Propiedades a partir de las cuales un objeto pasa a modo diccionario.
const DICT_THRESHOLD: u32 = 96;
/// Transiciones maximas por shape antes de dejar de compartir.
const MAX_TRANSITIONS: usize = 256;
const CACHE_SIZE: usize = 1 << 12;
/// Capacidad de los vectores de ranuras y elementos que se guardan para reutilizar
/// (la que tienen los objetos y arrays pequenos) y cuantos se guardan como mucho.
const POOLED: usize = 4;
/// Bytes de un vector de la reserva (cuentan en el heap mientras estan en ella).
const POOL_VEC_BYTES: usize = POOLED * 8;
/// Tope absoluto de la reserva.
const POOL_MAX_BYTES: usize = 4 << 20;
/// Suelo de la reserva aunque haya poco vivo, como mucho.
const POOL_FLOOR_MAX_BYTES: usize = 2 << 20;

/// Suelo de la reserva: lo que rota entre dos menores. Un objeto con vector de la reserva cuesta
/// al menos 64 + 32 bytes, asi que un presupuesto de lo nuevo gastado solo en ellos libera como
/// mucho un tercio en vectores; con la mitad basta (con un cuarto, los objetos pequenos de vida
/// corta volvian a pedir memoria al sistema en cada menor: +14 % de ciclos).
fn pool_floor(young_budget: usize) -> usize {
    (young_budget / 2).min(POOL_FLOOR_MAX_BYTES)
}

/// Vectores que puede guardar la reserva: un octavo de lo vivo tras la ultima completa, al menos
/// [`pool_floor`] y nunca mas de 4 MiB. Solo se llena con lo que se libera: un realm sin basura
/// no guarda nada.
fn pool_cap_for(live: usize, young_budget: usize) -> usize {
    (live / 8).max(pool_floor(young_budget)).min(POOL_MAX_BYTES) / POOL_VEC_BYTES
}
/// Registros que puede tener como mucho la corrutina cuya caja se guarda con ellos.
const BOXED_REGS: usize = 16;

/// Cajas de promesas y de corrutinas liberadas, que se guardan para las siguientes: en codigo
/// `async` se piden y se sueltan en cada llamada. No se trazan: se guardan vacias (la de una
/// promesa) o con valores que nadie lee y se sobrescriben al reutilizarla (la de una corrutina).
#[derive(Default)]
struct Boxes {
    // Se guarda la caja, no su contenido: es la peticion de memoria lo que se ahorra.
    #[allow(clippy::vec_box)]
    promises: Vec<Box<PromiseData>>,
    #[allow(clippy::vec_box)]
    gens: Vec<Box<GenData>>,
}

/// Elementos que puede tener como mucho una pila que se guarda para la siguiente llamada.
const SPARE_DEPTH: usize = 32;

pub(crate) fn spare<T>(mut v: Vec<T>) -> Vec<T> {
    if v.capacity() > SPARE_DEPTH {
        return Vec::new();
    }
    v.clear();
    v
}

/// Lo que ocupa una promesa aparte de su objeto y sus reacciones.
const PROMISE_BYTES: usize = size_of::<PromiseData>() + 8;

/// Lo que ocupa una corrutina aparte de su objeto.
fn gen_bytes(g: &GenData) -> usize {
    g.regs.capacity() * 8 + 96
}

impl Boxes {
    fn bytes(&self) -> usize {
        self.promises.len() * PROMISE_BYTES + self.gens.iter().map(|g| gen_bytes(g)).sum::<usize>()
    }
    /// Se queda con la caja del objeto liberado si es de las que guarda y hay sitio con un tope de
    /// `cap` vectores en la reserva. Devuelve los bytes que siguen ocupados.
    #[inline]
    fn keep(&mut self, kind: &mut Kind, cap: usize) -> usize {
        let room = match kind {
            Kind::Promise(_) => self.promises.len() < cap / 4,
            Kind::Gen(_) => self.gens.len() < cap / 8,
            _ => false,
        };
        if !room {
            return 0;
        }
        match std::mem::replace(kind, Kind::Plain) {
            Kind::Promise(mut p) => {
                *p = PromiseData::default();
                self.promises.push(p);
                PROMISE_BYTES
            }
            Kind::Gen(mut g) => {
                if g.regs.capacity() > BOXED_REGS {
                    g.regs = Vec::new();
                }
                g.regs.clear();
                g.queue = VecDeque::new();
                let n = gen_bytes(&g);
                self.gens.push(g);
                n
            }
            _ => 0,
        }
    }
    /// En cada recoleccion completa: la mitad de lo que sobro del ciclo anterior, y con el tope.
    fn halve(&mut self, cap: usize) {
        self.promises.truncate((self.promises.len() / 2).min(cap / 4));
        self.gens.truncate((self.gens.len() / 2).min(cap / 8));
    }
}

/// Lo que ocupa un BigInt: su hueco de la tabla y, si no cabe en el, sus limbs.
fn big_bytes(b: &Big) -> usize {
    size_of::<Big>() + b.mag.heap_bytes()
}

/// Entradas de la cache de datos de funciones sin capturas.
pub(crate) const SHARED_FNS: usize = 64;
/// Entre estos tamanos una tabla crece por cuartos: es el que tiene la de una ventana recien
/// abierta, donde doblar hacia que un elemento de mas costara otra vez la tabla entera. Fuera de
/// ellos dobla (con menos copias al abrir ventanas y marcos), y al pasar de ellos vuelve a las
/// potencias de dos: la tabla de una pagina grande mide lo mismo que sin este tramo.
const QUARTERS_FROM: usize = 192 << 10;
const QUARTERS_UNTIL: usize = 1 << 20;
/// Elementos a partir de los cuales una tabla deja de crecer doblando.
const GENTLE_GROWTH: usize = 64 << 10;

/// Hace sitio para un elemento mas en una tabla que crece mientras vive el runtime.
fn grow_gently<T>(items: &mut Vec<T>) {
    let n = items.len();
    if n != items.capacity() {
        return;
    }
    let bytes = n * std::mem::size_of::<T>();
    if (QUARTERS_FROM..QUARTERS_UNTIL).contains(&bytes) {
        items.reserve_exact(n / 4);
    } else if n >= GENTLE_GROWTH {
        // Los bloques grandes crecen por mitades: doblando, la tabla de una pagina cargada
        // dejaba sin usar casi tanta memoria como la que usaba.
        items.reserve_exact(n / 2);
    } else if bytes >= QUARTERS_UNTIL && !n.is_power_of_two() {
        items.reserve_exact((n + n / 4).next_power_of_two() - n);
    }
}

pub(crate) const A_W: u8 = 1;
pub(crate) const A_E: u8 = 2;
pub(crate) const A_C: u8 = 4;
pub(crate) const A_ACC: u8 = 8;
pub(crate) const A_WEC: u8 = 7;
pub(crate) const A_WC: u8 = 5;

pub(crate) struct Arena<T> {
    pub items: Vec<T>,
    free: Vec<u32>,
    live: Vec<u64>,
    marks: Vec<u64>,
    /// Sobrevivio a una recoleccion: las menores no lo recorren ni lo liberan.
    old: Vec<u64>,
    /// Modificado desde la ultima recoleccion (barrera de escritura de objetos y celdas).
    dirty: Vec<u64>,
    /// En estres los huecos barridos no se vuelven a ocupar: quien guarde uno lo encuentra
    /// muerto, no con otro valor.
    #[cfg(debug_assertions)]
    quarantine: bool,
}

impl<T: Default> Arena<T> {
    fn new() -> Arena<T> {
        Arena {
            items: Vec::new(),
            free: Vec::new(),
            live: Vec::new(),
            marks: Vec::new(),
            old: Vec::new(),
            dirty: Vec::new(),
            #[cfg(debug_assertions)]
            quarantine: false,
        }
    }
    fn alloc(&mut self, v: T) -> u32 {
        #[cfg(debug_assertions)]
        let free = if self.quarantine { None } else { self.free.pop() };
        #[cfg(not(debug_assertions))]
        let free = self.free.pop();
        let i = match free {
            Some(i) => {
                // Un hueco libre guarda `T::default()`, que no tiene nada que soltar: se
                // sobrescribe sin pasar por su destructor.
                std::mem::forget(std::mem::replace(&mut self.items[i as usize], v));
                i
            }
            None => {
                grow_gently(&mut self.items);
                self.items.push(v);
                if self.items.len() > self.live.len() * 64 {
                    self.live.push(0);
                    self.marks.push(0);
                    self.old.push(0);
                    self.dirty.push(0);
                }
                self.items.len() as u32 - 1
            }
        };
        self.live[i as usize / 64] |= 1 << (i % 64);
        i
    }
    fn mark(&mut self, i: u32) -> bool {
        set_mark(&mut self.marks, i)
    }
    fn is_marked(&self, i: u32) -> bool {
        self.marks.get(i as usize / 64).is_some_and(|w| w & (1 << (i % 64)) != 0)
    }
    pub fn is_live(&self, i: u32) -> bool {
        self.live.get(i as usize / 64).is_some_and(|w| w & (1 << (i % 64)) != 0)
    }
    #[inline(always)]
    fn is_old(&self, i: u32) -> bool {
        self.old.get(i as usize / 64).is_some_and(|w| w & (1 << (i % 64)) != 0)
    }
    /// Barrera de escritura: el elemento `i` puede guardar ahora referencias a otros nuevos.
    #[inline(always)]
    fn set_dirty(&mut self, i: u32) {
        if let Some(w) = self.dirty.get_mut(i as usize / 64) {
            *w |= 1 << (i % 64);
        }
    }
    /// Elementos viejos modificados desde la ultima recoleccion.
    fn each_dirty_old(&self, mut f: impl FnMut(u32)) {
        for (w, &d) in self.dirty.iter().enumerate() {
            let mut bits = d & self.old[w] & self.live[w];
            while bits != 0 {
                f((w * 64) as u32 + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
    }
    /// Recoleccion menor: libera lo nuevo no marcado y lo nuevo que sobrevive pasa a viejo.
    /// `f` ve cada elemento liberado con su indice.
    fn sweep_young(&mut self, mut f: impl FnMut(u32, &mut T)) {
        for w in 0..self.live.len() {
            let mut dead = self.live[w] & !self.old[w] & !self.marks[w];
            self.live[w] &= !dead;
            self.old[w] |= self.marks[w] & self.live[w];
            self.marks[w] = 0;
            self.dirty[w] = 0;
            while dead != 0 {
                let i = (w * 64) as u32 + dead.trailing_zeros();
                dead &= dead - 1;
                let x = &mut self.items[i as usize];
                f(i, x);
                *x = T::default();
                self.free.push(i);
            }
        }
    }
    /// Como [`Self::sweep_young`], pero `f` dice si ya ha soltado todo lo del elemento: entonces
    /// se sobrescribe sin pasar por su destructor (en un objeto corriente, casi todo el barrido).
    fn sweep_young_trivial(&mut self, mut f: impl FnMut(u32, &mut T) -> bool) {
        for w in 0..self.live.len() {
            let mut dead = self.live[w] & !self.old[w] & !self.marks[w];
            self.live[w] &= !dead;
            self.old[w] |= self.marks[w] & self.live[w];
            self.marks[w] = 0;
            self.dirty[w] = 0;
            while dead != 0 {
                let i = (w * 64) as u32 + dead.trailing_zeros();
                dead &= dead - 1;
                let x = &mut self.items[i as usize];
                if f(i, x) {
                    std::mem::forget(std::mem::take(x));
                } else {
                    *x = T::default();
                }
                self.free.push(i);
            }
        }
    }
    /// Libera lo no marcado y borra las marcas. `f` ve cada elemento liberado. Todo lo que
    /// queda pasa a viejo.
    fn sweep(&mut self, mut f: impl FnMut(u32, &mut T)) {
        for w in 0..self.live.len() {
            let mut dead = self.live[w] & !self.marks[w];
            self.live[w] &= self.marks[w];
            self.marks[w] = 0;
            self.old[w] = self.live[w];
            self.dirty[w] = 0;
            while dead != 0 {
                let i = (w * 64) as u32 + dead.trailing_zeros();
                dead &= dead - 1;
                let x = &mut self.items[i as usize];
                f(i, x);
                *x = T::default();
                self.free.push(i);
            }
        }
    }
    /// Devuelve lo que sobra de la tabla. Solo en reposo: cuesta recorrerla, y hacerlo en
    /// cada recoleccion obligaria a volver a crecer enseguida.
    fn trim(&mut self) {
        #[cfg(debug_assertions)]
        if self.quarantine {
            return;
        }
        let used = self.live.iter().rposition(|w| *w != 0).map_or(0, |w| w * 64 + 64 - self.live[w].leading_zeros() as usize);
        self.items.truncate(used);
        self.live.truncate(used.div_ceil(64));
        self.marks.truncate(used.div_ceil(64));
        self.old.truncate(used.div_ceil(64));
        self.dirty.truncate(used.div_ceil(64));
        if self.items.capacity() > used + used / 4 {
            self.items.shrink_to(used + used / 8);
        }
        // Los huecos se reparten desde abajo, para que lo nuevo no vuelva a ocupar el final.
        self.free.clear();
        for w in (0..self.live.len()).rev() {
            let top = if w + 1 == self.live.len() && used % 64 != 0 { (1u64 << (used % 64)) - 1 } else { u64::MAX };
            let mut dead = !self.live[w] & top;
            while dead != 0 {
                let b = 63 - dead.leading_zeros();
                dead &= !(1 << b);
                self.free.push((w * 64) as u32 + b);
            }
        }
        self.free.shrink_to_fit();
    }
    pub fn count(&self) -> usize {
        self.items.len() - self.free.len()
    }
}

#[derive(Default)]
pub(crate) struct Symbol {
    pub desc: Option<StrId>,
    /// Nombre privado de clase: invisible para la reflexion.
    pub private: bool,
    /// Clave en el registro global de `Symbol.for`.
    pub registered: bool,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct CellData(pub Value, pub Value);

#[derive(Default)]
pub(crate) struct DictTable {
    pub map: SeedMap<PropKey, (u32, u8, u32)>,
    pub order: Vec<Option<PropKey>>,
    pub free_slots: Vec<u32>,
    pub nslots: u32,
    /// Alguna entrada de cache nombra esta forma: un cambio de estructura le da otra.
    pub observed: bool,
}

#[derive(Default)]
pub(crate) struct Shape {
    parent: ShapeId,
    key: Option<PropKey>,
    attrs: u8,
    pub count: u32,
    table: Option<Box<IdMap<PropKey, (u32, u8)>>>,
    trans: Vec<(PropKey, u8, ShapeId)>,
    trans_map: Option<Box<IdMap<(PropKey, u8), ShapeId>>>,
    pub dict: Option<Box<DictTable>>,
}
pub(crate) const ROOT_SHAPE: ShapeId = ShapeId(0);
/// Raiz de los objetos cuyas busquedas no dependen solo de su forma (proxies y objetos
/// del anfitrion con interceptores): sus formas nunca coinciden con las de los demas.
pub(crate) const EXOTIC_SHAPE: ShapeId = ShapeId(1);
/// Raiz de los typed arrays, con sus cadenas numericas canonicas.
pub(crate) const TYPED_SHAPE: ShapeId = ShapeId(2);
/// Raiz de los objetos del anfitrion cuyas propiedades con nombre tapan las de su prototipo:
/// ni siquiera lo heredado depende de su forma, asi que no la comparten con ninguno otro.
pub(crate) const NAMED_FIRST_SHAPE: ShapeId = ShapeId(3);
const FIXED_SHAPES: u32 = 4;
const NAMES: usize = 64;
// Formas ficticias de las entradas de cache que no describen un objeto.
pub(crate) const NUMBER_SHAPE: ShapeId = ShapeId(u32::MAX - 4);
pub(crate) const STRING_SHAPE: ShapeId = ShapeId(u32::MAX - 3);
pub(crate) const LEX_SHAPE: ShapeId = ShapeId(u32::MAX - 2);
pub(crate) const GLOBAL_SHAPE: ShapeId = ShapeId(u32::MAX - 1);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IcKind {
    Empty,
    /// Propiedad propia de solo lectura o accesor.
    Own,
    OwnRw,
    /// En `holder`, por la cadena de prototipos.
    Proto,
    Absent,
    /// Asignacion que crea la propiedad: `slot` es la forma siguiente.
    Add,
    /// Definicion en un literal: igual, sin depender de los prototipos.
    Def,
}
impl IcKind {
    #[inline(always)]
    pub fn reads(self) -> bool {
        matches!(self, IcKind::Own | IcKind::OwnRw | IcKind::Proto | IcKind::Absent)
    }
    #[inline(always)]
    pub fn writes(self) -> bool {
        matches!(self, IcKind::OwnRw | IcKind::Add)
    }
}

/// Entrada de cache de acceso a propiedades (ver `fast.rs`).
#[derive(Clone, Copy)]
pub(crate) struct Ic {
    pub shape: ShapeId,
    pub slot: u32,
    /// Prototipo del receptor.
    pub proto: ProtoRef,
    pub holder: ObjId,
    /// Version del grupo de claves (`Heap::epochs`) al crear la entrada.
    pub epoch: u32,
    pub kind: IcKind,
    /// Grupo de la clave en `Heap::epochs`.
    pub bucket: u16,
}
const NO_IC: Ic = Ic { shape: ShapeId(u32::MAX), slot: 0, proto: ProtoRef::NONE, holder: ObjId(0), epoch: 0, kind: IcKind::Empty, bucket: 0 };

/// Entrada del cache comun de lecturas (`Heap::mega`): como una [`Ic`], pero de cualquier
/// funcion y con su clave, para los accesos con mas formas de las que caben en las suyas.
#[derive(Clone, Copy)]
pub(crate) struct Mega {
    pub shape: ShapeId,
    pub key: PropKey,
    pub proto: ProtoRef,
    pub holder: ObjId,
    pub slot: u32,
    pub epoch: u32,
    pub kind: IcKind,
}
const NO_MEGA: Mega =
    Mega { shape: ShapeId(u32::MAX), key: PropKey::Index(0), proto: ProtoRef::NONE, holder: ObjId(0), slot: 0, epoch: 0, kind: IcKind::Empty };
/// Entradas del cache comun (32 bytes cada una).
const MEGA_SIZE: usize = 1 << 12;

/// Grupos de claves con version propia: cambiar un objeto vigilado solo invalida las
/// entradas de cache de su misma clave (y de las que comparten grupo).
pub(crate) const EPOCH_BUCKETS: usize = 1024;
#[inline(always)]
pub(crate) fn key_bucket(key: PropKey) -> u16 {
    let h = match key {
        PropKey::Str(s) => s.0,
        PropKey::Sym(s) => s.0.wrapping_mul(37) ^ 0x15A,
        PropKey::Index(i) => i,
    };
    (h as usize & (EPOCH_BUCKETS - 1)) as u16
}

pub(crate) struct IcPair(pub Cell<Ic>, pub Cell<Ic>);
impl Default for IcPair {
    fn default() -> IcPair {
        IcPair(Cell::new(NO_IC), Cell::new(NO_IC))
    }
}
impl Clone for IcPair {
    fn clone(&self) -> IcPair {
        IcPair(self.0.clone(), self.1.clone())
    }
}
impl IcPair {
    /// Coloca una entrada nueva delante y conserva la anterior.
    pub fn put(&self, ic: Ic) {
        let old = self.0.get();
        let same = |x: &Ic| x.shape == ic.shape && x.kind.reads() == ic.kind.reads() && (x.kind == IcKind::Def) == (ic.kind == IcKind::Def);
        if !same(&old) {
            self.1.set(old);
        }
        self.0.set(ic);
    }
}

pub(crate) mod oflags {
    pub const EXTENSIBLE: u8 = 1;
    pub const CALLABLE: u8 = 2;
    pub const CTOR: u8 = 4;
    /// Tiene propiedades con clave de indice fuera de `elems`.
    pub const SPARSE: u8 = 8;
    /// Array cuya longitud no es escribible.
    pub const LEN_RO: u8 = 16;
    /// Emula `undefined` (document.all).
    pub const HTMLDDA: u8 = 32;
    /// Alguna entrada de cache depende de sus propiedades o de su prototipo.
    pub const WATCHED: u8 = 64;
    /// Global de una ventana: su prototipo no cambia y no deja de ser extensible.
    pub const PINNED: u8 = 128;
}

/// Prototipo de un objeto, en 4 bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProtoRef(u32);
impl ProtoRef {
    pub const NONE: ProtoRef = ProtoRef(u32::MAX);
    #[inline(always)]
    pub fn as_obj(self) -> Option<ObjId> {
        if self.0 == u32::MAX { None } else { Some(ObjId(self.0)) }
    }
    #[inline(always)]
    pub fn value(self) -> Value {
        self.as_obj().map_or(Value::NULL, Value::obj)
    }
}
impl From<Value> for ProtoRef {
    #[inline(always)]
    fn from(v: Value) -> ProtoRef {
        v.as_obj().map_or(ProtoRef::NONE, |o| ProtoRef(o.0))
    }
}
impl Default for ProtoRef {
    fn default() -> ProtoRef {
        ProtoRef::NONE
    }
}

/// Objeto JS. Ocupa 64 bytes: hay muchos y el recolector los recorre todos.
#[derive(Default)]
pub(crate) struct Object {
    pub shape: ShapeId,
    pub proto: ProtoRef,
    pub slots: Slots,
    pub kind: Kind,
    /// Longitud de los arrays. En los objetos del anfitrion, que no la usan, su enlace fuerte a
    /// otro objeto (`Runtime::set_host_link`): el indice mas uno, o 0. En una funcion nativa con
    /// dato, su `magic`.
    pub len: u32,
    pub flags: u8,
    /// Realm en el que se creo; el de una funcion es el que se activa al llamarla.
    pub realm: u16,
}
const _: () = assert!(size_of::<Object>() <= 64);
// Los bytes de fuera de un objeto del anfitrion caben en el hueco de su variante.
const _: () = assert!(size_of::<Kind>() <= 24);

impl Object {
    /// Elementos densos de un array o de `arguments`.
    #[inline]
    pub fn elems(&self) -> &[Value] {
        match &self.kind {
            Kind::Array(v) => v,
            Kind::Arguments(a) => &a.elems,
            _ => &[],
        }
    }
    /// Elementos densos modificables; solo para arrays y `arguments`.
    #[inline]
    pub fn elems_mut(&mut self) -> &mut Vec<Value> {
        match &mut self.kind {
            Kind::Array(v) => v,
            Kind::Arguments(a) => &mut a.elems,
            _ => no_elems(),
        }
    }
}

/// Los elementos de un objeto que no los tiene: nadie los pide (quien llama ya ha mirado que es un array o
/// `arguments`), y si alguien lo hiciera, lo que escribiera se perderia.
#[cold]
#[inline(never)]
fn no_elems() -> &'static mut Vec<Value> {
    debug_assert!(false, "elementos de un objeto que no los tiene");
    Box::leak(Box::default())
}

/// Si en la reserva, con `pool` vectores y `spare` bloques de ranuras, caben `more` bytes. El tope `cap` va en
/// vectores de `POOL_VEC_BYTES`.
#[inline(always)]
fn has_room(pool: usize, spare: usize, more: usize, cap: usize) -> bool {
    pool * POOL_VEC_BYTES + spare * SPARE_BYTES + more <= cap * POOL_VEC_BYTES
}
/// Guarda en la reserva el bloque de ranuras de un objeto muerto, si es de los que se guardan y cabe. Devuelve sus
/// bytes, que siguen ocupados.
#[inline(always)]
fn save_slots(slots: &mut Slots, spare: &mut Vec<ThinVec<Value>>, pool: usize, cap: usize) -> usize {
    if slots.bytes() != SPARE_BYTES || !has_room(pool, spare.len(), SPARE_BYTES, cap) {
        return 0;
    }
    let mut m = slots.take_more();
    m.clear();
    spare.push(m);
    SPARE_BYTES
}

pub(crate) type NativeFn = fn(&mut crate::Runtime, Args) -> Result<Value, Value>;

/// Funcion de la biblioteca sin terminar, para las lineas `at Array.map (<anonymous>)` de la pila.
#[derive(Clone, Copy)]
pub(crate) struct NativeAt {
    /// `u32::MAX` si no sale en la pila.
    pub f: u32,
    /// Marcos del script que habia al entrar: la llamo el de arriba de ellos.
    pub depth: u32,
    pub this: Value,
    pub ctor: bool,
}

/// Argumentos de una funcion nativa: residen en la pila de la VM.
#[derive(Clone, Copy)]
pub(crate) struct Args {
    pub this: Value,
    pub base: u32,
    pub argc: u32,
    /// EMPTY si no es una construccion.
    pub new_target: Value,
    pub callee: ObjId,
}

/// Una funcion: lo que hace falta para crear closures y, detras y en la misma reserva, lo
/// compilado. Una funcion aplazada no lleva esto ultimo (`body` vacio) y ocupa solo la cabecera.
/// Lo compilado se lee con `Deref` en lo que se ejecuta; quien recorre todo el monton usa
/// [`Code::compiled`].
pub(crate) struct Code<T: ?Sized = [Body]> {
    pub consts: Rc<UnitData>,
    pub upvals: Box<[UpDesc]>,
    /// La funcion aun no esta compilada.
    pub lazy: Option<crate::bytecode::LazyOut>,
    pub name: StrId,
    /// Partes del nombre que V8 infiere para una funcion sin nombre (la cadena vacia, sin parte):
    /// solo para las pilas, que las unen con puntos.
    pub inferred: [StrId; 2],
    pub src: (u32, u32),
    pub nparams: u16,
    pub nregs: u16,
    pub length: u16,
    pub flags: u16,
    pub args_reg: u16,
    pub rest_reg: u16,
    /// Uno si esta compilada y ninguno si esta aplazada.
    pub body: T,
}
pub(crate) struct Body {
    /// Las de un guion del navegador las comparten los runtimes.
    pub ops: Arc<[Op]>,
    pub keys: Box<[PropKey]>,
    pub pos: Arc<[u8]>,
    /// Lo que la mayoria de las funciones no tiene.
    pub rare: Option<Box<RareCode>>,
    /// Caches por indice de `keys`; se crean cuando la funcion se calienta.
    pub ics: OnceCell<Box<[IcPair]>>,
    pub heat: Cell<u32>,
}
impl std::ops::Deref for Code {
    type Target = Body;
    /// Solo para funciones compiladas: las aplazadas se compilan antes de ejecutarse.
    #[inline]
    fn deref(&self) -> &Body {
        &self.body[0]
    }
}
/// Las funciones anidadas y, aparte, lo demas: una funcion que solo tiene hijas no paga los
/// huecos de lo que no usa.
pub(crate) struct RareCode {
    pub children: Box<[CodeId]>,
    pub extra: Option<Box<ExtraCode>>,
}
/// Trozos de una plantilla etiquetada: (cocinado, crudo).
pub(crate) type TemplateParts = Box<[(Option<StrId>, StrId)]>;
/// `try`, `eval` directo y plantillas etiquetadas.
pub(crate) struct ExtraCode {
    pub handlers: Box<[Handler]>,
    pub evals: Box<[crate::bytecode::EvalSite]>,
    pub templates: Box<[TemplateParts]>,
    /// Los objetos ya creados de `templates`.
    pub tpl_cache: RefCell<Box<[Value]>>,
}
impl Code {
    /// Lo compilado, si la funcion no esta aplazada.
    #[inline]
    pub fn compiled(&self) -> Option<&Body> {
        self.body.first()
    }
    fn rare(&self) -> Option<&RareCode> {
        self.compiled()?.rare.as_deref()
    }
    #[inline]
    pub fn children(&self) -> &[CodeId] {
        self.rare().map_or(&[], |r| &r.children)
    }
    pub fn extra(&self) -> Option<&ExtraCode> {
        self.rare()?.extra.as_deref()
    }
    pub fn handlers(&self) -> &[Handler] {
        self.extra().map_or(&[], |x| &x.handlers)
    }
    /// Bytes estimados.
    pub fn bytes(&self) -> usize {
        let rare = self.rare().map_or(0, |r| {
            let extra = r.extra.as_ref().map_or(0, |x| {
                let templates = x.templates.iter().map(|t| 24 + size_of_val(&**t)).sum::<usize>();
                size_of::<ExtraCode>() + size_of_val(&*x.handlers) + size_of_val(&*x.evals) + templates
            });
            size_of::<RareCode>() + size_of_val(&*r.children) + extra
        });
        // Las instrucciones y posiciones de un guion del navegador son del proceso, no de quien
        // lo carga: ver [`Source::own_bytes`].
        let shared = self.consts.source.shared.is_some();
        let tables = self.compiled().map_or(0, |b| {
            let code = if shared { 0 } else { size_of_val(&*b.ops) + b.pos.len() };
            code + size_of_val(&*b.keys) + b.ics.get().map_or(0, |v| v.len() * size_of::<IcPair>())
        });
        let lazy = self.lazy.as_ref().map_or(0, |l| size_of_val(&*l.vars));
        size_of_val(self) + 24 + size_of_val(&*self.upvals) + lazy + tables + rare
    }
}
/// Una funcion aplazada es pequena: en un script grande son la mayoria.
const _: () = assert!(size_of::<Code<[Body; 0]>>() <= 88);

/// Datos compartidos por las funciones de una misma unidad de compilacion.
pub(crate) struct UnitData {
    pub consts: Vec<Value>,
    pub source: Rc<Source>,
    /// Declaraciones globales de la unidad.
    pub globals: Vec<(StrId, crate::bytecode::GlobalKind)>,
    /// Codigo de `eval`: sus variables globales son configurables.
    pub eval: bool,
    /// Expresiones regulares literales ya compiladas, por indice de constante.
    pub regexes: RefCell<Vec<(u32, Rc<Regex>)>>,
    epoch: Cell<u32>,
}
impl UnitData {
    pub fn new(consts: Vec<Value>, source: Rc<Source>, globals: Vec<(StrId, crate::bytecode::GlobalKind)>, eval: bool) -> UnitData {
        UnitData { consts, source, globals, eval, regexes: RefCell::default(), epoch: Cell::new(0) }
    }
}

pub(crate) struct Source {
    pub name: String,
    /// Lineas y, en la primera, columnas que van antes del fuente en su documento.
    pub origin: (u32, u32),
    /// Nombre que pide el propio fuente (`//# sourceURL`): solo para mostrarlo.
    pub url: Option<Box<str>>,
    /// Nombre con el que resuelve `import()`, si no es el suyo (codigo de `eval` y similares).
    pub referrer: Option<Rc<str>>,
    /// Modulo al que pertenece.
    pub module: Option<u32>,
    /// Guion clasico de otro origen sin CORS ("muted errors"), o codigo que el compila.
    pub muted: bool,
    pub text: SrcText,
    /// Posicion de inicio de cada linea.
    pub lines: Arc<[u32]>,
    /// Funciones aplazadas ya compiladas en otro hilo.
    pub pre: Option<std::sync::Arc<crate::eval::PreMap>>,
    /// Lo compilado de un guion del navegador, comun a todos los runtimes.
    pub shared: Option<Arc<crate::internal::Shared>>,
    /// De codigo de `eval` o `new Function`: quien lo pidio.
    pub eval_origin: Option<Box<EvalOrigin>>,
}
/// De donde salio un codigo dinamico, para nombrarlo en las pilas como V8.
pub(crate) struct EvalOrigin {
    /// `eval at f (URL:4:28)`; desde otro codigo dinamico, `eval at f (eval at g (URL:4:28))`.
    pub at: Box<str>,
    /// El script de partida: el fichero que ven `onerror` y la consola.
    pub file: Box<str>,
}
impl Source {
    /// Un guion del navegador (`sillar:nombre`, menos `sillar:eval`, que es lo que pide quien lo
    /// maneja): para la pagina sus funciones son nativas.
    pub fn is_builtin(&self) -> bool {
        self.name.starts_with("sillar:") && self.name != "sillar:eval"
    }
    pub fn new(name: &str, text: &[u16]) -> Source {
        let mut lines = vec![0];
        let mut i = 0;
        while i < text.len() {
            let c = text[i];
            if c == 13 && text.get(i + 1) == Some(&10) {
                i += 1;
            }
            if crate::strings::is_newline(c) {
                lines.push(i as u32 + 1);
            }
            i += 1;
        }
        let url = if name.starts_with("sillar:") { None } else { source_url(text) };
        let text = SrcText::new(text);
        Source {
            name: name.into(),
            origin: (0, 0),
            url,
            referrer: None,
            module: None,
            muted: false,
            text,
            lines: lines.into(),
            pre: None,
            shared: None,
            eval_origin: None,
        }
    }
    /// El nombre con el que sale en pilas y mensajes.
    pub fn shown(&self) -> &str {
        self.url.as_deref().unwrap_or(&self.name)
    }
    /// Lo que ocupan el texto y las lineas en la memoria de este runtime. Los de un guion del
    /// navegador los guarda el proceso una vez para todos: no se apuntan a ninguno.
    pub fn own_bytes(&self) -> usize {
        if self.shared.is_some() { 0 } else { self.text.bytes() + self.lines.len() * 4 }
    }
    /// Linea y columna, ambas desde 1: las del documento, salvo que el fuente se de nombre.
    pub fn line_col(&self, pos: u32) -> (u32, u32) {
        let l = self.lines.partition_point(|&s| s <= pos).max(1);
        let column = pos.saturating_sub(self.lines[l - 1]) + 1;
        let (lines, columns) = if self.url.is_some() { (0, 0) } else { self.origin };
        ((l as u32).saturating_add(lines), if l == 1 { column.saturating_add(columns) } else { column })
    }
}

/// `//# sourceURL=x` (o `//@`) al final del fuente, como V8. Solo se miran las ultimas lineas de
/// comentarios: asi no hace falta saber si la marca va dentro de una cadena.
fn source_url(text: &[u16]) -> Option<Box<str>> {
    let mut rest = text;
    loop {
        let start = rest.iter().rposition(|&c| crate::strings::is_newline(c)).map_or(0, |i| i + 1);
        let line = &rest[start..];
        let at = line.iter().position(|&c| !matches!(c, 9 | 32 | 13)).unwrap_or(line.len());
        let line = &line[at..];
        if !line.is_empty() {
            let comment = line.strip_prefix(&[47, 47])?;
            let line = String::from_utf16_lossy(comment);
            let value = line.strip_prefix(['#', '@']).filter(|c| c.starts_with([' ', '\t'])).and_then(|c| c.trim_start().strip_prefix("sourceURL="));
            if let Some(v) = value.map(str::trim) {
                let valid = !v.is_empty() && !v.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`'));
                return valid.then(|| v.into());
            }
        }
        rest = &rest[..start.checked_sub(1)?];
    }
}

/// Texto de un programa, que se conserva para compilar funciones mas tarde y para
/// `toString`. Va por bloques, cada uno con un byte por unidad si le basta: asi un solo
/// caracter fuera de Latin-1 no duplica el tamano de todo el archivo.
#[derive(Clone)]
pub(crate) struct SrcText {
    blocks: Arc<[SrcBlock]>,
    len: usize,
}
enum SrcBlock {
    L1(Box<[u8]>),
    U16(Box<[u16]>),
}
const SRC_BLOCK: usize = 4096;
impl SrcText {
    pub fn new(text: &[u16]) -> SrcText {
        let block = |c: &[u16]| {
            if c.iter().all(|&u| u < 256) { SrcBlock::L1(c.iter().map(|&u| u as u8).collect()) } else { SrcBlock::U16(c.into()) }
        };
        SrcText { blocks: text.chunks(SRC_BLOCK).map(block).collect(), len: text.len() }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    /// Unidades de `from` a `to`, recortado a lo que hay.
    pub fn units(&self, from: usize, to: usize) -> Vec<u16> {
        let (from, to) = (from.min(self.len), to.min(self.len));
        let mut out = Vec::with_capacity(to.saturating_sub(from));
        let mut at = from;
        while at < to {
            let (b, i) = (at / SRC_BLOCK, at % SRC_BLOCK);
            let n = (SRC_BLOCK - i).min(to - at);
            match &self.blocks[b] {
                SrcBlock::L1(v) => out.extend(v[i..i + n].iter().map(|&c| c as u16)),
                SrcBlock::U16(v) => out.extend_from_slice(&v[i..i + n]),
            }
            at += n;
        }
        out
    }
    pub fn bytes(&self) -> usize {
        let block = |b: &SrcBlock| match b {
            SrcBlock::L1(v) => v.len(),
            SrcBlock::U16(v) => v.len() * 2,
        };
        self.blocks.iter().map(|b| 24 + block(b)).sum()
    }
}

/// Valores capturados por una funcion. Casi todas capturan uno o dos: van dentro, sin otra
/// reserva de memoria por cierre.
#[derive(Clone)]
pub(crate) enum Upvals {
    Inline(u8, [Value; 2]),
    Heap(Box<[Value]>),
}
impl Default for Upvals {
    fn default() -> Self {
        Upvals::Inline(0, [Value::UNDEFINED; 2])
    }
}
impl std::ops::Deref for Upvals {
    type Target = [Value];
    #[inline(always)]
    fn deref(&self) -> &[Value] {
        match self {
            Upvals::Inline(n, a) => &a[..*n as usize],
            Upvals::Heap(b) => b,
        }
    }
}
impl FromIterator<Value> for Upvals {
    fn from_iter<I: IntoIterator<Item = Value>>(it: I) -> Self {
        let mut it = it.into_iter();
        let mut a = [Value::UNDEFINED; 2];
        let mut n = 0;
        while let Some(v) = it.next() {
            if n == 2 {
                // De una vez: crecer y encoger eran cuatro peticiones de memoria por funcion.
                let mut all = Vec::with_capacity(3 + it.size_hint().0);
                all.extend_from_slice(&a);
                all.push(v);
                all.extend(it);
                return Upvals::Heap(all.into());
            }
            a[n] = v;
            n += 1;
        }
        Upvals::Inline(n as u8, a)
    }
}
impl From<Box<[Value]>> for Upvals {
    fn from(b: Box<[Value]>) -> Self {
        if b.len() <= 2 { b.iter().copied().collect() } else { Upvals::Heap(b) }
    }
}
impl From<Vec<Value>> for Upvals {
    fn from(v: Vec<Value>) -> Self {
        v.into_boxed_slice().into()
    }
}

pub(crate) struct FuncData {
    pub code: Rc<Code>,
    pub code_id: CodeId,
    pub upvals: Upvals,
    pub home: Cell<Value>,
    pub class: OnceCell<Box<ClassData>>,
}
impl FuncData {
    pub fn class_data(&self) -> &ClassData {
        self.class.get_or_init(Box::default)
    }
}
/// Lo que solo tienen los constructores de clases con campos o metodos privados.
#[derive(Default)]
pub(crate) struct ClassData {
    /// Funcion que inicializa los campos de instancia.
    pub fields: Cell<Value>,
    /// Metodos privados de instancia: (nombre, valor, banderas DP_*).
    pub priv_methods: RefCell<Vec<(SymId, Value, u8)>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GenState {
    Start,
    Suspended,
    Running,
    Done,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CoKind {
    Generator,
    Async,
    AsyncGen,
}
pub(crate) struct GenData {
    pub kind: CoKind,
    pub state: GenState,
    pub regs: Vec<Value>,
    pub pc: u32,
    pub func: ObjId,
    pub this: Value,
    pub new_target: Value,
    /// Promesa resultado (funciones async).
    pub promise: Value,
    /// Peticiones pendientes de un generador asincrono: (modo, valor, promesa).
    pub queue: VecDeque<(u8, Value, Value)>,
    /// La corrutina esta suspendida en un `await`.
    pub awaiting: bool,
    /// El ultimo valor cedido es un resultado de iterador ya formado (yield*).
    pub raw: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Cap {
    /// Promesa nativa: se resuelve directamente.
    Promise(ObjId),
    Funcs(Value, Value),
    /// Reanuda una corrutina suspendida en `await`.
    Co(ObjId),
    /// Elemento de `all`, `allSettled` o `any` (`which`: 0, 1, 2) cuyas funciones nadie puede ver:
    /// el lado de la reaccion que no tiene funcion apunta el resultado en `state`.
    Element {
        state: ObjId,
        index: u32,
        which: u8,
    },
    /// `then` de `race` cuya promesa derivada nadie puede ver.
    Discard,
}
#[derive(Clone, Copy)]
pub(crate) struct Reaction {
    pub on_ok: Value,
    pub on_err: Value,
    pub cap: Cap,
}
/// Reacciones de una promesa pendiente. Casi siempre es una sola, que se guarda sin pedir un
/// vector (el primero que se pide tiene cuatro huecos).
#[derive(Default)]
pub(crate) enum Reactions {
    #[default]
    None,
    One(Reaction),
    Many(Vec<Reaction>),
}

impl Reactions {
    pub fn push(&mut self, r: Reaction) {
        match self {
            Self::None => *self = Self::One(r),
            Self::One(first) => *self = Self::Many(vec![*first, r]),
            Self::Many(all) => all.push(r),
        }
    }
    /// En el orden en que se registraron.
    pub fn as_slice(&self) -> &[Reaction] {
        match self {
            Self::None => &[],
            Self::One(r) => std::slice::from_ref(r),
            Self::Many(all) => all,
        }
    }
    /// Los bytes que pide aparte.
    fn bytes(&self) -> usize {
        match self {
            Self::Many(all) => all.capacity() * size_of::<Reaction>(),
            _ => 0,
        }
    }
}

#[derive(Default)]
pub(crate) struct PromiseData {
    /// 0 pendiente, 1 cumplida, 2 rechazada.
    pub state: u8,
    pub value: Value,
    pub reactions: Reactions,
    pub handled: bool,
    /// Rechazada por un guion con los errores silenciados: ni ella ni lo que herede su rechazo
    /// se anuncia a la pagina.
    pub muted: bool,
    /// Rechazada sin manejador y ya anunciada a la pagina.
    pub reported: bool,
    /// Ya se resolvio con otra promesa o thenable.
    pub locked: bool,
}

/// Entradas en orden de insercion y, aparte, una tabla hash de direccionamiento abierto
/// con sus posiciones.
#[derive(Default)]
pub(crate) struct FinData {
    pub cleanup: Value,
    /// (objetivo, valor, testigo); objetivo `EMPTY`: dada de baja.
    pub cells: Vec<(Value, Value, Value)>,
    pub pending: Vec<Value>,
    /// Las celdas de cada testigo, por [`weak_key`]: sin retenerlo.
    pub(crate) tokens: IdMap<u64, Vec<u32>>,
    pub(crate) dead: usize,
}

impl FinData {
    pub fn register(&mut self, target: Value, held: Value, token: Value) {
        if let Some(k) = weak_key(token) {
            self.tokens.entry(k).or_default().push(self.cells.len() as u32);
        }
        self.cells.push((target, held, token));
    }

    pub fn unregister(&mut self, token: Value) -> bool {
        let Some(found) = weak_key(token).and_then(|k| self.tokens.remove(&k)) else { return false };
        for &i in &found {
            self.cells[i as usize] = (Value::EMPTY, Value::UNDEFINED, Value::UNDEFINED);
        }
        self.dead += found.len();
        if self.dead > self.cells.len() / 2 {
            self.compact();
        }
        true
    }

    /// Quita las dadas de baja y rehace el indice.
    fn compact(&mut self) {
        let old = std::mem::take(&mut self.cells);
        (self.tokens, self.dead) = Default::default();
        old.into_iter().filter(|c| !c.0.is_empty()).for_each(|(t, held, token)| self.register(t, held, token));
    }
}

#[derive(Default)]
pub(crate) struct MapData {
    /// Clave EMPTY: entrada borrada.
    pub entries: Vec<(Value, Value)>,
    hashes: Vec<u32>,
    /// Posicion en `entries` o FREE; su longitud es potencia de dos.
    table: Vec<u32>,
    /// Huecos de `table` ocupados: los de las entradas vivas.
    used: usize,
    pub live: u32,
    /// Iteradores activos, para reajustarlos al compactar.
    pub iters: Vec<ObjId>,
    /// Compactacion bloqueada (recorrido nativo en curso).
    pub lock: u32,
}
const FREE: u32 = u32::MAX;
impl MapData {
    /// Bytes que reservara la proxima insercion.
    pub fn growth(&self) -> usize {
        let mut n = 0;
        if self.entries.len() == self.entries.capacity() {
            n += self.entries.len().max(4) * 20;
        }
        if self.full() {
            n += self.table.len().max(8) * 4;
        }
        n
    }
    pub fn bytes(&self) -> usize {
        self.entries.capacity() * 16 + (self.hashes.capacity() + self.table.capacity()) * 4 + 128
    }
    fn full(&self) -> bool {
        (self.used + 1) * 4 > self.table.len() * 3
    }
    /// Reconstruye la tabla con las entradas vivas y sitio para una mas.
    pub fn rebuild(&mut self) {
        let mut n = self.table.len().max(8);
        while (self.live as usize + 1) * 2 > n {
            n *= 2;
        }
        self.table.clear();
        self.table.resize(n, FREE);
        self.used = 0;
        for i in 0..self.entries.len() {
            if !self.entries[i].0.is_empty() {
                self.link(i as u32, self.hashes[i]);
            }
        }
    }
    fn link(&mut self, e: u32, hash: u32) {
        let mask = self.table.len() - 1;
        let mut i = hash as usize & mask;
        while self.table[i] != FREE {
            i = (i + 1) & mask;
        }
        self.table[i] = e;
        self.used += 1;
    }
    /// Anade una entrada que no existe.
    pub fn push(&mut self, k: Value, v: Value, hash: u32) {
        if self.full() {
            self.rebuild();
        }
        self.link(self.entries.len() as u32, hash);
        self.entries.push((k, v));
        self.hashes.push(hash);
        self.live += 1;
    }
    pub fn remove(&mut self, i: usize) {
        self.unlink(i as u32, self.hashes[i]);
        self.entries[i] = (Value::EMPTY, Value::UNDEFINED);
        self.live -= 1;
    }
    /// Quita de `table` la entrada `e`, adelantando las que iban detras en la misma cadena. Si su
    /// hueco se quedara, borrar y volver a poner una clave alargaria la cadena cada vez.
    fn unlink(&mut self, e: u32, hash: u32) {
        let mask = self.table.len() - 1;
        let mut hole = hash as usize & mask;
        while self.table[hole] != e {
            hole = (hole + 1) & mask;
        }
        let mut i = hole;
        loop {
            i = (i + 1) & mask;
            let next = self.table[i];
            if next == FREE {
                break;
            }
            // Solo puede ocupar el hueco quien lo tenga entre su sitio y donde esta.
            let home = self.hashes[next as usize] as usize & mask;
            if i.wrapping_sub(home) & mask >= i.wrapping_sub(hole) & mask {
                self.table[hole] = next;
                hole = i;
            }
        }
        self.table[hole] = FREE;
        self.used -= 1;
    }
    /// Retira las entradas borradas; devuelve la posicion nueva de cada una antigua.
    pub fn compact(&mut self) -> Vec<u32> {
        let mut remap = Vec::with_capacity(self.entries.len() + 1);
        let mut n = 0;
        for i in 0..self.entries.len() {
            remap.push(n as u32);
            if !self.entries[i].0.is_empty() {
                self.entries[n] = self.entries[i];
                self.hashes[n] = self.hashes[i];
                n += 1;
            }
        }
        remap.push(n as u32);
        self.entries.truncate(n);
        self.hashes.truncate(n);
        self.rebuild();
        remap
    }
    pub fn clear(&mut self) {
        for e in self.entries.iter_mut() {
            *e = (Value::EMPTY, Value::UNDEFINED);
        }
        self.table.fill(FREE);
        self.used = 0;
        self.live = 0;
        if self.lock == 0 && self.iters.is_empty() {
            self.entries = Vec::new();
            self.hashes = Vec::new();
            self.table = Vec::new();
        }
    }
}

pub(crate) struct BufData {
    /// Un `Vec` corriente, salvo en la memoria de WebAssembly, que puede crecer sin moverse.
    pub data: LinearBytes,
    pub detached: bool,
    /// Memoria lineal de WebAssembly: no la separa JS (transferencia) y su memoria no cuenta en el
    /// montón de JS (la contabiliza el area de WebAssembly).
    pub wasm: bool,
    /// Bytes prestados a WebAssembly: mientras tanto el buffer se ve separado (longitud 0).
    pub lent: bool,
    /// Longitud al prestarlo (si vuelve con otra, la memoria crecio).
    pub lent_len: usize,
    /// `SharedArrayBuffer`: los bytes viven aqui, compartidos con otros hilos, y `data` esta vacio
    /// (los caminos rapidos fallan solos y pasan al lento, que mira esto). Su longitud es la de
    /// `lent_len`, fija al crearlo: si la memoria de WebAssembly crece, el buffer viejo no cambia.
    pub shared: Option<std::sync::Arc<sillar_shmem::SharedMemory>>,
    /// `maxByteLength` de un ArrayBuffer redimensionable o de un SharedArrayBuffer que puede
    /// crecer; `None` en los de tamano fijo.
    pub max: Option<usize>,
}

impl BufData {
    /// Buffer propio con estos bytes.
    pub(crate) fn plain(data: impl Into<LinearBytes>, wasm: bool) -> BufData {
        BufData { data: data.into(), detached: false, wasm, lent: false, lent_len: 0, shared: None, max: None }
    }

    /// Longitud en bytes (la de la memoria compartida si lo es).
    pub(crate) fn len(&self) -> usize {
        match &self.shared {
            // El que puede crecer la sigue (tambien cuando la hace crecer otro hilo).
            Some(m) if self.max.is_some() => m.len(),
            Some(m) => self.lent_len.min(m.len()),
            None => self.data.len(),
        }
    }

    /// Copia `out.len()` bytes desde `off`; `false` fuera de rango.
    pub(crate) fn read(&self, off: usize, out: &mut [u8]) -> bool {
        match &self.shared {
            Some(m) => off.checked_add(out.len()).is_some_and(|e| e <= self.len()) && m.read_into(off, out).is_some(),
            None => match off.checked_add(out.len()).and_then(|e| self.data.get(off..e)) {
                Some(s) => {
                    out.copy_from_slice(s);
                    true
                }
                None => false,
            },
        }
    }

    /// Escribe `src` desde `off`; `false` fuera de rango.
    pub(crate) fn write(&mut self, off: usize, src: &[u8]) -> bool {
        match &self.shared {
            Some(m) => off.checked_add(src.len()).is_some_and(|e| e <= self.len()) && m.write_from(off, src).is_some(),
            None => match off.checked_add(src.len()).and_then(|e| self.data.get_mut(off..e)) {
                Some(d) => {
                    d.copy_from_slice(src);
                    true
                }
                None => false,
            },
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TKind {
    I8,
    U8,
    U8C,
    I16,
    U16,
    I32,
    U32,
    F32,
    F64,
    I64,
    U64,
    F16,
}
impl TKind {
    pub fn size(self) -> usize {
        match self {
            TKind::I8 | TKind::U8 | TKind::U8C => 1,
            TKind::I16 | TKind::U16 | TKind::F16 => 2,
            TKind::I32 | TKind::U32 | TKind::F32 => 4,
            _ => 8,
        }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct TypedData {
    pub buffer: ObjId,
    pub offset: usize,
    /// En elementos (bytes en DataView) de una vista sobre un buffer de tamano fijo: lo unico que
    /// miran los caminos rapidos. `None` si el buffer es redimensionable o puede crecer.
    pub length: Option<usize>,
    /// Sobre un buffer redimensionable o que puede crecer: la longitud pedida al crear la vista;
    /// `None`, la vista sigue a la del buffer.
    pub bound: Option<usize>,
    pub kind: TKind,
}

impl TypedData {
    /// Elementos de la vista con un buffer de `len` bytes; `None` si se sale de el.
    pub(crate) fn len_in(&self, len: usize) -> Option<usize> {
        let size = self.kind.size();
        match self.length.or(self.bound) {
            Some(n) => (n.checked_mul(size)?.checked_add(self.offset)? <= len).then_some(n),
            None => len.checked_sub(self.offset).map(|rest| rest / size),
        }
    }
    /// Sigue la longitud del buffer (`byteLength` indefinida).
    pub(crate) fn tracking(&self) -> bool {
        self.length.is_none() && self.bound.is_none()
    }
}

#[derive(Default)]
pub(crate) struct ArgsData {
    pub elems: Vec<Value>,
    /// Celdas de los parametros mapeados.
    pub map: Vec<Value>,
}
pub(crate) struct IterData {
    pub kind: u8,
    pub target: Value,
    pub index: usize,
    pub extra: Value,
}
/// Estado de un ayudante de iteradores (`map`, `concat`, `zip`...) o del envoltorio de
/// `Iterator.from`: el significado de `values` y `count` depende de `op` (ver `builtins/iterator.rs`).
pub(crate) struct HelperData {
    pub op: u8,
    /// Modo de `zip`.
    pub mode: u8,
    /// Estado de generador.
    pub state: u8,
    pub count: f64,
    pub values: Vec<Value>,
}
pub(crate) struct ForInData {
    pub obj: Value,
    pub keys: Vec<PropKey>,
    pub i: usize,
    /// Forma del objeto y numero de recolecciones al empezar: mientras no cambien, ninguna
    /// clave ha desaparecido. Solo si todas son propias y la forma es compartida.
    pub shape: Option<(ShapeId, u64)>,
}
pub(crate) struct RegExpData {
    pub re: Rc<Regex>,
    pub source: StrId,
    pub flags: StrId,
}

#[derive(Default)]
pub(crate) enum Kind {
    #[default]
    Plain,
    /// Elementos densos (EMPTY en los huecos).
    Array(Vec<Value>),
    Func(Rc<FuncData>),
    /// funcion, selector
    Native(NativeFn, i32),
    /// Con dato asociado.
    /// Como `Native`, con un dato; su `magic` va en `Object::len`, y asi no pide una caja aparte.
    NativeData(NativeFn, Value),
    /// Funcion del anfitrion: indice en la tabla del runtime.
    HostFn(u32),
    /// destino, this, argumentos
    Bound(Box<(Value, Value, Vec<Value>)>),
    Error,
    /// Lo que devuelve `JSON.rawJSON`: `JSON.stringify` copia tal cual su texto.
    RawJson,
    /// Envoltorio de primitivo.
    Prim(Value),
    Date(f64),
    /// Un objeto de `Temporal`.
    Temporal(Box<sillar_temporal::Slot>),
    RegExp(Box<RegExpData>),
    Map(Box<MapData>),
    Set(Box<MapData>),
    WeakMap(Box<WeakEntries>),
    WeakSet(Box<WeakEntries>),
    WeakRef(Value),
    /// `FinalizationRegistry`: limpieza, celdas (objetivo debil, valor, testigo debil) y
    /// valores de objetivos ya recogidos que esperan a la limpieza.
    Finalizer(Box<FinData>),
    Promise(Box<PromiseData>),
    Gen(Box<GenData>),
    /// destino, manejador (NULL si revocado)
    Proxy(Value, Value),
    Buffer(Box<BufData>),
    Typed(Box<TypedData>),
    DataView(Box<TypedData>),
    Arguments(Box<ArgsData>),
    Iter(Box<IterData>),
    Helper(Box<HelperData>),
    ForIn(Box<ForInData>),
    /// Recursos de `using` y de `DisposableStack`.
    Disposer(Box<crate::stdlib::disposable::Disposer>),
    /// clase, dato opaco y bytes que el anfitrion guarda fuera del heap por este objeto (cuentan
    /// en el heap y en su limite; cabe en el hueco de la variante, sin coste por objeto). Su
    /// enlace a otro objeto va en `Object::len`.
    Host(u32, u64, u32),
    /// Espacio de nombres de un modulo.
    Namespace(Box<NamespaceData>),
    /// Objeto de `Intl` con su estado interno.
    Intl(Box<crate::intl::IntlData>),
}

/// Exportaciones de un modulo, ordenadas por nombre, con la celda de cada una.
#[derive(Default)]
pub(crate) struct NamespaceData {
    pub names: Vec<(PropKey, Value)>,
    pub index: IdMap<PropKey, u32>,
    /// Valor de `Symbol.toStringTag`.
    pub tag: Value,
}
impl NamespaceData {
    /// Valor vigente de una exportacion (EMPTY si aun no se ha inicializado).
    pub fn cell(&self, key: PropKey) -> Option<Value> {
        self.index.get(&key).map(|&i| self.names[i as usize].1)
    }
}

/// Lo mas que se deja crecer un heap pequeno antes de una completa: que el limite sea alto no hace
/// que una pagina normal guarde mas basura.
const FULL_MARGIN_MAX: usize = 6 << 20;
/// Trozos en los que se toma memoria de un fondo comun.
const LEASE_CHUNK: usize = 1 << 20;
/// Lo que se toma de mas y queda sin usar hasta que falta memoria: con ello el script todavia puede
/// atender el error cuando el fondo se ha agotado, sin pasar de lo tomado.
const LEASE_RESERVE: usize = 1 << 20;

/// La parte de un fondo comun que tiene este heap; se devuelve al soltarlo.
pub(crate) struct Lease {
    pool: Arc<dyn sillar_shmem::Budget>,
    taken: usize,
}
impl Lease {
    pub fn new(pool: Arc<dyn sillar_shmem::Budget>) -> Lease {
        Lease { pool, taken: 0 }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.pool.release(self.taken as u64);
    }
}

pub(crate) struct Heap {
    pub strs: Arena<Str>,
    /// Bit 0: clave canonica no indice; bit 1: esta en la tabla de internado.
    str_flags: Vec<u8>,
    pub syms: Arena<Symbol>,
    pub bigs: Arena<Big>,
    pub objs: Arena<Object>,
    pub cells: Arena<CellData>,
    pub shapes: Arena<Shape>,
    pub codes: Arena<Option<Rc<Code>>>,
    intern: Interns,
    /// Ultimos atomos pedidos por las ligaduras, por la direccion de su literal; se vacia en
    /// cuanto se recoge alguna cadena.
    names: [Option<(usize, StrId)>; NAMES],
    cache: Vec<(ShapeId, PropKey, u32, u8)>,
    /// Cache comun de lecturas por forma y clave; vacio hasta el primer uso.
    mega: Vec<Mega>,
    /// Bytes estimados en uso.
    pub bytes: usize,
    pub threshold: usize,
    /// Limite vigente: el configurado mas un margen si la pagina ya lo habia agotado.
    pub limit: usize,
    pub base_limit: usize,
    /// Lo tomado de un fondo comun (ver `Runtime::set_heap_pool`): mientras lo haya, `limit` sigue
    /// a lo tomado.
    pub lease: Option<Box<Lease>>,
    /// Memoria tomada fuera del heap desde la ultima vez que adelanto una completa.
    pub external: usize,
    pub gc_pending: bool,
    pub stress: bool,
    pub gc_count: u64,
    gray: Vec<Gray>,
    weak: Vec<ObjId>,
    /// Objetos que un anfitrion vigila en esta recoleccion (bits) y los ya recorridos.
    watched: Vec<u64>,
    watched_hits: Vec<u32>,
    /// Registros de finalizacion con valores pendientes tras la ultima recoleccion.
    pub(crate) fin_ready: Vec<ObjId>,
    epoch: u32,
    /// Version de los objetos vigilados por los caches de propiedades, por grupo de claves.
    pub epochs: Box<[u32; EPOCH_BUCKETS]>,
    /// Trozos de cadena creados desde la ultima recoleccion: los que la superen cuentan su largo.
    young_slices: Vec<u32>,
    /// Vectores vacios de capacidad `POOLED` procedentes de objetos liberados.
    pub(crate) pool: Vec<Vec<Value>>,
    /// Lo mismo con los bloques de ranuras de `SPARE`; comparte el tope con `pool`.
    pub(crate) spare: Vec<ThinVec<Value>>,
    boxes: Boxes,
    /// Vectores que puede guardar la reserva: [`pool_cap_for`] de lo vivo tras la ultima completa.
    pool_cap: usize,
    /// Cadenas de un caracter Latin1 ya creadas (u32::MAX si no).
    chars: Vec<StrId>,
    /// Cadenas fijas (atomos) que nunca se liberan.
    pub pinned: u32,
    /// (clase, dato) de objetos del anfitrion liberados, pendientes de finalizar.
    pub finalize: Vec<(u32, u64)>,
    /// Realm activo: el de los objetos que se crean.
    pub realm: u16,
    // ---- generaciones ----
    /// La recoleccion en curso es menor: solo libera lo creado desde la anterior.
    minor: bool,
    /// Bytes a partir de los que toca una recoleccion menor.
    pub minor_at: usize,
    /// Bytes al terminar la ultima recoleccion: lo que pase de ahi es nuevo.
    after_gc: usize,
    /// Bytes en uso al acabar la ultima completa.
    after_full: usize,
    /// La ultima menor casi no libero: el heap esta creciendo.
    growing: bool,
    /// La siguiente recoleccion sera completa aunque no toque.
    pub want_full: bool,
    /// Tras cada menor, marcado completo para comprobar que no se libero nada vivo (estres).
    pub verify: bool,
    /// Formas, codigos y simbolos creados (o cambiados) desde la ultima recoleccion: las
    /// menores no los liberan, pero si recorren lo que nombran.
    young_shapes: Vec<u32>,
    young_codes: Vec<u32>,
    young_syms: Vec<u32>,
    /// Valores guardados en estructuras sin barrera (cierres y caches de codigo).
    remembered: Vec<Value>,
    /// Colecciones debiles vivas: sus entradas se revisan en cada recoleccion.
    weak_all: Vec<ObjId>,
    /// (mapa, clave) escritos en `WeakMap` y `WeakSet` viejos desde la ultima recoleccion.
    written: Vec<(u32, u64)>,
    /// Marcas de la menor guardadas durante la verificacion.
    saved_marks: Option<Box<[Vec<u64>; 4]>>,
    saved_weak: Vec<ObjId>,
    /// Bytes de lo marcado en la completa en curso.
    marked_bytes: usize,
    /// Realms con objetos marcados en la completa en curso.
    seen_realms: Vec<u64>,
}

#[derive(Clone, Copy)]
enum Gray {
    Obj(ObjId),
    Cell(CellId),
    Str(StrId),
    Code(CodeId),
}

/// Vista del heap durante el marcado: marcas modificables y contenido de solo lectura.
struct Marks<'a> {
    objs: &'a mut [u64],
    strs: &'a mut [u64],
    cells: &'a mut [u64],
    syms: &'a mut [u64],
    bigs: &'a mut [u64],
    codes: &'a mut [u64],
    shapes: &'a mut [u64],
    str_items: &'a [Str],
    sym_items: &'a [Symbol],
    shape_items: &'a [Shape],
    gray: &'a mut Vec<Gray>,
    minor: bool,
    old_objs: &'a [u64],
    old_strs: &'a [u64],
    old_cells: &'a [u64],
    old_bigs: &'a [u64],
    /// Bytes de lo marcado en una completa: la cuenta del heap sin recorrerlo otra vez.
    bytes: &'a mut usize,
    /// Realms con algun objeto marcado (bit por realm).
    realms: &'a mut [u64],
    /// En estres, lo vivo de cada tabla (objetos, cadenas, celdas, simbolos, BigInt): marcar algo
    /// barrido falla.
    #[cfg(debug_assertions)]
    live: Option<[&'a [u64]; 5]>,
}
/// Marca `i`; true si no lo estaba.
#[inline(always)]
fn set_mark(marks: &mut [u64], i: u32) -> bool {
    let Some(w) = marks.get_mut(i as usize / 64) else { return false };
    let b = 1u64 << (i % 64);
    let new = *w & b == 0;
    *w |= b;
    new
}
#[inline(always)]
fn bit(words: &[u64], i: u32) -> bool {
    words.get(i as usize / 64).is_some_and(|w| w & (1 << (i % 64)) != 0)
}
impl Marks<'_> {
    // En una recoleccion menor lo viejo cuenta como marcado y no se recorre; los simbolos,
    // codigos y formas no se liberan y los nuevos se recorren aparte.
    #[inline(always)]
    fn mark_obj(&mut self, i: u32) -> bool {
        !(self.minor && bit(self.old_objs, i)) && set_mark(self.objs, i)
    }
    #[inline(always)]
    fn mark_str(&mut self, i: u32) -> bool {
        if self.minor {
            return !bit(self.old_strs, i) && set_mark(self.strs, i);
        }
        let new = set_mark(self.strs, i);
        if new && let Some(s) = self.str_items.get(i as usize) {
            *self.bytes += 24 + s.ext_bytes();
        }
        new
    }
    #[inline(always)]
    fn mark_cell(&mut self, i: u32) -> bool {
        !(self.minor && bit(self.old_cells, i)) && set_mark(self.cells, i)
    }
    #[inline(always)]
    fn mark_sym(&mut self, i: u32) -> bool {
        !self.minor && set_mark(self.syms, i)
    }
    #[inline(always)]
    fn mark_big(&mut self, i: u32) -> bool {
        !(self.minor && bit(self.old_bigs, i)) && set_mark(self.bigs, i)
    }
    #[inline(always)]
    fn mark_code(&mut self, i: u32) -> bool {
        !self.minor && set_mark(self.codes, i)
    }
    #[inline(always)]
    fn mark_shape_bit(&mut self, i: u32) -> bool {
        !self.minor && set_mark(self.shapes, i)
    }
    /// Claves de una forma nueva (o de un diccionario, que cambia en su sitio) en una menor.
    fn shape_keys_minor(&mut self, s: ShapeId) {
        let sh = &self.shape_items[s.0 as usize];
        if let Some(d) = &sh.dict {
            for &k in d.order.iter().flatten() {
                self.key(k);
            }
        }
        if let Some(k) = sh.key {
            self.key(k);
        }
    }
    #[inline]
    fn value(&mut self, v: Value) {
        if !v.is_heap() {
            return;
        }
        #[cfg(debug_assertions)]
        if let Some([objs, strs, cells, syms, bigs]) = self.live {
            let dead = match v.v() {
                V::Obj(o) => !bit(objs, o.0),
                V::Str(s) => !bit(strs, s.0),
                V::Cell(c) => !bit(cells, c.0),
                V::Sym(s) => !bit(syms, s.0),
                V::Big(b) => !bit(bigs, b.0),
                _ => false,
            };
            assert!(!dead, "se marca un valor ya barrido: {:?}", v.v());
        }
        match v.v() {
            V::Obj(o) => {
                if self.mark_obj(o.0) {
                    self.gray.push(Gray::Obj(o));
                }
            }
            V::Str(s) => {
                if self.mark_str(s.0) && matches!(self.str_items[s.0 as usize], Str::Rope(..)) {
                    self.gray.push(Gray::Str(s));
                }
            }
            V::Cell(c) => {
                if self.mark_cell(c.0) {
                    self.gray.push(Gray::Cell(c));
                }
            }
            V::Sym(s) => {
                // La descripcion es una cadena plana o un rope: nunca otro simbolo.
                if self.mark_sym(s.0)
                    && let Some(d) = self.sym_items[s.0 as usize].desc
                    && self.mark_str(d.0)
                    && matches!(self.str_items[d.0 as usize], Str::Rope(..))
                {
                    self.gray.push(Gray::Str(d));
                }
            }
            V::Big(b) => {
                self.mark_big(b.0);
            }
            _ => {}
        }
    }
    fn key(&mut self, k: PropKey) {
        #[cfg(debug_assertions)]
        if let (Some([_, strs, ..]), PropKey::Str(s)) = (self.live, k) {
            assert!(bit(strs, s.0), "se marca una clave ya barrida: {}", s.0);
        }
        match k {
            PropKey::Str(s) => {
                self.mark_str(s.0);
            }
            PropKey::Sym(s) => self.value(Value::sym(s)),
            PropKey::Index(_) => {}
        }
    }
    fn code(&mut self, c: CodeId) {
        if self.mark_code(c.0) {
            self.gray.push(Gray::Code(c));
        }
    }
    fn shape(&mut self, mut s: ShapeId) {
        if self.minor {
            // Las formas nuevas se recorren aparte; los diccionarios cambian en su sitio.
            if self.shape_items[s.0 as usize].dict.is_some() {
                self.shape_keys_minor(s);
            }
            return;
        }
        while self.mark_shape_bit(s.0) {
            let sh = &self.shape_items[s.0 as usize];
            if let Some(d) = &sh.dict {
                for &k in d.order.iter().flatten() {
                    self.key(k);
                }
            }
            if let Some(k) = sh.key {
                self.key(k);
            }
            s = sh.parent;
        }
    }
    fn reaction(&mut self, r: &Reaction) {
        self.value(r.on_ok);
        self.value(r.on_err);
        match r.cap {
            Cap::Promise(o) | Cap::Co(o) | Cap::Element { state: o, .. } => self.value(Value::obj(o)),
            Cap::Funcs(a, b) => {
                self.value(a);
                self.value(b);
            }
            Cap::Discard => {}
        }
    }
    fn object(&mut self, ob: &Object) {
        if !self.minor {
            *self.bytes += obj_bytes(ob);
            if let Some(w) = self.realms.get_mut(ob.realm as usize / 64) {
                *w |= 1 << (ob.realm % 64);
            }
        }
        self.shape(ob.shape);
        self.value(ob.proto.value());
        for &v in ob.slots.iter() {
            self.value(v);
        }
        match &ob.kind {
            Kind::Plain | Kind::Native(..) | Kind::Error | Kind::RawJson | Kind::Date(_) | Kind::Temporal(_) | Kind::Buffer(_) | Kind::HostFn(_) => {}
            // El enlace que le puso su anfitrion (`Runtime::set_host_link`).
            Kind::Host(..) => {
                if let Some(o) = ob.len.checked_sub(1) {
                    self.value(Value::obj(ObjId(o)));
                }
            }
            // Las colecciones debiles se resuelven al final del marcado.
            Kind::WeakMap(_) | Kind::WeakSet(_) | Kind::WeakRef(_) => {}
            // Del registro solo se alcanzan la limpieza y los valores; objetivos y testigos no.
            Kind::Finalizer(f) => {
                self.value(f.cleanup);
                for c in &f.cells {
                    self.value(c.1);
                }
                for &v in &f.pending {
                    self.value(v);
                }
            }
            Kind::Func(f) => {
                self.code(f.code_id);
                for &v in f.upvals.iter() {
                    self.value(v);
                }
                self.value(f.home.get());
                if let Some(c) = f.class.get() {
                    self.value(c.fields.get());
                    for &(s, v, _) in c.priv_methods.borrow().iter() {
                        self.value(Value::sym(s));
                        self.value(v);
                    }
                }
            }
            Kind::Array(e) => {
                for &v in e {
                    self.value(v);
                }
            }
            &Kind::NativeData(_, d) => self.value(d),
            &Kind::Prim(v) => self.value(v),
            Kind::Bound(b) => {
                self.value(b.0);
                self.value(b.1);
                for &v in &b.2 {
                    self.value(v);
                }
            }
            Kind::RegExp(r) => {
                self.value(Value::str(r.source));
                self.value(Value::str(r.flags));
            }
            Kind::Map(m) | Kind::Set(m) => {
                for &(k, v) in &m.entries {
                    self.value(k);
                    self.value(v);
                }
            }
            Kind::Promise(p) => {
                self.value(p.value);
                for r in p.reactions.as_slice() {
                    self.reaction(r);
                }
            }
            Kind::Gen(g) => {
                for &v in &g.regs {
                    self.value(v);
                }
                self.value(Value::obj(g.func));
                self.value(g.this);
                self.value(g.new_target);
                self.value(g.promise);
                for &(_, v, p) in &g.queue {
                    self.value(v);
                    self.value(p);
                }
            }
            &Kind::Proxy(a, b) => {
                self.value(a);
                self.value(b);
            }
            Kind::Typed(t) | Kind::DataView(t) => self.value(Value::obj(t.buffer)),
            Kind::Arguments(v) => {
                for &c in v.elems.iter().chain(&v.map) {
                    self.value(c);
                }
            }
            Kind::Intl(d) => self.value(d.held),
            Kind::Namespace(n) => {
                self.value(n.tag);
                for &(k, c) in &n.names {
                    self.key(k);
                    self.value(c);
                }
            }
            Kind::Iter(i) => {
                self.value(i.target);
                self.value(i.extra);
            }
            Kind::Helper(h) => {
                for &v in &h.values {
                    self.value(v);
                }
            }
            Kind::Disposer(d) => {
                self.value(d.error);
                for r in &d.items {
                    self.value(r.value);
                    self.value(r.method);
                }
            }
            Kind::ForIn(f) => {
                self.value(f.obj);
                for &k in &f.keys {
                    self.key(k);
                }
            }
        }
    }
    fn code_body(&mut self, code: &Code, epoch: u32) {
        self.mark_str(code.name.0);
        // Como el nombre: en una funcion compilada tarde viene de las constantes de otra unidad.
        for part in code.inferred {
            self.mark_str(part.0);
        }
        for &k in code.compiled().map_or(&[][..], |b| &b.keys) {
            self.key(k);
        }
        for &ch in code.children() {
            self.code(ch);
        }
        if let Some(x) = code.extra() {
            for &(a, b) in x.templates.iter().flatten() {
                if let Some(a) = a {
                    self.mark_str(a.0);
                }
                self.mark_str(b.0);
            }
            for &v in x.tpl_cache.borrow().iter() {
                self.value(v);
            }
        }
        if code.consts.epoch.get() != epoch {
            code.consts.epoch.set(epoch);
            for &v in &code.consts.consts {
                self.value(v);
            }
        }
    }
}

const NO_CACHE: (ShapeId, PropKey, u32, u8) = (ShapeId(u32::MAX), PropKey::Index(0), 0, 0);
/// Marca de ausencia en la cache de busquedas.
const ABSENT: u32 = u32::MAX;

/// Indice de array canonico ("0", "123"; no "01" ni "4294967295").
pub(crate) fn index_of(v: View<'_>) -> Option<u32> {
    let n = v.len();
    if n == 0 || n > 10 {
        return None;
    }
    let first = v.at(0)?;
    if first == 48 {
        return (n == 1).then_some(0);
    }
    let mut x = 0u64;
    for c in v.iter() {
        if !(48..58).contains(&c) {
            return None;
        }
        x = x * 10 + (c - 48) as u64;
    }
    (x < u32::MAX as u64).then_some(x as u32)
}

impl Heap {
    pub fn new(limit: usize) -> Heap {
        let mut h = Heap {
            strs: Arena::new(),
            str_flags: Vec::new(),
            syms: Arena::new(),
            bigs: Arena::new(),
            objs: Arena::new(),
            cells: Arena::new(),
            shapes: Arena::new(),
            codes: Arena::new(),
            intern: Interns::default(),
            names: [None; NAMES],
            cache: vec![NO_CACHE; CACHE_SIZE],
            mega: Vec::new(),
            bytes: 0,
            threshold: (limit / 8).clamp(64 << 10, 4 << 20),
            limit,
            base_limit: limit,
            lease: None,
            external: 0,
            gc_pending: false,
            stress: false,
            gc_count: 0,
            gray: Vec::new(),
            watched: Vec::new(),
            watched_hits: Vec::new(),
            weak: Vec::new(),
            fin_ready: Vec::new(),
            epoch: 0,
            epochs: Box::new([0; EPOCH_BUCKETS]),
            pool: Vec::new(),
            spare: Vec::new(),
            boxes: Boxes::default(),
            pool_cap: 0,
            chars: vec![StrId(u32::MAX); 256],
            pinned: 0,
            finalize: Vec::new(),
            realm: 0,
            minor: false,
            minor_at: usize::MAX,
            after_gc: 0,
            after_full: 0,
            growing: false,
            want_full: false,
            verify: false,
            young_shapes: Vec::new(),
            young_codes: Vec::new(),
            young_syms: Vec::new(),
            remembered: Vec::new(),
            weak_all: Vec::new(),
            written: Vec::new(),
            young_slices: Vec::new(),
            saved_marks: None,
            saved_weak: Vec::new(),
            marked_bytes: 0,
            seen_realms: vec![0; 4096 / 64],
        };
        for _ in 0..FIXED_SHAPES {
            h.shapes.alloc(Shape::default());
        }
        h
    }

    /// Si se ha reservado memoria desde la ultima recoleccion completa.
    pub fn grown_since_full(&self) -> bool {
        self.bytes > self.after_full
    }

    /// La unica forma de escribir en un `WeakMap` o un `WeakSet`: anota lo escrito en uno viejo,
    /// que es lo que la siguiente menor tiene que mirar de el. `true` si la clave es nueva.
    pub(crate) fn weak_insert(&mut self, o: ObjId, key: u64, v: Value) -> bool {
        if self.objs.is_old(o.0) && self.written.len() <= MAX_WRITTEN {
            self.written.push((o.0, key));
        }
        match &mut self.obj_mut(o).kind {
            Kind::WeakMap(m) | Kind::WeakSet(m) => m.0.insert(key, v).is_none(),
            _ => false,
        }
    }

    /// De un mapa viejo, en una menor, basta mirar su tramo de `written` (ordenado): lo que
    /// sobrevive a una recoleccion pasa a viejo. `None`: hay que mirarlo entero.
    fn fresh(&self, w: u32) -> Option<std::ops::Range<usize>> {
        (self.minor && self.written.len() <= MAX_WRITTEN && self.objs.is_old(w)).then(|| {
            let from = self.written.partition_point(|x| x.0 < w);
            from..from + self.written[from..].partition_point(|x| x.0 == w)
        })
    }

    /// Lo que da por hecho [`Self::fresh`]: en un mapa viejo, solo lo escrito desde la ultima
    /// recoleccion puede tener una clave o un valor nuevos.
    fn only_written_is_young(&self) -> bool {
        let young = |v: Value| match v.v() {
            V::Obj(o) => !self.objs.is_old(o.0),
            V::Str(s) => !self.strs.is_old(s.0),
            V::Big(b) => !self.bigs.is_old(b.0),
            _ => false,
        };
        self.weak_all.iter().filter(|w| self.objs.is_live(w.0)).all(|w| match (&self.objs.items[w.0 as usize].kind, self.fresh(w.0)) {
            (Kind::WeakMap(m) | Kind::WeakSet(m), Some(r)) => {
                m.iter().all(|(&k, &v)| self.written[r.clone()].binary_search(&(w.0, k)).is_ok() || !young(key_value(k)) && !young(v))
            }
            _ => true,
        })
    }

    /// El recolector en estres (ver `Runtime::set_gc_stress`): cada recoleccion menor se
    /// comprueba con un marcado completo y, en las pruebas, usar un valor ya barrido falla.
    pub fn set_stress(&mut self, on: bool) {
        self.stress = on;
        self.verify = on;
        #[cfg(debug_assertions)]
        {
            self.objs.quarantine = on;
            self.strs.quarantine = on;
            self.cells.quarantine = on;
            self.syms.quarantine = on;
            self.bigs.quarantine = on;
        }
    }

    #[cfg(debug_assertions)]
    #[inline]
    fn check_live<T: Default>(&self, arena: &Arena<T>, i: u32, what: &str) {
        assert!(!self.stress || arena.is_live(i), "{what} {i} usado despues de barrerlo");
    }

    /// Anota memoria usada. Devuelve false si se supera el limite.
    #[inline]
    pub fn charge(&mut self, n: usize) -> bool {
        self.bytes = self.bytes.saturating_add(n);
        if self.bytes > self.threshold || self.bytes > self.minor_at {
            self.gc_pending = true;
        }
        self.bytes <= self.limit || self.lease_to(self.bytes, self.base_limit)
    }

    /// Si caben `more` bytes mas de los que hay, tomando antes del fondo comun si hace falta.
    #[inline]
    pub fn fits(&mut self, more: usize) -> bool {
        let need = self.bytes.saturating_add(more);
        need <= self.limit || self.lease_to(need, self.base_limit)
    }

    /// Con un fondo comun, toma de el hasta que quepan `need` bytes (y la reserva), sin pasar de
    /// `most`.
    #[cold]
    pub fn lease_to(&mut self, need: usize, most: usize) -> bool {
        let Some(l) = &mut self.lease else { return false };
        if need > most {
            return false;
        }
        let want = (need + LEASE_RESERVE).next_multiple_of(LEASE_CHUNK).min(most + LEASE_RESERVE);
        if want > l.taken {
            if !l.pool.try_charge((want - l.taken) as u64) {
                return false;
            }
            l.taken = want;
        }
        self.limit = (l.taken - LEASE_RESERVE).min(most);
        true
    }

    /// Lo tomado del fondo comun, si lo hay.
    pub fn taken(&self) -> Option<usize> {
        self.lease.as_ref().map(|l| l.taken)
    }

    /// Tras una completa, devuelve al fondo lo que sobra.
    pub fn trim_lease(&mut self) {
        // Casi lleno, se entro con un margen sobre el limite: recortarlo a media tarea dejaria sin
        // sitio al script y a lo que el anfitrion le esta entregando.
        if self.bytes > self.base_limit - self.base_limit / 8 {
            return;
        }
        let Some(l) = &mut self.lease else { return };
        let want = (self.bytes + LEASE_RESERVE).next_multiple_of(LEASE_CHUNK).min(self.base_limit + LEASE_RESERVE);
        if want < l.taken {
            l.pool.release((l.taken - want) as u64);
            l.taken = want;
            self.limit = self.limit.min(want - LEASE_RESERVE);
        }
    }

    /// El limite al entrar en el runtime: `base`, o lo tomado del fondo sin pasar de el.
    pub fn entry_limit(&self, base: usize) -> usize {
        self.lease.as_ref().map_or(base, |l| l.taken.min(base))
    }

    /// Hasta donde puede llegar el heap: con un fondo comun, `limit` es solo lo ya tomado.
    pub fn cap(&self) -> usize {
        if self.lease.is_some() { self.limit.max(self.base_limit) } else { self.limit }
    }

    // ---- cadenas ----
    pub fn alloc_str(&mut self, s: Str) -> StrId {
        self.charge(24 + s.new_bytes());
        let slice = matches!(s, Str::Slice(_));
        let i = self.strs.alloc(s);
        if slice {
            self.young_slices.push(i);
        }
        if self.str_flags.len() <= i as usize {
            self.str_flags.resize(i as usize + 1, 0);
        }
        self.str_flags[i as usize] = 0;
        StrId(i)
    }
    /// Cadena canonica con ese contenido.
    pub fn intern(&mut self, s: Str) -> StrId {
        let hash = self.intern.hash(s.view());
        if let Some(id) = self.interned(hash, s.view()) {
            return id;
        }
        let is_key = index_of(s.view()).is_none();
        // Un atomo vive mucho: que no retenga la cadena de la que se corto.
        let id = self.alloc_str(s.owned());
        self.charge(48);
        self.str_flags[id.0 as usize] = 2 | is_key as u8;
        self.intern.insert(hash, id.0);
        id
    }
    /// La cadena internada con ese texto, cuyo resumen es `hash`.
    fn interned(&self, hash: u32, text: View<'_>) -> Option<StrId> {
        let strs = &self.strs.items;
        self.intern.find(hash, |id| strs[id as usize].view() == text).map(StrId)
    }
    /// La clave de propiedad de un nombre de las ligaduras. Los pedidos hace poco se reconocen
    /// sin construir la cadena ni buscarla en la tabla.
    pub fn name_key(&mut self, s: &str) -> PropKey {
        let at = s.as_ptr() as usize;
        let slot = (at ^ (at >> 7) ^ s.len()) % NAMES;
        if let Some((from, id)) = self.names[slot]
            && from == at
            && matches!(self.str_flat(id).map(Str::view), Some(View::L1(b)) if b == s.as_bytes())
        {
            return PropKey::Str(id);
        }
        let st = Str::from_utf8(s);
        match index_of(st.view()) {
            Some(i) => PropKey::Index(i),
            None => {
                let id = self.intern(st);
                self.names[slot] = Some((at, id));
                PropKey::Str(id)
            }
        }
    }
    pub fn intern_str(&mut self, s: &str) -> StrId {
        // Lo ASCII que ya esta (lo comun en los nombres y valores que entrega el anfitrion) se
        // encuentra sin reservar memoria.
        if s.is_ascii() {
            let text = View::L1(s.as_bytes());
            if let Some(id) = self.interned(self.intern.hash(text), text) {
                return id;
            }
        }
        self.intern(Str::from_utf8(s))
    }
    #[inline]
    pub fn is_key(&self, s: StrId) -> bool {
        self.str_flags.get(s.0 as usize).is_some_and(|f| f & 1 != 0)
    }
    pub fn str_len(&self, s: StrId) -> usize {
        #[cfg(debug_assertions)]
        self.check_live(&self.strs, s.0, "cadena");
        self.strs.items[s.0 as usize].len()
    }
    /// Contenido plano de la cadena (aplana los ropes).
    pub fn str(&mut self, id: StrId) -> Str {
        #[cfg(debug_assertions)]
        self.check_live(&self.strs, id.0, "cadena");
        if let Str::Rope(..) = self.strs.items[id.0 as usize] {
            self.flatten(id);
        }
        self.strs.items[id.0 as usize].clone()
    }
    /// Contenido si ya es plano.
    pub fn str_flat(&self, id: StrId) -> Option<&Str> {
        #[cfg(debug_assertions)]
        self.check_live(&self.strs, id.0, "cadena");
        match &self.strs.items[id.0 as usize] {
            Str::Rope(..) => None,
            s => Some(s),
        }
    }
    #[inline]
    fn flatten(&mut self, id: StrId) {
        if let Str::Rope(_, _, len, wide) = self.strs.items[id.0 as usize] {
            self.flatten_rope(id, len, wide);
        }
    }
    fn flatten_rope(&mut self, id: StrId, len: u32, wide: bool) {
        let mut buf = if wide { StrBuf::U16(Vec::with_capacity(len as usize)) } else { StrBuf::with_capacity(len as usize) };
        let mut stack = vec![id];
        while let Some(s) = stack.pop() {
            match &self.strs.items[s.0 as usize] {
                &Str::Rope(a, b, ..) => {
                    stack.push(b);
                    stack.push(a);
                }
                flat => buf.push_str(flat),
            }
        }
        let s = buf.finish();
        self.charge(s.ext_bytes());
        self.strs.items[id.0 as usize] = s;
    }
    /// Concatena; None si el resultado excede la longitud maxima.
    pub fn concat(&mut self, a: StrId, b: StrId) -> Option<StrId> {
        let (la, lb) = (self.str_len(a), self.str_len(b));
        if la == 0 {
            return Some(b);
        }
        if lb == 0 {
            return Some(a);
        }
        let len = la + lb;
        if len > MAX_STR_LEN {
            return None;
        }
        if len < ROPE_MIN {
            self.flatten(a);
            self.flatten(b);
            let (sa, sb) = (&self.strs.items[a.0 as usize], &self.strs.items[b.0 as usize]);
            if let Some(s) = Str::join_inline(sa, sb) {
                return Some(self.alloc_str(s));
            }
            let (sa, sb) = (sa.clone(), sb.clone());
            let mut buf = StrBuf::with_capacity(len);
            buf.push_str(&sa);
            buf.push_str(&sb);
            return Some(self.alloc_str(buf.finish()));
        }
        let w = self.strs.items[a.0 as usize].is_wide() || self.strs.items[b.0 as usize].is_wide();
        Some(self.alloc_str(Str::Rope(a, b, len as u32, w)))
    }

    /// Las piezas de una plantilla en una cadena plana, copiando cada una una vez en vez de
    /// crear las intermedias. None si el resultado es largo (mejor un rope, que no copia).
    pub fn join_parts(&mut self, parts: &[StrId]) -> Option<StrId> {
        let mut len = 0;
        let mut whole = None;
        for &p in parts {
            let n = self.str_len(p);
            len += n;
            if n > 0 {
                whole = whole.map_or(Some(Ok(p)), |_| Some(Err(())));
            }
        }
        if len > JOIN_MAX {
            return None;
        }
        // Una sola pieza con texto es el resultado.
        if let Some(Ok(only)) = whole {
            return Some(only);
        }
        for &p in parts {
            self.flatten(p);
        }
        let mut buf = StrBuf::with_capacity(len);
        for &p in parts {
            buf.push_str(&self.strs.items[p.0 as usize]);
        }
        Some(self.alloc_str(buf.finish()))
    }

    /// Clave de Map o Set (SameValueZero): valor que se guarda y su hash.
    pub fn map_key(&mut self, v: Value, build: &SeedBuild) -> (Value, u32) {
        use std::hash::{BuildHasher, Hasher};
        let mut h = build.build_hasher();
        let mut v = v;
        match v.v() {
            V::Num(n) => {
                v = Value::number(if n == 0.0 { 0.0 } else { n });
                h.write_u64(v.bits());
            }
            V::Str(s) => {
                self.flatten(s);
                match self.strs.items[s.0 as usize].view() {
                    View::L1(b) => h.write(b),
                    View::U16(b) => b.iter().for_each(|&c| h.write_u16(c)),
                }
            }
            V::Big(b) => {
                let x = &self.bigs.items[b.0 as usize];
                h.write_u8(x.neg as u8);
                x.mag.iter().for_each(|&l| h.write_u64(l));
            }
            _ => h.write_u64(v.bits()),
        }
        (v, h.finish() as u32)
    }
    /// Posicion de una clave ya normalizada en una coleccion.
    pub fn map_find(&self, d: &MapData, k: Value, hash: u32) -> Option<usize> {
        if d.table.is_empty() {
            return None;
        }
        let mask = d.table.len() - 1;
        let mut i = hash as usize & mask;
        loop {
            let e = d.table[i];
            if e == FREE {
                return None;
            }
            if d.hashes[e as usize] == hash {
                let x = d.entries[e as usize].0;
                let same = x == k
                    || match (x.v(), k.v()) {
                        (V::Str(a), V::Str(b)) => self.strs.items[a.0 as usize] == self.strs.items[b.0 as usize],
                        (V::Big(a), V::Big(b)) => self.bigs.items[a.0 as usize] == self.bigs.items[b.0 as usize],
                        _ => false,
                    };
                if same {
                    return Some(e as usize);
                }
            }
            i = (i + 1) & mask;
        }
    }

    /// Igualdad de contenido.
    pub fn str_eq(&mut self, a: StrId, b: StrId) -> bool {
        if a == b {
            return true;
        }
        if self.str_len(a) != self.str_len(b) || (self.is_key(a) && self.is_key(b)) {
            return false;
        }
        self.flatten(a);
        self.flatten(b);
        self.strs.items[a.0 as usize] == self.strs.items[b.0 as usize]
    }
    /// Cadena de una unidad; las Latin1 se comparten.
    pub fn char_str(&mut self, c: u16) -> StrId {
        if c >= 256 {
            return self.alloc_str(Str::from_u16(&[c]));
        }
        let id = self.chars[c as usize];
        if id.0 != u32::MAX {
            return id;
        }
        let id = self.intern(Str::from_l1(&[c as u8]));
        self.chars[c as usize] = id;
        id
    }
    /// Caracter `i` como cadena, o EMPTY si esta fuera de rango.
    pub fn char_at(&mut self, s: StrId, i: usize) -> Value {
        self.flatten(s);
        match self.strs.items[s.0 as usize].at(i) {
            Some(c) => Value::str(self.char_str(c)),
            None => Value::EMPTY,
        }
    }
    #[inline]
    pub fn truthy(&self, v: Value) -> bool {
        match v {
            Value::TRUE => true,
            Value::FALSE | Value::UNDEFINED | Value::NULL => false,
            _ => self.truthy_slow(v),
        }
    }
    fn truthy_slow(&self, v: Value) -> bool {
        match v.v() {
            V::Bool(b) => b,
            V::Num(n) => n != 0.0 && !n.is_nan(),
            V::Undef | V::Null | V::Empty => false,
            V::Str(s) => self.str_len(s) > 0,
            V::Big(b) => !self.bigs.items[b.0 as usize].is_zero(),
            V::Obj(o) => self.obj(o).flags & oflags::HTMLDDA == 0,
            V::Sym(_) | V::Cell(_) => true,
        }
    }
    /// Elemento de un array denso o typed array; EMPTY si hace falta el camino general.
    #[inline]
    pub fn elem(&self, o: ObjId, i: usize) -> Value {
        let x = self.obj(o);
        match &x.kind {
            Kind::Array(e) => e.get(i).copied().unwrap_or(Value::EMPTY),
            Kind::Typed(t) => self.typed_elem(t, i),
            _ => Value::EMPTY,
        }
    }
    fn typed_elem(&self, t: &TypedData, i: usize) -> Value {
        let (Some(n), Kind::Buffer(b)) = (t.length, &self.obj(t.buffer).kind) else { return Value::EMPTY };
        if i >= n || b.detached {
            return Value::EMPTY;
        }
        let d = &b.data[..];
        fn at<const N: usize>(d: &[u8], off: usize, i: usize) -> Option<[u8; N]> {
            let a = off + i * N;
            d.get(a..a + N)?.try_into().ok()
        }
        let v = match t.kind {
            TKind::U8 | TKind::U8C => at(d, t.offset, i).map(|b: [u8; 1]| b[0] as f64),
            TKind::I8 => at(d, t.offset, i).map(|b: [u8; 1]| b[0] as i8 as f64),
            TKind::I16 => at(d, t.offset, i).map(|b| i16::from_le_bytes(b) as f64),
            TKind::U16 => at(d, t.offset, i).map(|b| u16::from_le_bytes(b) as f64),
            TKind::I32 => at(d, t.offset, i).map(|b| i32::from_le_bytes(b) as f64),
            TKind::U32 => at(d, t.offset, i).map(|b| u32::from_le_bytes(b) as f64),
            TKind::F32 => at(d, t.offset, i).map(|b| f32::from_le_bytes(b) as f64),
            TKind::F64 => at(d, t.offset, i).map(f64::from_le_bytes),
            TKind::F16 => at(d, t.offset, i).map(|b| crate::numconv::f16_to_f64(u16::from_le_bytes(b))),
            TKind::I64 | TKind::U64 => None,
        };
        v.map_or(Value::EMPTY, Value::number)
    }
    /// Escribe un elemento por el camino rapido, si es posible. `grow` es el prototipo de
    /// los arrays corrientes si ni el ni los suyos tienen propiedades de indice.
    #[inline]
    pub fn put_elem(&mut self, o: ObjId, i: usize, v: Value, grow: ProtoRef) -> bool {
        // Guardar un numero no crea referencias: la barrera solo hace falta con valores del heap.
        if v.is_heap() {
            self.objs.set_dirty(o.0);
        }
        let x = &mut self.objs.items[o.0 as usize];
        match &mut x.kind {
            Kind::Array(elems) => {
                if let Some(e) = elems.get_mut(i)
                    && !e.is_empty()
                {
                    *e = v;
                    return true;
                }
                // Anadir al final de un array denso.
                grow == x.proto && i == elems.len() && x.flags & oflags::EXTENSIBLE != 0 && self.push_elem(o, v)
            }
            Kind::Typed(t) => match v.as_number() {
                Some(n) => {
                    let t = **t;
                    self.put_typed(t, i, n)
                }
                None => false,
            },
            _ => false,
        }
    }
    fn put_typed(&mut self, t: TypedData, i: usize, n: f64) -> bool {
        let (Some(len), Kind::Buffer(b)) = (t.length, &mut self.objs.items[t.buffer.0 as usize].kind) else { return false };
        if i >= len || b.detached {
            return false;
        }
        let size = t.kind.size();
        let a = t.offset + i * size;
        let Some(d) = b.data.get_mut(a..a + size) else { return false };
        let int = crate::numconv::to_int32(n);
        match t.kind {
            TKind::U8 | TKind::I8 => d[0] = int as u8,
            TKind::I16 | TKind::U16 => d.copy_from_slice(&(int as u16).to_le_bytes()),
            TKind::I32 | TKind::U32 => d.copy_from_slice(&int.to_le_bytes()),
            // Los NaN se guardan siempre con la misma representacion.
            TKind::F32 => d.copy_from_slice(&(if n.is_nan() { f32::NAN } else { n as f32 }).to_le_bytes()),
            TKind::F64 => d.copy_from_slice(&(if n.is_nan() { f64::NAN } else { n }).to_le_bytes()),
            TKind::F16 => d.copy_from_slice(&crate::numconv::f64_to_f16(n).to_le_bytes()),
            _ => return false,
        }
        true
    }
    /// Escribe el elemento `i` de un array creado con su longitud final que se llena en
    /// orden; false si requiere el camino general.
    pub fn fill_elem(&mut self, o: ObjId, i: usize, v: Value) -> bool {
        if v.is_heap() {
            self.objs.set_dirty(o.0);
        }
        let x = &mut self.objs.items[o.0 as usize];
        if i >= x.len as usize || x.flags & (oflags::SPARSE | oflags::EXTENSIBLE) != oflags::EXTENSIBLE {
            return false;
        }
        let len = x.len as usize;
        let Kind::Array(elems) = &mut x.kind else { return false };
        if elems.len() != i {
            return false;
        }
        if i == elems.capacity() {
            // La longitud la elige el script: se reserva a medida que se llena.
            let add = i.clamp(8, 1 << 16).min(len - i);
            elems.reserve_exact(add);
            elems.push(v);
            self.charge(add * 8);
            return true;
        }
        elems.push(v);
        true
    }
    /// Anade a `dst` los elementos de `src`, que no tiene huecos, copiandolos de una vez. `false`
    /// (sin hacer nada) si `dst` no es un array denso que los admita.
    pub(crate) fn extend_array(&mut self, dst: ObjId, src: ObjId) -> bool {
        let n = self.objs.items[src.0 as usize].elems().len();
        let x = &mut self.objs.items[dst.0 as usize];
        let Kind::Array(elems) = &mut x.kind else { return false };
        if dst == src || elems.len() != x.len as usize || x.flags & (oflags::SPARSE | oflags::LEN_RO) != 0 || x.len as usize + n >= u32::MAX as usize {
            return false;
        }
        let mut elems = std::mem::take(elems);
        let before = elems.capacity();
        if before == 0 && (1..=POOLED).contains(&n) {
            elems = self.values(n);
        } else {
            elems.reserve(n);
            self.charge((elems.capacity() - before) * 8);
        }
        elems.extend_from_slice(self.objs.items[src.0 as usize].elems());
        self.objs.set_dirty(dst.0);
        let x = &mut self.objs.items[dst.0 as usize];
        x.len = elems.len() as u32;
        x.kind = Kind::Array(elems);
        true
    }
    /// Anade al final de un array denso; false si requiere el camino general.
    #[inline]
    pub fn push_elem(&mut self, o: ObjId, v: Value) -> bool {
        if v.is_heap() {
            self.objs.set_dirty(o.0);
        }
        let x = &mut self.objs.items[o.0 as usize];
        let Kind::Array(elems) = &mut x.kind else { return false };
        if elems.len() != x.len as usize || x.flags & (oflags::SPARSE | oflags::LEN_RO) != 0 || x.len >= u32::MAX - 1 {
            return false;
        }
        if elems.len() == elems.capacity() {
            let add = elems.len().max(POOLED);
            let first = elems.capacity() == 0;
            // Un vector de la reserva ya cuenta; lo demas se carga por capacidad.
            let new = if first { self.pool.pop() } else { None };
            if new.is_none() && !self.charge(add * 8) {
                return false;
            }
            let Kind::Array(elems) = &mut self.objs.items[o.0 as usize].kind else { return false };
            if first {
                *elems = new.unwrap_or_else(|| Vec::with_capacity(add));
            } else {
                elems.reserve_exact(add);
            }
            elems.push(v);
        } else {
            elems.push(v);
        }
        let x = &mut self.objs.items[o.0 as usize];
        x.len += 1;
        true
    }

    // ---- shapes ----
    #[inline]
    pub fn is_dict(&self, s: ShapeId) -> bool {
        self.shapes.items[s.0 as usize].dict.is_some()
    }
    /// Conjunto de la forma, el prototipo y la clave: objetos sin propiedades propias de
    /// clases distintas comparten forma y solo los distingue el prototipo.
    #[inline(always)]
    fn mega_slot(shape: ShapeId, proto: ProtoRef, key: PropKey) -> usize {
        let kh = match key {
            PropKey::Str(s) => s.0,
            PropKey::Sym(s) => s.0.wrapping_mul(31) ^ 0x5555,
            PropKey::Index(i) => i ^ 0xAAAA,
        };
        let ph = proto.as_obj().map_or(0, |o| o.0).wrapping_mul(0xC2B2_AE35);
        // Dos entradas por conjunto, contiguas.
        (shape.0.wrapping_mul(0x9E37_79B1) ^ kh.wrapping_mul(0x85EB_CA6B) ^ ph) as usize >> 9 & (MEGA_SIZE - 2)
    }
    /// Lectura de `key` en el objeto `o` por el cache comun, con la entrada usada: EMPTY si no
    /// hay entrada valida.
    #[inline]
    pub fn mega_get(&self, o: ObjId, key: PropKey) -> (Value, Mega) {
        let x = &self.objs.items[o.0 as usize];
        let i = Self::mega_slot(x.shape, x.proto, key);
        let Some(&(mut e)) = self.mega.get(i) else { return (Value::EMPTY, NO_MEGA) };
        let hit = |e: &Mega| e.shape == x.shape && e.key == key && e.proto == x.proto && e.kind.reads();
        if !hit(&e) {
            e = self.mega[i + 1];
            if !hit(&e) {
                return (Value::EMPTY, e);
            }
        }
        let v = match e.kind {
            IcKind::Own | IcKind::OwnRw => x.slots[e.slot as usize],
            IcKind::Proto if e.epoch == self.epoch_of(key) => self.objs.items[e.holder.0 as usize].slots[e.slot as usize],
            IcKind::Absent if e.epoch == self.epoch_of(key) => Value::UNDEFINED,
            _ => Value::EMPTY,
        };
        (v, e)
    }
    /// Entrada de escritura (`OwnRw` o `Add`) del cache comun para `key` en `o`.
    #[inline]
    pub fn mega_w_get(&self, o: ObjId, key: PropKey) -> Option<Mega> {
        let x = &self.objs.items[o.0 as usize];
        let i = Self::mega_slot(x.shape, x.proto, key) ^ 2;
        let hit = |e: &Mega| e.shape == x.shape && e.key == key && e.proto == x.proto && e.kind.writes();
        let e = *self.mega.get(i)?;
        if hit(&e) {
            return Some(e);
        }
        let e = self.mega[i + 1];
        hit(&e).then_some(e)
    }
    /// Las escrituras van en otro conjunto que las lecturas de la misma clave.
    pub fn mega_w_put(&mut self, e: Mega) {
        self.mega_insert(Self::mega_slot(e.shape, e.proto, e.key) ^ 2, e);
    }
    pub fn mega_put(&mut self, e: Mega) {
        self.mega_insert(Self::mega_slot(e.shape, e.proto, e.key), e);
    }
    fn mega_insert(&mut self, i: usize, e: Mega) {
        if self.mega.is_empty() {
            self.mega = vec![NO_MEGA; MEGA_SIZE];
            self.charge(MEGA_SIZE * size_of::<Mega>());
        }
        // La entrada nueva va delante; la anterior pasa a la segunda si era de otra clave.
        let old = self.mega[i];
        if old.shape != e.shape || old.key != e.key || old.proto != e.proto {
            self.mega[i + 1] = old;
        }
        self.mega[i] = e;
    }

    /// Invalida los caches de la clave `key` si alguno depende de `o`.
    #[inline]
    pub fn touch(&mut self, o: ObjId, key: PropKey) {
        if self.objs.items[o.0 as usize].flags & oflags::WATCHED != 0 {
            self.bump(key);
        }
    }
    /// Invalida los caches de cualquier clave si alguno depende de `o` (cambio de prototipo).
    pub fn touch_all(&mut self, o: ObjId) {
        if self.objs.items[o.0 as usize].flags & oflags::WATCHED != 0 {
            self.bump_all();
        }
    }
    #[inline]
    pub fn bump(&mut self, key: PropKey) {
        let e = &mut self.epochs[key_bucket(key) as usize];
        *e = e.wrapping_add(1);
    }
    /// Intercambia el contenido de dos objetos (ver `window.rs`).
    pub fn exchange(&mut self, a: ObjId, b: ObjId) {
        self.objs.items.swap(a.0 as usize, b.0 as usize);
        // Cada uno puede guardar ahora referencias a objetos nuevos.
        self.dirty(a);
        self.dirty(b);
        self.bump_all();
    }
    pub fn bump_all(&mut self) {
        for e in self.epochs.iter_mut() {
            *e = e.wrapping_add(1);
        }
    }
    /// Version vigente de la clave.
    #[inline(always)]
    pub fn epoch_of(&self, key: PropKey) -> u32 {
        self.epochs[key_bucket(key) as usize]
    }
    /// La entrada sigue vigente para su grupo de claves.
    #[inline(always)]
    pub fn ic_valid(&self, ic: &Ic) -> bool {
        self.epochs.get(ic.bucket as usize) == Some(&ic.epoch)
    }
    /// Busca una propiedad propia: (ranura, atributos).
    #[inline]
    pub fn lookup(&mut self, shape: ShapeId, key: PropKey) -> Option<(u32, u8)> {
        let sh = &self.shapes.items[shape.0 as usize];
        if sh.count == 0 {
            return None;
        }
        if let Some(d) = &sh.dict {
            return d.map.get(&key).map(|e| (e.0, e.1));
        }
        let kh = match key {
            PropKey::Str(s) => s.0,
            PropKey::Sym(s) => s.0.wrapping_mul(31) ^ 0x5555,
            PropKey::Index(i) => i ^ 0xAAAA,
        };
        let h = (shape.0.wrapping_mul(0x9E37_79B1) ^ kh.wrapping_mul(0x85EB_CA6B)) as usize >> 7 & (CACHE_SIZE - 1);
        let c = self.cache[h];
        if c.0 == shape && c.1 == key {
            return (c.2 != ABSENT).then_some((c.2, c.3));
        }
        let r = self.lookup_slow(shape, key);
        self.cache[h] = (shape, key, r.map_or(ABSENT, |x| x.0), r.map_or(0, |x| x.1));
        r
    }
    fn lookup_slow(&mut self, shape: ShapeId, key: PropKey) -> Option<(u32, u8)> {
        let sh = &self.shapes.items[shape.0 as usize];
        if let Some(t) = &sh.table {
            return t.get(&key).copied();
        }
        if sh.count > 8 {
            let mut t: IdMap<PropKey, (u32, u8)> = IdMap::with_capacity_and_hasher(sh.count as usize, Default::default());
            let mut s = shape;
            while s != ROOT_SHAPE {
                let x = &self.shapes.items[s.0 as usize];
                if let Some(k) = x.key {
                    t.insert(k, (x.count - 1, x.attrs));
                }
                s = x.parent;
            }
            let r = t.get(&key).copied();
            self.charge(t.len() * 24 + 32);
            self.shapes.items[shape.0 as usize].table = Some(Box::new(t));
            return r;
        }
        let mut s = shape;
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            if x.key == Some(key) {
                return Some((x.count - 1, x.attrs));
            }
            s = x.parent;
        }
        None
    }
    fn to_dict(&mut self, o: ObjId) {
        let shape = self.objs.items[o.0 as usize].shape;
        if self.shapes.items[shape.0 as usize].dict.is_some() {
            return;
        }
        let keys = self.shape_keys(shape);
        let mut d = DictTable::default();
        for (i, (k, a)) in keys.into_iter().enumerate() {
            d.map.insert(k, (i as u32, a, i as u32));
            d.order.push(Some(k));
        }
        d.nslots = d.order.len() as u32;
        self.charge(d.order.len() * 48 + 96);
        let count = d.order.len() as u32;
        let id = self.alloc_shape(Shape { count, dict: Some(Box::new(d)), ..Shape::default() });
        self.objs.items[o.0 as usize].shape = ShapeId(id);
    }
    /// Da a `o` una forma suya que ninguna entrada de cache nombra: las que habia sobre `o` dejan
    /// de coincidir.
    pub fn unshare(&mut self, o: ObjId) {
        self.to_dict(o);
        self.renew_dict(o);
    }
    /// Antes de cambiar la estructura de un diccionario que nombra alguna entrada de cache, le
    /// da una forma nueva: asi esas entradas dejan de coincidir, como con las formas compartidas.
    /// La vieja queda sin objetos y se libera en la siguiente recoleccion.
    fn renew_dict(&mut self, o: ObjId) {
        let old = self.objs.items[o.0 as usize].shape;
        if !self.shapes.items[old.0 as usize].dict.as_ref().is_some_and(|d| d.observed) {
            return;
        }
        let mut sh = std::mem::take(&mut self.shapes.items[old.0 as usize]);
        if let Some(d) = &mut sh.dict {
            d.observed = false;
        }
        let id = self.alloc_shape(sh);
        self.charge(96);
        self.objs.items[o.0 as usize].shape = ShapeId(id);
    }
    /// Una entrada de cache va a nombrar la forma `s`.
    #[inline]
    pub fn observe(&mut self, s: ShapeId) {
        if let Some(d) = &mut self.shapes.items[s.0 as usize].dict {
            d.observed = true;
        }
    }
    fn shape_keys(&self, shape: ShapeId) -> Vec<(PropKey, u8)> {
        let sh = &self.shapes.items[shape.0 as usize];
        if let Some(d) = &sh.dict {
            return d.order.iter().flatten().map(|k| (*k, d.map.get(k).map_or(0, |e| e.1))).collect();
        }
        let mut v = Vec::with_capacity(sh.count as usize);
        let mut s = shape;
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            if let Some(k) = x.key {
                v.push((k, x.attrs));
            }
            s = x.parent;
        }
        v.reverse();
        v
    }
    /// Las claves de cadena de una forma compartida (no un diccionario), en orden de insercion y
    /// pidiendo memoria una vez.
    pub(crate) fn shared_string_keys(&self, shape: ShapeId, only_enum: bool) -> Vec<PropKey> {
        let mut v = Vec::with_capacity(self.shapes.items[shape.0 as usize].count as usize);
        let mut s = shape;
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            if let Some(k @ PropKey::Str(_)) = x.key
                && (!only_enum || x.attrs & A_E != 0)
            {
                v.push(k);
            }
            s = x.parent;
        }
        v.reverse();
        v
    }
    /// Como [`Heap::own_shape_keys`], con la ranura donde esta cada una: quien las recorre todas
    /// no tiene que buscarlas despues, ni hace que se indexe la forma.
    pub(crate) fn own_shape_slots(&self, o: ObjId) -> Vec<(PropKey, u8, u32)> {
        let shape = self.objs.items[o.0 as usize].shape;
        let sh = &self.shapes.items[shape.0 as usize];
        if let Some(d) = &sh.dict {
            return d.order.iter().flatten().filter_map(|k| d.map.get(k).map(|e| (*k, e.1, e.0))).collect();
        }
        let mut v = Vec::with_capacity(sh.count as usize);
        let mut s = shape;
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            if let Some(k) = x.key {
                v.push((k, x.attrs, x.count - 1));
            }
            s = x.parent;
        }
        v.reverse();
        v
    }
    /// Cuantas propiedades tiene un objeto corriente cuyas propiedades, `max` como mucho, son
    /// todas de datos, con nombre y con los atributos de una asignacion: su forma vale para una copia.
    pub(crate) fn plain_data_shape(&self, o: ObjId, max: usize) -> Option<usize> {
        let ob = self.obj(o);
        let sh = &self.shapes.items[ob.shape.0 as usize];
        if !matches!(ob.kind, Kind::Plain) || sh.dict.is_some() || sh.count as usize > max {
            return None;
        }
        let mut s = ob.shape;
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            if x.attrs != A_WEC && x.key.is_some() || matches!(x.key, Some(PropKey::Index(_))) {
                return None;
            }
            s = x.parent;
        }
        Some(sh.count as usize)
    }
    /// Si alguna clave de la forma compartida `shape` cumple `test`.
    pub(crate) fn shape_chain_any(&mut self, shape: ShapeId, mut test: impl FnMut(&mut Heap, PropKey) -> bool) -> bool {
        let mut s = shape;
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            let (key, parent) = (x.key, x.parent);
            if key.is_some_and(|k| test(self, k)) {
                return true;
            }
            s = parent;
        }
        false
    }
    /// Da a `dst`, vacio, la forma de `src` y una copia de sus `n` ranuras (ver
    /// [`Heap::plain_data_shape`]).
    pub(crate) fn share_shape(&mut self, dst: ObjId, src: ObjId, n: usize) {
        // Un literal con mas claves (`{ ...o, k }`) ya trae sitio: se usa si cabe. Si no, y los
        // de esta forma se han ampliado alguna vez, con una ranura mas: en vez de doblar despues.
        let mut slots = std::mem::take(&mut self.obj_mut(dst).slots);
        if slots.capacity() < n {
            let sh = &self.shapes.items[self.objs.items[src.0 as usize].shape.0 as usize];
            let more = slots.bytes() > 0 && (!sh.trans.is_empty() || sh.trans_map.is_some());
            if slots.bytes() == SPARE_BYTES {
                self.spare.push(slots.take_more());
            }
            slots = self.slots(n + more as usize);
        }
        let from = &self.objs.items[src.0 as usize];
        slots.copy_from(&from.slots);
        let shape = from.shape;
        let b = self.obj_mut(dst);
        b.shape = shape;
        b.slots = slots;
    }
    /// Claves y ranuras de un objeto corriente con forma compartida y solo propiedades de
    /// datos con nombre: permite copiarlo sin ejecutar codigo. La ranura es la posicion.
    pub fn plain_props(&self, o: ObjId) -> Option<Vec<(PropKey, u8)>> {
        let ob = self.obj(o);
        if !matches!(ob.kind, Kind::Plain) || self.is_dict(ob.shape) {
            return None;
        }
        let keys = self.shape_keys(ob.shape);
        keys.iter().all(|(k, a)| a & A_ACC == 0 && !matches!(k, PropKey::Index(_))).then_some(keys)
    }
    /// El objeto tiene alguna propiedad propia enumerable con nombre o indice.
    pub fn any_enumerable(&self, o: ObjId) -> bool {
        let ob = self.obj(o);
        if !ob.elems().is_empty() || matches!(ob.kind, Kind::Typed(_) | Kind::Prim(_)) {
            return true;
        }
        let test = |k: &PropKey, a: u8| a & A_E != 0 && !matches!(k, PropKey::Sym(_));
        let mut s = ob.shape;
        if let Some(d) = &self.shapes.items[s.0 as usize].dict {
            return d.map.iter().any(|(k, e)| test(k, e.1));
        }
        while s != ROOT_SHAPE {
            let x = &self.shapes.items[s.0 as usize];
            if x.key.is_some_and(|k| test(&k, x.attrs)) {
                return true;
            }
            s = x.parent;
        }
        false
    }
    /// Clave que se anadio por ultima vez a un objeto con esta forma.
    pub fn next_key(&self, shape: ShapeId) -> Option<PropKey> {
        self.shapes.items[shape.0 as usize].trans.last().map(|t| t.0)
    }
    /// Claves propias en orden de insercion.
    pub fn own_shape_keys(&self, o: ObjId) -> Vec<(PropKey, u8)> {
        self.shape_keys(self.objs.items[o.0 as usize].shape)
    }
    /// Cambia los atributos de todas las propiedades segun `attrs`. Con una forma compartida se
    /// rehace por las transiciones desde `scratch`, un objeto vacio, sin pasar a diccionario.
    pub fn retag(&mut self, o: ObjId, scratch: ObjId, attrs: &[(PropKey, u8)]) {
        let keys = self.own_shape_keys(o);
        let dict = self.shapes.items[self.objs.items[o.0 as usize].shape.0 as usize].dict.is_some();
        if !dict {
            for &(key, old) in &keys {
                let new = attrs.iter().find(|a| a.0 == key).map_or(old, |a| a.1);
                self.add_prop(scratch, key, new, Value::UNDEFINED);
            }
            let shape = self.objs.items[scratch.0 as usize].shape;
            if self.shapes.items[shape.0 as usize].dict.is_none() {
                self.objs.set_dirty(o.0);
                for &(key, _) in attrs {
                    self.touch(o, key);
                }
                self.objs.items[o.0 as usize].shape = shape;
                return;
            }
        }
        for &(key, new) in attrs {
            self.set_attrs(o, key, new);
        }
    }
    /// Pone las propiedades de `o` en el orden de `keys`, que son las suyas. Con una forma
    /// compartida se rehace por las transiciones desde `scratch`, un objeto vacio.
    pub fn reorder(&mut self, o: ObjId, scratch: ObjId, keys: &[PropKey]) {
        for &key in keys {
            self.touch(o, key);
        }
        self.objs.set_dirty(o.0);
        let shape = self.objs.items[o.0 as usize].shape;
        if self.shapes.items[shape.0 as usize].dict.is_none() {
            for &key in keys {
                let Some((slot, attrs)) = self.lookup(shape, key) else { continue };
                let v = self.objs.items[o.0 as usize].slots.get(slot as usize).copied().unwrap_or(Value::UNDEFINED);
                self.add_prop(scratch, key, attrs, v);
            }
            let new = self.objs.items[scratch.0 as usize].shape;
            let slots = std::mem::take(&mut self.objs.items[scratch.0 as usize].slots);
            self.objs.items[scratch.0 as usize].shape = ROOT_SHAPE;
            let ob = &mut self.objs.items[o.0 as usize];
            ob.shape = new;
            ob.slots = slots;
            return;
        }
        self.renew_dict(o);
        let shape = self.objs.items[o.0 as usize].shape;
        if let Some(d) = &mut self.shapes.items[shape.0 as usize].dict {
            d.order.clear();
            for &key in keys {
                if let Some(e) = d.map.get_mut(&key) {
                    e.2 = d.order.len() as u32;
                    d.order.push(Some(key));
                }
            }
        }
    }
    /// Anade `key` si la forma del objeto ya tiene esa transicion (una transicion solo existe
    /// para claves que la forma no tiene, asi que no hace falta buscarla antes). `false` si no
    /// la tiene: entonces no cambia nada.
    #[inline]
    pub fn add_by_transition(&mut self, o: ObjId, key: PropKey, attrs: u8, v: Value) -> bool {
        let shape = self.objs.items[o.0 as usize].shape;
        let sh = &self.shapes.items[shape.0 as usize];
        // Las de diccionario no tienen transiciones (`add_prop` solo las crea en las compartidas).
        let found = match &sh.trans_map {
            Some(m) => m.get(&(key, attrs)).copied(),
            None => sh.trans.iter().find(|t| t.0 == key && t.1 == attrs).map(|t| t.2),
        };
        let Some(next) = found else { return false };
        self.objs.set_dirty(o.0);
        self.touch(o, key);
        let ob = &mut self.objs.items[o.0 as usize];
        ob.shape = next;
        let grown = ob.slots.push(&mut self.spare, v);
        if grown != 0 {
            self.charge(grown);
        }
        true
    }
    /// Anade una propiedad que no existe.
    pub fn add_prop(&mut self, o: ObjId, key: PropKey, attrs: u8, v: Value) {
        // Tambien sin valor del heap: la clave puede ser nueva y el diccionario cambia.
        self.objs.set_dirty(o.0);
        self.touch(o, key);
        let shape = self.objs.items[o.0 as usize].shape;
        let sh = &self.shapes.items[shape.0 as usize];
        let shared = sh.dict.is_none()
            && sh.count < DICT_THRESHOLD
            && !matches!(key, PropKey::Index(_))
            && (sh.trans.len() < 8 || sh.trans_map.as_ref().is_none_or(|m| m.len() < MAX_TRANSITIONS));
        if shared {
            let found = match &sh.trans_map {
                Some(m) => m.get(&(key, attrs)).copied(),
                None => sh.trans.iter().find(|t| t.0 == key && t.1 == attrs).map(|t| t.2),
            };
            let next = match found {
                Some(n) => n,
                None => {
                    let count = sh.count + 1;
                    let n = ShapeId(self.alloc_shape(Shape { parent: shape, key: Some(key), attrs, count, ..Shape::default() }));
                    self.charge(96);
                    let sh = &mut self.shapes.items[shape.0 as usize];
                    if let Some(m) = &mut sh.trans_map {
                        m.insert((key, attrs), n);
                    } else if sh.trans.len() >= 8 {
                        let mut m: IdMap<(PropKey, u8), ShapeId> = sh.trans.drain(..).map(|t| ((t.0, t.1), t.2)).collect();
                        m.insert((key, attrs), n);
                        sh.trans_map = Some(Box::new(m));
                    } else {
                        sh.trans.push((key, attrs, n));
                    }
                    n
                }
            };
            let ob = &mut self.objs.items[o.0 as usize];
            ob.shape = next;
            let grown = ob.slots.push(&mut self.spare, v);
            if grown != 0 {
                self.charge(grown);
            }
            return;
        }
        self.to_dict(o);
        self.renew_dict(o);
        let ob = &mut self.objs.items[o.0 as usize];
        let sh = &mut self.shapes.items[ob.shape.0 as usize];
        sh.count += 1;
        let Some(d) = &mut sh.dict else { return };
        let slot = d.free_slots.pop().unwrap_or_else(|| {
            d.nslots += 1;
            d.nslots - 1
        });
        d.map.insert(key, (slot, attrs, d.order.len() as u32));
        d.order.push(Some(key));
        ob.slots.grow_to(slot as usize + 1);
        ob.slots[slot as usize] = v;
        if matches!(key, PropKey::Index(_)) {
            ob.flags |= oflags::SPARSE;
        }
        self.charge(64);
    }
    pub fn remove_prop(&mut self, o: ObjId, key: PropKey) {
        self.touch(o, key);
        self.to_dict(o);
        self.renew_dict(o);
        let ob = &mut self.objs.items[o.0 as usize];
        let sh = &mut self.shapes.items[ob.shape.0 as usize];
        let Some(d) = &mut sh.dict else { return };
        let Some((slot, _, ord)) = d.map.remove(&key) else { return };
        sh.count -= 1;
        d.order[ord as usize] = None;
        d.free_slots.push(slot);
        ob.slots[slot as usize] = Value::EMPTY;
        // Compacta el orden cuando la mitad son huecos.
        if d.order.len() > 16 && d.order.len() > d.map.len() * 2 {
            d.order.retain(|k| k.is_some());
            for (i, k) in d.order.iter().enumerate() {
                if let Some(e) = k.and_then(|k| d.map.get_mut(&k)) {
                    e.2 = i as u32;
                }
            }
        }
    }
    pub fn set_attrs(&mut self, o: ObjId, key: PropKey, attrs: u8) {
        self.touch(o, key);
        self.to_dict(o);
        self.renew_dict(o);
        let shape = self.objs.items[o.0 as usize].shape;
        if let Some(d) = &mut self.shapes.items[shape.0 as usize].dict
            && let Some(e) = d.map.get_mut(&key)
        {
            e.1 = attrs;
        }
    }

    // ---- reservas ----
    /// Vector vacio con sitio para `n` valores, ya cargado en la cuenta por su capacidad (el de
    /// la reserva ya contaba).
    #[inline]
    pub fn values(&mut self, n: usize) -> Vec<Value> {
        if (1..=POOLED).contains(&n) {
            if let Some(p) = self.pool.pop() {
                return p;
            }
            self.charge(POOL_VEC_BYTES);
            return Vec::with_capacity(POOLED);
        }
        self.charge(n * 8);
        Vec::with_capacity(n)
    }
    /// Ranuras vacias con sitio para `n`, ya cargadas en la cuenta (el bloque de la reserva ya contaba).
    #[inline]
    pub fn slots(&mut self, n: usize) -> Slots {
        if n <= slots::INLINE {
            return Slots::default();
        }
        if n <= slots::INLINE + SPARE
            && let Some(m) = self.spare.pop()
        {
            return Slots::with(m);
        }
        let s = Slots::with(ThinVec::with_capacity((n - slots::INLINE).max(SPARE)));
        self.charge(s.bytes());
        s
    }
    /// La caja para una promesa nueva.
    #[inline]
    pub(crate) fn promise_box(&mut self) -> Box<PromiseData> {
        self.boxes.promises.pop().unwrap_or_default()
    }
    /// La caja para una corrutina nueva: la de una liberada conserva el sitio de sus registros.
    #[inline]
    pub(crate) fn gen_box(&mut self, mut data: GenData) -> Box<GenData> {
        match self.boxes.gens.pop() {
            Some(mut b) => {
                data.regs = std::mem::take(&mut b.regs);
                *b = data;
                b
            }
            None => Box::new(data),
        }
    }
    /// Libera lo reservado para acelerar asignaciones futuras y lo que se puede rehacer.
    /// Se llama justo despues de recolectar.
    pub fn trim(&mut self) {
        let mut freed = self.pool.len() * POOL_VEC_BYTES + self.spare.len() * SPARE_BYTES + self.boxes.bytes();
        self.pool = Vec::new();
        self.spare = Vec::new();
        self.boxes = Boxes::default();
        // Las formas intermedias de un objeto que crece propiedad a propiedad guardan cada
        // una su tabla de busqueda; la que vuelva a hacer falta se reconstruye.
        for s in &mut self.shapes.items {
            freed += s.table.take().map_or(0, |t| t.len() * 24 + 32);
            s.trans.shrink_to_fit();
        }
        self.objs.trim();
        self.strs.trim();
        self.cells.trim();
        self.shapes.trim();
        self.codes.trim();
        self.syms.trim();
        self.bigs.trim();
        self.str_flags.truncate(self.strs.items.len());
        self.str_flags.shrink_to_fit();
        self.intern.shrink_to_fit();
        self.bytes = self.bytes.saturating_sub(freed);
    }
    fn alloc_shape(&mut self, s: Shape) -> u32 {
        let id = self.shapes.alloc(s);
        self.young_shapes.push(id);
        id
    }
    pub fn alloc_obj(&mut self, mut o: Object) -> ObjId {
        let weak = match o.kind {
            Kind::Proxy(..) | Kind::Namespace(_) => {
                o.shape = EXOTIC_SHAPE;
                false
            }
            Kind::Typed(_) => {
                o.shape = TYPED_SHAPE;
                false
            }
            Kind::WeakMap(_) | Kind::WeakSet(_) | Kind::WeakRef(_) | Kind::Finalizer(_) => true,
            _ => false,
        };
        self.charge(64);
        o.realm = self.realm;
        let id = ObjId(self.objs.alloc(o));
        if weak {
            self.weak_all.push(id);
        }
        id
    }
    pub fn alloc_cell(&mut self, a: Value, b: Value) -> CellId {
        self.charge(16);
        CellId(self.cells.alloc(CellData(a, b)))
    }
    pub fn alloc_sym(&mut self, s: Symbol) -> SymId {
        self.charge(16);
        let id = self.syms.alloc(s);
        self.young_syms.push(id);
        SymId(id)
    }
    pub fn alloc_big(&mut self, b: Big) -> BigId {
        self.charge(big_bytes(&b));
        BigId(self.bigs.alloc(b))
    }
    pub fn alloc_code(&mut self, c: Rc<Code>) -> CodeId {
        self.charge(c.bytes());
        let id = self.codes.alloc(Some(c));
        self.young_codes.push(id);
        CodeId(id)
    }
    pub fn replace_code(&mut self, id: CodeId, c: Rc<Code>) {
        self.charge(c.bytes());
        self.codes.items[id.0 as usize] = Some(c);
        self.young_codes.push(id.0);
    }
    #[inline]
    pub fn obj(&self, o: ObjId) -> &Object {
        #[cfg(debug_assertions)]
        self.check_live(&self.objs, o.0, "objeto");
        &self.objs.items[o.0 as usize]
    }
    #[inline]
    pub fn func(&self, o: ObjId) -> Option<&Rc<FuncData>> {
        match &self.obj(o).kind {
            Kind::Func(d) => Some(d),
            _ => None,
        }
    }
    /// Objeto `home` de un metodo (para `super`), en sus datos propios: los compartidos se copian.
    /// Un solo sitio para los dos bucles del interprete.
    pub fn set_home(&mut self, f: Value, home: Value) {
        if let Some(fo) = f.as_obj()
            && let Some(fd) = self.func_own(fo)
        {
            fd.home.set(home);
            self.remember(home);
        }
    }
    /// [`Self::func`] para cambiarla: si sus datos son compartidos con otras funciones, antes
    /// se copian (solo se comparten los de funciones sin capturas, sin `home` ni clase).
    #[inline(never)]
    pub fn func_own(&mut self, o: ObjId) -> Option<&FuncData> {
        let Kind::Func(d) = &mut self.objs.items[o.0 as usize].kind else { return None };
        if Rc::strong_count(d) > 1 {
            let copy = FuncData { code: d.code.clone(), code_id: d.code_id, upvals: d.upvals.clone(), home: d.home.clone(), class: Default::default() };
            debug_assert!(d.class.get().is_none());
            *d = Rc::new(copy);
        }
        Some(&**d)
    }
    #[inline]
    pub fn obj_mut(&mut self, o: ObjId) -> &mut Object {
        #[cfg(debug_assertions)]
        self.check_live(&self.objs, o.0, "objeto");
        self.objs.set_dirty(o.0);
        &mut self.objs.items[o.0 as usize]
    }
    /// Barrera de escritura de los accesos directos a `objs.items`.
    #[inline(always)]
    pub fn dirty(&mut self, o: ObjId) {
        self.objs.set_dirty(o.0);
    }
    /// Barrera de escritura de lo que se guarda sin pasar por un objeto o una celda.
    #[inline]
    pub fn remember(&mut self, v: Value) {
        if v.is_heap() {
            self.remembered.push(v);
        }
    }
    #[inline]
    pub fn cell(&self, c: CellId) -> Value {
        self.cells.items[c.0 as usize].0
    }
    #[inline]
    pub fn set_cell(&mut self, c: CellId, v: Value) {
        if v.is_heap() {
            self.cells.set_dirty(c.0);
        }
        self.cells.items[c.0 as usize].0 = v;
    }

    // ---- recoleccion ----
    fn marks(&mut self) -> Marks<'_> {
        Marks {
            objs: &mut self.objs.marks,
            strs: &mut self.strs.marks,
            cells: &mut self.cells.marks,
            syms: &mut self.syms.marks,
            bigs: &mut self.bigs.marks,
            codes: &mut self.codes.marks,
            shapes: &mut self.shapes.marks,
            str_items: &self.strs.items,
            sym_items: &self.syms.items,
            shape_items: &self.shapes.items,
            gray: &mut self.gray,
            minor: self.minor,
            old_objs: &self.objs.old,
            old_strs: &self.strs.old,
            old_cells: &self.cells.old,
            old_bigs: &self.bigs.old,
            bytes: &mut self.marked_bytes,
            realms: &mut self.seen_realms,
            #[cfg(debug_assertions)]
            live: self.stress.then(|| [&self.objs.live[..], &self.strs.live, &self.cells.live, &self.syms.live, &self.bigs.live]),
        }
    }
    pub fn mark(&mut self, v: Value) {
        self.marks().value(v);
    }
    pub fn mark_shape(&mut self, s: ShapeId) {
        self.marks().shape(s);
    }
    pub fn mark_reaction(&mut self, r: &Reaction) {
        self.marks().reaction(r);
    }

    /// Los objetos que se quiere saber cuando quedan alcanzados (ninguno: se deja de mirar).
    pub(crate) fn watch(&mut self, objs: impl Iterator<Item = u32>) {
        let mut bits = Vec::new();
        for i in objs {
            let w = i as usize / 64;
            while bits.len() <= w {
                bits.push(0u64);
            }
            bits[w] |= 1 << (i % 64);
        }
        self.watched = bits;
        self.watched_hits.clear();
    }

    /// Los vigilados recorridos desde la ultima llamada (cada uno se recorre una vez por recoleccion).
    pub(crate) fn watched_hits(&mut self) -> std::vec::Drain<'_, u32> {
        self.watched_hits.drain(..)
    }

    pub(crate) fn drain(&mut self) {
        let mut m = Marks {
            objs: &mut self.objs.marks,
            strs: &mut self.strs.marks,
            cells: &mut self.cells.marks,
            syms: &mut self.syms.marks,
            bigs: &mut self.bigs.marks,
            codes: &mut self.codes.marks,
            shapes: &mut self.shapes.marks,
            str_items: &self.strs.items,
            sym_items: &self.syms.items,
            shape_items: &self.shapes.items,
            gray: &mut self.gray,
            minor: self.minor,
            old_objs: &self.objs.old,
            old_strs: &self.strs.old,
            old_cells: &self.cells.old,
            old_bigs: &self.bigs.old,
            bytes: &mut self.marked_bytes,
            realms: &mut self.seen_realms,
            #[cfg(debug_assertions)]
            live: self.stress.then(|| [&self.objs.live[..], &self.strs.live, &self.cells.live, &self.syms.live, &self.bigs.live]),
        };
        while let Some(g) = m.gray.pop() {
            match g {
                Gray::Obj(o) => {
                    if self.watched.get(o.0 as usize / 64).is_some_and(|w| w & (1 << (o.0 % 64)) != 0) {
                        self.watched_hits.push(o.0);
                    }
                    let ob = &self.objs.items[o.0 as usize];
                    m.object(ob);
                    if matches!(ob.kind, Kind::WeakMap(_) | Kind::WeakSet(_) | Kind::WeakRef(_) | Kind::Finalizer(_)) {
                        self.weak.push(o);
                    }
                }
                Gray::Cell(c) => {
                    let d = self.cells.items[c.0 as usize];
                    m.value(d.0);
                    m.value(d.1);
                }
                Gray::Str(s) => {
                    if let Str::Rope(a, b, ..) = self.strs.items[s.0 as usize] {
                        m.value(Value::str(a));
                        m.value(Value::str(b));
                    }
                }
                Gray::Code(c) => {
                    if let Some(code) = &self.codes.items[c.0 as usize] {
                        m.code_body(code, self.epoch);
                    }
                }
            }
        }
    }

    pub(crate) fn is_marked(&self, v: Value) -> bool {
        let m = self.minor;
        match v.v() {
            V::Obj(o) => self.objs.is_marked(o.0) || m && self.objs.is_old(o.0),
            V::Str(s) => self.strs.is_marked(s.0) || m && self.strs.is_old(s.0),
            V::Cell(c) => self.cells.is_marked(c.0) || m && self.cells.is_old(c.0),
            V::Sym(s) => m || self.syms.is_marked(s.0),
            V::Big(b) => self.bigs.is_marked(b.0) || m && self.bigs.is_old(b.0),
            _ => true,
        }
    }

    /// Empieza un ciclo: tras esto se marcan las raices con `mark` y se llama a `finish_gc`.
    pub fn begin_gc(&mut self, minor: bool) {
        self.minor = minor;
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.gray.clear();
        self.weak.clear();
        self.marked_bytes = 0;
        self.seen_realms.fill(0);
        if minor {
            // Pasado el tope se miran enteros: entonces no se toca, para que siga pasado.
            if self.written.len() <= MAX_WRITTEN {
                self.written.sort_unstable();
                self.written.dedup();
            }
            debug_assert!(!self.verify || self.only_written_is_young(), "recolector: algo nuevo en un mapa viejo sin anotar");
            self.seed_minor();
        }
        for i in 0..self.pinned {
            self.strs.mark(i);
        }
        for i in 0..FIXED_SHAPES {
            self.shapes.mark(i);
        }
        for i in 0..self.chars.len() {
            if self.chars[i].0 != u32::MAX {
                self.strs.mark(self.chars[i].0);
            }
        }
    }

    /// Marca todo lo alcanzable desde lo ya marcado (y los efemerones). Puede llamarse varias
    /// veces, anadiendo raices entre medias, antes de `finish_gc`.
    pub fn trace(&mut self) {
        self.drain();
        while self.ephemerons() {
            self.drain();
        }
    }

    /// Efemerones: el valor de un WeakMap vive solo si vive su clave. Sigue las cadenas hasta el
    /// final (el valor de una entrada lleva a la clave de otra, o a otro mapa): cada clave aun sin
    /// alcanzar se anota y se ve al recorrerla (`watched`), sin volver a leer los mapas. `true` si ha
    /// marcado algo. Las claves simbolo, y lo que no quepa en las notas, quedan para otra llamada.
    pub(crate) fn ephemerons(&mut self) -> bool {
        const END: u32 = u32::MAX;
        // Lo que miran los anfitriones, que se repone al acabar.
        let before = self.watched.clone();
        // Por clave, sus valores, encadenados en `notes`.
        let mut pending: IdMap<u32, u32> = IdMap::default();
        let mut notes: Vec<(Value, u32)> = Vec::new();
        let (mut maps, mut hits, mut fits, mut any) = (0, self.watched_hits.len(), true, false);
        let mut found = Vec::new();
        loop {
            while maps < self.weak.len() {
                if let Kind::WeakMap(m) = &self.objs.items[self.weak[maps].0 as usize].kind {
                    let fresh = self.fresh(self.weak[maps].0);
                    let whole = fresh.is_none().then(|| m.iter().map(|(&k, &v)| (k, v)));
                    let some = fresh.into_iter().flatten().filter_map(|i| Some((self.written[i].1, *m.get(&self.written[i].1)?)));
                    for (k, v) in whole.into_iter().flatten().chain(some) {
                        if !v.is_heap() || self.is_marked(v) {
                            continue;
                        }
                        if self.is_marked(key_value(k)) {
                            found.push(v);
                        } else if fits && k >> 32 == 0 {
                            fits = pending.try_reserve(1).is_ok() && notes.try_reserve(1).is_ok();
                            if fits {
                                let word = k as usize / 64;
                                self.watched.resize(self.watched.len().max(word + 1), 0);
                                self.watched[word] |= 1 << (k % 64);
                                notes.push((v, pending.insert(k as u32, notes.len() as u32).unwrap_or(END)));
                            }
                        }
                    }
                }
                maps += 1;
            }
            while let Some(k) = self.watched_hits.get(hits) {
                hits += 1;
                let mut at = pending.remove(k).unwrap_or(END);
                while at != END {
                    found.push(notes[at as usize].0);
                    at = notes[at as usize].1;
                }
            }
            if found.is_empty() {
                break;
            }
            any = true;
            for v in found.drain(..) {
                self.mark(v);
            }
            self.drain();
        }
        self.watched_hits.retain(|&o| before.get(o as usize / 64).is_some_and(|w| w & (1 << (o % 64)) != 0));
        self.watched = before;
        any
    }

    /// Para cada realm de `want`, si alguno de sus objetos esta marcado.
    pub fn marked_realms(&self, want: &[bool]) -> Vec<bool> {
        // Se anoto al marcar cada objeto.
        (0..want.len()).map(|r| want[r] && self.seen_realms.get(r / 64).is_some_and(|w| w & (1 << (r % 64)) != 0)).collect()
    }

    /// Raices propias de una menor: lo viejo modificado, lo recordado y lo nuevo que no se
    /// libera (formas, codigos, simbolos).
    fn seed_minor(&mut self) {
        let mut gray = std::mem::take(&mut self.gray);
        self.objs.each_dirty_old(|i| gray.push(Gray::Obj(ObjId(i))));
        self.cells.each_dirty_old(|i| gray.push(Gray::Cell(CellId(i))));
        for &c in &self.young_codes {
            gray.push(Gray::Code(CodeId(c)));
        }
        self.gray = gray;
        let shapes = std::mem::take(&mut self.young_shapes);
        let syms = std::mem::take(&mut self.young_syms);
        let remembered = std::mem::take(&mut self.remembered);
        {
            let mut m = self.marks();
            for &s in &shapes {
                if (s as usize) < m.shape_items.len() {
                    m.shape_keys_minor(ShapeId(s));
                }
            }
            for &s in &syms {
                if let Some(d) = m.sym_items.get(s as usize).and_then(|x| x.desc) {
                    m.value(Value::str(d));
                }
            }
            for &v in &remembered {
                m.value(v);
            }
        }
        self.young_shapes = shapes;
        self.young_syms = syms;
        self.remembered = remembered;
    }

    /// Resuelve las colecciones debiles recorridas y deja en `fin_ready` los registros con
    /// valores pendientes.
    fn resolve_weak(&mut self) {
        // El marcado de `weak` se consume aqui; `trace` pudo llamarse antes varias veces.
        for w in std::mem::take(&mut self.weak) {
            let mut kind = std::mem::take(&mut self.objs.items[w.0 as usize].kind);
            match &mut kind {
                Kind::WeakMap(m) | Kind::WeakSet(m) => match self.fresh(w.0) {
                    Some(r) => self.written[r].iter().filter(|x| !self.is_marked(key_value(x.1))).for_each(|x| _ = m.0.remove(&x.1)),
                    None => {
                        let before = m.capacity();
                        m.0.retain(|&k, _| self.is_marked(key_value(k)));
                        // Solo en una completa, que cuenta de nuevo lo que ocupa cada objeto: al
                        // marcarlo, y de ahi se quita lo soltado.
                        if !self.minor {
                            m.shrink();
                            let gone = before.saturating_sub(m.capacity()) * WEAK_ENTRY_BYTES;
                            self.marked_bytes = self.marked_bytes.saturating_sub(gone);
                        }
                    }
                },
                Kind::WeakRef(t) if !self.is_marked(*t) => *t = Value::UNDEFINED,
                Kind::Finalizer(f) => {
                    let before = f.pending.len();
                    let mut changed = false;
                    for c in &mut f.cells {
                        if !self.is_marked(c.0) {
                            f.pending.push(c.1);
                            *c = (Value::EMPTY, Value::UNDEFINED, Value::UNDEFINED);
                            changed = true;
                        } else if !self.is_marked(c.2) {
                            c.2 = Value::UNDEFINED;
                            changed = true;
                        }
                    }
                    if changed {
                        f.compact();
                    }
                    if before == 0 && !f.pending.is_empty() {
                        self.fin_ready.push(w);
                    }
                }
                _ => {}
            }
            self.objs.items[w.0 as usize].kind = kind;
        }
    }

    /// Marcado de una recoleccion menor, tras sus raices.
    pub fn trace_minor(&mut self) {
        self.drain();
        // Todas las colecciones debiles vivas, recorridas o no.
        let mut weak: Vec<ObjId> =
            self.weak_all.iter().copied().filter(|w| self.objs.is_live(w.0) && (self.objs.is_old(w.0) || self.objs.is_marked(w.0))).collect();
        weak.extend_from_slice(&self.weak);
        weak.sort_unstable_by_key(|w| w.0);
        weak.dedup();
        self.weak = weak;
        self.trace();
        self.weak.sort_unstable_by_key(|w| w.0);
        self.weak.dedup();
    }

    /// Termina una recoleccion menor: libera lo nuevo inalcanzable y promociona el resto.
    pub fn finish_minor(&mut self) {
        self.resolve_weak();
        // Cadenas: las internadas que mueren salen de la tabla.
        let mut freed = 0usize;
        let mut dead_keys = Vec::new();
        let flags = &self.str_flags;
        self.strs.sweep_young(|i, s| {
            freed += 24 + s.new_bytes();
            if flags.get(i as usize).is_some_and(|f| f & 2 != 0) {
                dead_keys.push((i, std::mem::take(s)));
            }
        });
        self.names = [None; NAMES];
        for (i, s) in dead_keys {
            freed += 48;
            self.intern.remove(self.intern.hash(s.view()), i);
        }
        self.bigs.sweep_young(|_, b| freed += big_bytes(b));
        let mut dead_cells = 0;
        self.cells.sweep_young(|_, _| dead_cells += 1);
        freed += dead_cells * 16;
        let cap = self.pool_cap.max(pool_cap_for(0, self.young_budget()));
        let (finalize, pool, spare, boxes) = (&mut self.finalize, &mut self.pool, &mut self.spare, &mut self.boxes);
        let mut watched = false;
        let mut iters: Vec<(ObjId, u32)> = Vec::new();
        self.objs.sweep_young_trivial(|i, o| {
            watched |= o.flags & oflags::WATCHED != 0;
            // Lo habitual: un objeto corriente, cuyos huecos vuelven a la reserva.
            if let Kind::Plain = o.kind {
                let bytes = o.slots.bytes();
                freed += 64 + bytes;
                if bytes != 0 {
                    // Lo que pasa a la reserva sigue ocupando memoria.
                    freed -= save_slots(&mut o.slots, spare, pool.len(), cap);
                    // Si no ha pasado, se suelta aqui.
                    drop(o.slots.take_more());
                }
                return true;
            }
            // Lo mismo que cuenta una completa.
            freed += obj_bytes(o);
            match &o.kind {
                Kind::Host(class, data, ..) => finalize.push((*class, *data)),
                Kind::HostFn(f) => finalize.push((u32::MAX, *f as u64)),
                Kind::Iter(it) => {
                    if let Some(t) = it.target.as_obj() {
                        iters.push((t, i));
                    }
                }
                _ => {}
            }
            freed -= save_slots(&mut o.slots, spare, pool.len(), cap);
            if let Kind::Array(v) = &mut o.kind
                && v.capacity() == POOLED
                && has_room(pool.len(), spare.len(), POOL_VEC_BYTES, cap)
            {
                v.clear();
                pool.push(std::mem::take(v));
                // Sigue ocupando memoria: ahora en la reserva.
                freed -= POOL_VEC_BYTES;
            }
            freed -= boxes.keep(&mut o.kind, cap);
            false
        });
        // Un iterador liberado no puede quedarse en su coleccion: su hueco se reutiliza.
        for (t, i) in iters {
            if self.objs.is_live(t.0)
                && let Kind::Map(m) | Kind::Set(m) = &mut self.objs.items[t.0 as usize].kind
            {
                m.iters.retain(|x| x.0 != i);
            }
        }
        // Las entradas de cache que dependen de un objeto vigilado liberado caducan; las de
        // formas siguen valiendo porque las menores no liberan formas.
        if watched {
            self.bump_all();
        }
        let objs = &self.objs;
        self.weak_all.retain(|w| objs.is_live(w.0));
        self.young_shapes.clear();
        self.young_codes.clear();
        self.young_syms.clear();
        self.remembered.clear();
        self.written.clear();
        self.minor = false;
        let young = self.bytes.saturating_sub(self.after_gc);
        self.bytes = self.bytes.saturating_sub(freed);
        // La entera de un trozo puede haberse soltado ahora. (Un hueco repetido en la lista, de un
        // trozo que murio en una completa, solo cuenta de mas hasta la siguiente.)
        for i in self.young_slices.drain(..) {
            if self.strs.is_live(i) {
                let s = &self.strs.items[i as usize];
                self.bytes += s.ext_bytes().saturating_sub(s.new_bytes());
            }
        }
        // Si casi todo sobrevive, el heap esta creciendo y las menores no liberan: se espera a
        // la completa.
        let useless = freed < young / 4;
        self.growing = useless;
        self.after_gc = self.bytes;
        self.minor_at = if useless { usize::MAX } else { self.bytes.saturating_add(self.young_budget()) };
        self.gc_pending = self.stress;
        self.gc_count += 1;
    }

    /// Bytes de objetos nuevos entre recolecciones menores: una fraccion del limite del heap
    /// (el del renderer), entre 1 y 3 MiB, por debajo del margen de la completa.
    pub fn young_budget(&self) -> usize {
        (self.base_limit / 128).clamp(1 << 20, FULL_MARGIN_MAX / 2)
    }

    /// Verificacion: guarda las marcas de la menor y prepara un marcado completo.
    pub fn verify_begin(&mut self) {
        let saved = [
            std::mem::take(&mut self.objs.marks),
            std::mem::take(&mut self.strs.marks),
            std::mem::take(&mut self.cells.marks),
            std::mem::take(&mut self.bigs.marks),
        ];
        self.objs.marks = vec![0; saved[0].len()];
        self.strs.marks = vec![0; saved[1].len()];
        self.cells.marks = vec![0; saved[2].len()];
        self.bigs.marks = vec![0; saved[3].len()];
        self.saved_marks = Some(Box::new(saved));
        self.saved_weak = std::mem::take(&mut self.weak);
        self.seen_realms.fill(0);
        self.minor = false;
        self.gray.clear();
        self.epoch = self.epoch.wrapping_add(1).max(1);
        for i in 0..self.pinned {
            self.strs.mark(i);
        }
        for i in 0..self.chars.len() {
            if self.chars[i].0 != u32::MAX {
                self.strs.mark(self.chars[i].0);
            }
        }
    }
    /// Verificacion: termina el marcado completo y comprueba que la menor no iba a liberar
    /// nada alcanzable. Vuelve a dejar las marcas de la menor.
    pub fn verify_end(&mut self) {
        self.trace();
        self.weak = std::mem::take(&mut self.saved_weak);
        let Some(saved) = self.saved_marks.take() else { return };
        let [mo, ms, mc, mb] = *saved;
        let check = |name: &str, live: &[u64], old: &[u64], minor: &[u64], full: &[u64]| {
            for w in 0..live.len() {
                let lost = live[w] & !old[w] & !minor.get(w).copied().unwrap_or(0) & full.get(w).copied().unwrap_or(0);
                assert!(lost == 0, "recolector: la menor liberaria {name} vivos (palabra {w}, bits {lost:#x})");
            }
        };
        check("objetos", &self.objs.live, &self.objs.old, &mo, &self.objs.marks);
        check("cadenas", &self.strs.live, &self.strs.old, &ms, &self.strs.marks);
        check("celdas", &self.cells.live, &self.cells.old, &mc, &self.cells.marks);
        check("BigInt", &self.bigs.live, &self.bigs.old, &mb, &self.bigs.marks);
        self.objs.marks = mo;
        self.strs.marks = ms;
        self.cells.marks = mc;
        self.bigs.marks = mb;
        for a in [&mut self.syms.marks, &mut self.codes.marks, &mut self.shapes.marks] {
            a.fill(0);
        }
        self.minor = true;
    }

    pub fn finish_gc(&mut self) {
        let before = self.bytes;
        self.trace();
        let objs = &self.objs;
        self.weak.extend(self.weak_all.iter().copied().filter(|w| objs.is_marked(w.0)));
        self.weak.sort_unstable_by_key(|w| w.0);
        self.weak.dedup();
        self.resolve_weak();
        // Barrido.
        let mut bytes = 0usize;
        let strs = &self.strs;
        self.names = [None; NAMES];
        self.intern.retain(|id| strs.is_marked(id));
        self.strs.sweep(|_, _| {});
        // Las cadenas y los objetos marcados se contaron al marcarlos; las fijas y las de un
        // caracter se marcan sin pasar por ahi.
        bytes += self.marked_bytes;
        for i in 0..self.pinned {
            bytes += 24 + self.strs.items.get(i as usize).map_or(0, |s| s.ext_bytes());
        }
        for c in &self.chars {
            // Las fijas ya se contaron.
            if let Some(s) = self.strs.items.get(c.0 as usize).filter(|_| c.0 >= self.pinned) {
                bytes += 24 + s.ext_bytes();
            }
        }
        bytes += self.intern.len() * 48;
        self.syms.sweep(|_, _| {});
        self.bigs.sweep(|_, _| {});
        self.cells.sweep(|_, _| {});
        bytes += self.syms.count() * 16 + self.cells.count() * 16;
        // Lo vivo ya esta contado: la reserva se ajusta a ello. Lo que sobro del ciclo anterior
        // indica ademas que hacen falta menos vectores.
        let cap = pool_cap_for(bytes, self.young_budget());
        self.pool_cap = cap;
        let (finalize, pool, spare, boxes) = (&mut self.finalize, &mut self.pool, &mut self.spare, &mut self.boxes);
        pool.truncate((pool.len() / 2).min(cap / 2));
        spare.truncate((spare.len() / 2).min(cap / 4));
        boxes.halve(cap);
        let mut iters: Vec<(ObjId, u32)> = Vec::new();
        self.objs.sweep(|i, o| {
            if let Kind::Iter(it) = &o.kind
                && let Some(t) = it.target.as_obj()
            {
                iters.push((t, i));
            }
            save_slots(&mut o.slots, spare, pool.len(), cap);
            if let Kind::Array(v) = &mut o.kind
                && v.capacity() == POOLED
                && has_room(pool.len(), spare.len(), POOL_VEC_BYTES, cap)
            {
                v.clear();
                pool.push(std::mem::take(v));
            }
            match o.kind {
                Kind::Host(class, data, ..) => finalize.push((class, data)),
                Kind::HostFn(i) => finalize.push((u32::MAX, i as u64)),
                _ => {
                    boxes.keep(&mut o.kind, cap);
                }
            }
        });
        bytes += pool.len() * POOL_VEC_BYTES + spare.len() * SPARE_BYTES + boxes.bytes();
        // Los iteradores muertos se retiran de sus colecciones.
        for (t, i) in iters {
            if self.objs.is_live(t.0)
                && let Kind::Map(m) | Kind::Set(m) = &mut self.objs.items[t.0 as usize].kind
            {
                m.iters.retain(|x| x.0 != i);
            }
        }
        // Solo los vivos: los huecos libres tambien estan en `items`.
        for (i, b) in self.bigs.items.iter().enumerate() {
            if self.bigs.is_live(i as u32) {
                bytes += big_bytes(b);
            }
        }
        self.codes.sweep(|_, _| {});
        let (mut units, mut sources): (IdSet<usize>, IdSet<usize>) = Default::default();
        for c in self.codes.items.iter().flatten() {
            if units.insert(Rc::as_ptr(&c.consts) as usize) {
                let src = &c.consts.source;
                bytes += size_of::<UnitData>() + c.consts.consts.len() * 8;
                if sources.insert(Rc::as_ptr(src) as usize) {
                    bytes += src.own_bytes();
                }
            }
            bytes += c.bytes();
        }
        self.shapes.sweep(|_, _| {});
        // Los identificadores de formas y objetos liberados se reutilizan: se retiran las
        // entradas que nombran alguno. Las demas siguen valiendo: nada vivo ha cambiado.
        let (shapes, objs) = (&self.shapes, &self.objs);
        let shape_ok = |s: ShapeId| s == STRING_SHAPE || s == NUMBER_SHAPE || s == GLOBAL_SHAPE || shapes.is_live(s.0);
        let proto_ok = |p: ProtoRef| p.as_obj().is_none_or(|o| objs.is_live(o.0));
        for c in self.codes.items.iter().flatten() {
            for p in c.compiled().and_then(|b| b.ics.get()).into_iter().flatten() {
                for cell in [&p.0, &p.1] {
                    let ic = cell.get();
                    let keep = match ic.kind {
                        IcKind::Own | IcKind::OwnRw => ic.shape == LEX_SHAPE || shapes.is_live(ic.shape.0),
                        IcKind::Def => shapes.is_live(ic.shape.0) && shapes.is_live(ic.slot),
                        IcKind::Proto | IcKind::Absent => shape_ok(ic.shape) && objs.is_live(ic.holder.0) && proto_ok(ic.proto),
                        IcKind::Add => shapes.is_live(ic.shape.0) && shapes.is_live(ic.slot) && proto_ok(ic.proto),
                        IcKind::Empty => false,
                    };
                    if !keep {
                        cell.set(NO_IC);
                    }
                }
            }
        }
        for i in 0..self.shapes.items.len() {
            if !self.shapes.is_live(i as u32) {
                continue;
            }
            let mut trans = std::mem::take(&mut self.shapes.items[i].trans);
            trans.retain(|t| self.shapes.is_live(t.2.0));
            let mut tm = self.shapes.items[i].trans_map.take();
            if let Some(m) = &mut tm {
                m.retain(|_, s| self.shapes.is_live(s.0));
            }
            let sh = &mut self.shapes.items[i];
            bytes += 96 + sh.table.as_ref().map_or(0, |t| t.len() * 24 + 32) + sh.dict.as_ref().map_or(0, |d| d.order.len() * 48 + 96);
            sh.trans = trans;
            sh.trans_map = tm;
        }
        let shapes = &self.shapes;
        for c in self.cache.iter_mut() {
            if c.0 != ShapeId(u32::MAX) && !shapes.is_live(c.0.0) {
                *c = NO_CACHE;
            }
        }
        let objs = &self.objs;
        for e in self.mega.iter_mut() {
            let ok = e.kind != IcKind::Empty
                && shapes.is_live(e.shape.0)
                && (e.kind != IcKind::Add || shapes.is_live(e.slot))
                && objs.is_live(e.holder.0)
                && e.proto.as_obj().is_none_or(|o| objs.is_live(o.0));
            if !ok {
                *e = NO_MEGA;
            }
        }
        self.bytes = bytes;
        let room = self.cap().saturating_sub(bytes);
        self.threshold = bytes + (bytes / 2).clamp(256 << 10, 64 << 20).min(room / 2).max((self.base_limit / 64).min(FULL_MARGIN_MAX));
        self.gc_pending = self.stress;
        self.after_gc = bytes;
        self.after_full = bytes;
        // Las menores vuelven tras cada completa. Si el heap esta creciendo (la ultima menor no
        // libero y esta completa tampoco libero una cuarta parte), con mas espacio para lo nuevo.
        let growing = std::mem::take(&mut self.growing) && bytes > before - before / 4;
        self.minor_at = bytes.saturating_add(self.young_budget() * if growing { 4 } else { 1 });
        self.young_shapes.clear();
        self.young_codes.clear();
        self.young_syms.clear();
        self.remembered.clear();
        self.written.clear();
        self.young_slices.clear();
        let objs = &self.objs;
        self.weak_all.retain(|w| objs.is_live(w.0));
        self.gc_count += 1;
    }
}

impl Heap {
    /// Reparto exacto de lo que hay en el heap ahora, con las mismas cuentas que la
    /// recoleccion completa (incluye lo inalcanzable que aun no se ha recogido).
    pub(crate) fn stats(&self) -> crate::api::HeapStats {
        let mut st = crate::api::HeapStats { total: self.bytes, ..Default::default() };
        for (i, s) in self.strs.items.iter().enumerate() {
            if self.strs.is_live(i as u32) {
                st.strings.0 += 1;
                st.strings.1 += 24 + s.ext_bytes();
            }
        }
        st.strings.1 += self.intern.len() * 48;
        for (i, o) in self.objs.items.iter().enumerate() {
            if !self.objs.is_live(i as u32) {
                continue;
            }
            let n = o.slots.len();
            st.slot_counts[n.min(st.slot_counts.len() - 1)] += 1;
            let vec = o.slots.bytes();
            st.slot_vectors.0 += (vec != 0) as usize;
            st.slot_vectors.1 += vec;
            let extra = obj_bytes(o) - 64 - vec;
            let cat = match o.kind {
                Kind::Plain if n <= 2 => {
                    st.small_vectors += vec;
                    &mut st.small_plain
                }
                Kind::Plain => &mut st.plain,
                Kind::Array(_) => &mut st.arrays,
                Kind::Func(_) | Kind::Native(..) | Kind::NativeData(..) | Kind::HostFn(_) | Kind::Bound(_) => &mut st.functions,
                Kind::Buffer(_) | Kind::Typed(_) | Kind::DataView(_) => &mut st.buffers,
                Kind::Host(..) => &mut st.host,
                _ => &mut st.other,
            };
            cat.0 += 1;
            cat.1 += 64 + extra;
        }
        for (i, sh) in self.shapes.items.iter().enumerate() {
            if self.shapes.is_live(i as u32) {
                st.shapes.0 += 1;
                st.shapes.1 += 96 + sh.table.as_ref().map_or(0, |t| t.len() * 24 + 32) + sh.dict.as_ref().map_or(0, |d| d.order.len() * 48 + 96);
            }
        }
        let mut units: IdSet<usize> = Default::default();
        let mut sources: IdSet<usize> = Default::default();
        // Como en la completa: los huecos libres de `codes` quedan en `None`.
        for c in self.codes.items.iter().flatten() {
            st.code.0 += 1;
            st.code.1 += c.bytes();
            if units.insert(Rc::as_ptr(&c.consts) as usize) {
                st.code.1 += size_of::<UnitData>() + c.consts.consts.len() * 8;
                let src = &c.consts.source;
                if sources.insert(Rc::as_ptr(src) as usize) {
                    st.code.1 += src.own_bytes();
                }
            }
        }
        st.cells = (self.cells.count(), self.cells.count() * 16);
        st.symbols = (self.syms.count(), self.syms.count() * 16);
        for (i, b) in self.bigs.items.iter().enumerate() {
            if self.bigs.is_live(i as u32) {
                st.bigints.0 += 1;
                st.bigints.1 += big_bytes(b);
            }
        }
        st.pool = self.pool.len() * POOL_VEC_BYTES + self.spare.len() * SPARE_BYTES;
        st
    }
}

/// Memoria estimada de un objeto con lo que posee.
fn obj_bytes(o: &Object) -> usize {
    64 + o.slots.bytes()
        + match &o.kind {
            Kind::Map(m) | Kind::Set(m) => m.bytes(),
            Kind::Array(v) => v.capacity() * 8,
            Kind::Arguments(a) => (a.elems.capacity() + a.map.capacity()) * 8 + 48,
            Kind::Temporal(_) => size_of::<sillar_temporal::Slot>(),
            Kind::Buffer(b) if b.wasm => 0,
            Kind::Buffer(b) => b.data.capacity(),
            Kind::Gen(g) => gen_bytes(g),
            Kind::Func(f) => f.upvals.len() * 8 + 64,
            Kind::WeakMap(m) | Kind::WeakSet(m) => m.capacity() * WEAK_ENTRY_BYTES,
            Kind::Promise(p) => p.reactions.bytes() + PROMISE_BYTES,
            Kind::ForIn(f) => f.keys.capacity() * 8,
            Kind::Helper(h) => h.values.capacity() * 8 + 40,
            Kind::Disposer(d) => d.items.capacity() * size_of::<crate::stdlib::disposable::Resource>() + 48,
            Kind::Bound(b) => b.2.capacity() * 8 + 40,
            Kind::Host(_, _, extra) => *extra as usize,
            // Compartido entre objetos: se reparte.
            Kind::RegExp(r) => r.re.bytes() / Rc::strong_count(&r.re).max(1) + 32,
            _ => 0,
        }
}

/// Claves de colecciones debiles: los bits del valor (objeto o simbolo).
pub(crate) fn key_value(bits: u64) -> Value {
    let id = bits as u32;
    if bits >> 32 == 1 { Value::sym(SymId(id)) } else { Value::obj(ObjId(id)) }
}
/// Las entradas de un `WeakMap` o un `WeakSet`. Fuera de este fichero se leen y se borran; se
/// escriben con [`Heap::weak_insert`].
#[derive(Default)]
pub struct WeakEntries(HashMap<u64, Value>);

impl std::ops::Deref for WeakEntries {
    type Target = HashMap<u64, Value>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl WeakEntries {
    /// Suelta la tabla que dejaron las entradas muertas, si se quedo casi vacia: con sitio para
    /// el doble de las que hay, volver a llenarla no la rehace cada vez.
    fn shrink(&mut self) {
        if self.0.len() < self.0.capacity() / 8 {
            self.0.shrink_to(self.0.len() * 2);
        }
    }

    pub(crate) fn remove(&mut self, k: u64) -> bool {
        self.0.remove(&k).is_some()
    }
}

/// Lo que se cuenta por cada sitio de su tabla.
const WEAK_ENTRY_BYTES: usize = 24;

/// Pares que guarda `written`; pasados, la siguiente menor mira los mapas enteros.
const MAX_WRITTEN: usize = 1 << 16;

pub(crate) fn weak_key(v: Value) -> Option<u64> {
    match v.v() {
        V::Obj(o) => Some(o.0 as u64),
        V::Sym(s) => Some(1 << 32 | s.0 as u64),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::{P, atom};
    use crate::{Limits, Runtime};

    #[test]
    fn la_baja_va_a_las_celdas_de_su_testigo() {
        let mut f = FinData::default();
        let v = |i| Value::obj(ObjId(i));
        (0..4).for_each(|i| f.register(v(i), v(i), v(10 + i)));
        assert!(f.unregister(v(11)) && !f.unregister(v(11)));
        // Las demas no se miran ni se mueven (antes se recorrian todas).
        assert_eq!((f.cells.len(), f.cells[1].0.is_empty()), (4, true));
    }

    #[test]
    fn un_atomo_no_retiene_la_cadena_de_la_que_se_corto() {
        let mut rt = Runtime::new(Limits::default());
        let heap = &mut rt.heap;
        let cut = Str::from_l1(&[b'z'; 1000]).sub(0, 900);
        assert!(matches!(cut, Str::Slice(_)));
        let id = heap.intern(cut);
        assert!(matches!(heap.strs.items[id.0 as usize], Str::L1(_)));
    }

    /// Una menor mira de un mapa viejo solo lo anotado (antes lo leia entero): quita de ahi las
    /// claves muertas y, si se borra la anotacion a mano, pierde el valor nuevo.
    #[test]
    fn de_un_mapa_viejo_solo_se_mira_lo_escrito() {
        let mut rt = Runtime::new(Limits::default());
        let m = rt.eval("var m = new WeakMap(), k = {}; m", "t.js").unwrap().as_obj().unwrap();
        rt.collect_garbage();
        let first = |rt: &Runtime| match &rt.heap.obj(m).kind {
            Kind::WeakMap(d) => d.values().next().copied(),
            _ => None,
        };
        rt.eval("m.set({}, 1)", "t.js").unwrap();
        assert_eq!((rt.heap.written.len(), first(&rt).is_some()), (1, true));
        rt.gc();
        assert_eq!((rt.heap.written.len(), first(&rt).is_some()), (0, false));
        rt.eval("m.set(k, {})", "t.js").unwrap();
        let v = first(&rt).unwrap().as_obj().unwrap();
        rt.heap.written.clear();
        rt.gc();
        assert!(!rt.heap.objs.is_live(v.0));
    }

    fn full(rt: &mut Runtime) {
        rt.tmp.clear();
        rt.heap.want_full = true;
        rt.gc();
    }
    /// Objetos de cuatro ranuras numericas sin raiz (su bloque es del tamano que se guarda).
    fn garbage(rt: &mut Runtime, n: usize) -> usize {
        let mut bytes = 0;
        for i in 0..n {
            let o = rt.new_object();
            for k in ["a", "b", "c", "d"] {
                let key = rt.key(k);
                rt.heap.add_prop(o, key, A_WEC, Value::number(i as f64));
            }
            bytes += obj_bytes(rt.heap.obj(o));
        }
        rt.tmp.clear();
        bytes
    }
    fn pool_bytes(rt: &Runtime) -> usize {
        rt.heap.pool.len() * POOL_VEC_BYTES + rt.heap.spare.len() * SPARE_BYTES
    }

    /// Las cajas de las promesas y corrutinas liberadas se guardan con tope, cuentan en el heap
    /// mientras estan guardadas y se sueltan al recortar.
    #[test]
    fn las_cajas_liberadas_se_guardan_con_tope_y_se_sueltan() {
        let mut rt = Runtime::new(Limits::default());
        let churn = "(function () { const g = async x => { await x; return x }; for (let i = 0; i < 100000; i++) g(i) })()";
        rt.eval(churn, "t.js").unwrap();
        rt.run_microtasks().unwrap();
        full(&mut rt);
        let (promises, gens) = (rt.heap.boxes.promises.len(), rt.heap.boxes.gens.len());
        let cap = rt.heap.pool_cap;
        assert!(promises > 0 && gens > 0, "guardadas {promises} y {gens}");
        assert!(promises <= cap / 4 && gens <= cap / 8, "guardadas {promises} y {gens} con tope de {cap}");
        // La siguiente completa sin nada nuevo que guardar baja a la mitad.
        full(&mut rt);
        assert!(rt.heap.boxes.promises.len() <= promises / 2 + 8, "quedan {}", rt.heap.boxes.promises.len());
        let (before, held) = (rt.heap.bytes, pool_bytes(&rt) + rt.heap.boxes.bytes());
        rt.heap.trim();
        assert!(rt.heap.boxes.promises.is_empty() && rt.heap.boxes.gens.is_empty());
        assert!(rt.heap.bytes + held <= before, "{} + {held} de {before}", rt.heap.bytes);
    }

    /// Una cadena en un `WeakMap`, o que pasa de mapa en mapa, se marca de una llamada: a un
    /// eslabon por pasada, 10 000 costaban 20 s en cada recogida.
    #[test]
    fn efemerones_en_cadena_de_una_llamada() {
        let mut rt = Runtime::new(Limits::default());
        let chain = "var end = (function () { var head = {}, w = new WeakMap(), k = head, m = w; \
            for (let i = 0; i < 100; i++) { const v = {}; m.set(k, v); k = v } \
            for (let i = 0; i < 100; i++) { const next = new WeakMap(), key = {}; m.set(k, { next, key }); m = next; k = key } \
            var last = {}; m.set(k, last); globalThis.w = w; globalThis.head = head; return last })(); \
            var end_ = end; end = 0; end_";
        let end = rt.eval(chain, "t.js").unwrap();
        let roots = ["w", "head"].map(|n| rt.eval(n, "t.js").unwrap());
        rt.eval("end_ = 0", "t.js").unwrap();
        rt.heap.begin_gc(false);
        for v in roots {
            rt.heap.mark(v);
        }
        rt.heap.drain();
        assert!(!rt.heap.is_marked(end));
        assert!(rt.heap.ephemerons());
        assert!(rt.heap.is_marked(end));
    }

    /// En el tamano de la tabla de una ventana, un elemento de mas no puede costar otra vez la
    /// tabla: crece por cuartos.
    #[test]
    fn a_table_the_size_of_a_windows_grows_by_quarters() {
        let mut items: Vec<[u8; 64]> = Vec::new();
        let mut growths = 0;
        for _ in 0..200_000 {
            let (n, before) = (items.len(), items.capacity());
            grow_gently(&mut items);
            items.push([0; 64]);
            if items.capacity() == before {
                continue;
            }
            if (QUARTERS_FROM..QUARTERS_UNTIL).contains(&(n * 64)) {
                assert_eq!(items.capacity(), n + n / 4);
            } else if n >= GENTLE_GROWTH {
                assert_eq!(items.capacity(), n + n / 2);
            } else if n * 64 >= QUARTERS_UNTIL {
                assert!(items.capacity().is_power_of_two());
            }
            growths += 1;
        }
        // Una tabla grande acaba como si no hubiera pasado por los cuartos.
        assert_eq!(items.capacity(), GENTLE_GROWTH * 27 / 8);
        // Pocas copias: el crecimiento sigue siendo proporcional.
        assert!(growths < 30, "{growths}");
    }

    /// Datos compartidos de funciones sin capturas: la cache no retiene el codigo de funciones
    /// muertas (se vacia en cada completa), y una entrada con el mismo `CodeId` pero otro codigo
    /// (el id de un codigo liberado se reutiliza) no se da por buena.
    #[test]
    fn datos_compartidos_no_sobreviven_a_su_codigo() {
        let mut rt = Runtime::new(Limits::default());
        let code_of = |rt: &mut Runtime, name: &str| {
            let g = rt.global_object().as_obj().unwrap();
            let k = rt.key(name);
            let f = rt.get_o(g, k).unwrap().as_obj().unwrap();
            let id = rt.heap.func(f).unwrap().code_id;
            (id, rt.code(id).unwrap())
        };
        rt.eval("var f = eval('(function () { return 1 })'); f(); var g = eval('(function () { return 2 })');", "t.js").unwrap();
        let (fid, fcode) = code_of(&mut rt, "f");
        let (_, gcode) = code_of(&mut rt, "g");
        let fweak = Rc::downgrade(&fcode);

        // Otro codigo con el mismo id: datos nuevos con ese codigo, no los de la cache.
        let d = rt.shared_func_data(fid, fcode.clone());
        assert!(Rc::ptr_eq(&d.code, &fcode));
        assert!(Rc::ptr_eq(&rt.shared_func_data(fid, fcode.clone()), &d));
        let d2 = rt.shared_func_data(fid, gcode.clone());
        assert!(Rc::ptr_eq(&d2.code, &gcode));
        // La cache se queda con los de `f`, como al crearla.
        rt.shared_func_data(fid, fcode.clone());
        drop((d, d2, fcode, gcode));

        // Muerta la funcion, la completa libera su codigo aunque la cache lo tuviera.
        rt.eval("f(); f = g = undefined", "t.js").unwrap();
        rt.collect_garbage();
        assert!(fweak.upgrade().is_none(), "la cache retiene el codigo de una funcion muerta");
        assert_eq!(common_eval(&mut rt, "(function () { return 3 })()"), "3");
    }

    fn common_eval(rt: &mut Runtime, src: &str) -> String {
        let v = rt.eval(src, "t.js").unwrap();
        rt.value_to_string(v).unwrap()
    }

    /// `new` con constructores cuya forma pone `prototype` en otra ranura (la cache de
    /// `proto_from_ctor` mira la forma), y con un `prototype` accesor (se lee por el camino general).
    #[test]
    fn prototype_de_constructores_de_otra_forma() {
        let mut rt = Runtime::new(Limits::default());
        rt.eval(
            "var f = function () {}, g = function () {}, h = function () {}, p1 = {}, p2 = {}, acc = { get prototype() { return p2 } }; f.prototype = p1",
            "t.js",
        )
        .unwrap();
        let get = |rt: &mut Runtime, name: &str| {
            let gl = rt.global_object().as_obj().unwrap();
            let k = rt.key(name);
            rt.get_o(gl, k).unwrap()
        };
        let (f, g, h, p1, p2, acc) = (get(&mut rt, "f"), get(&mut rt, "g"), get(&mut rt, "h"), get(&mut rt, "p1"), get(&mut rt, "p2"), get(&mut rt, "acc"));
        assert_eq!(rt.proto_from_ctor(f, P::Object).unwrap(), p1);
        // `g` con una forma de una sola propiedad: `prototype` en la ranura 0.
        let plain = rt.new_object();
        rt.heap.add_prop(plain, atom::PROTOTYPE, A_W, p2);
        let shape = rt.heap.obj(plain).shape;
        let slots = rt.heap.obj(plain).slots.clone();
        let go = rt.heap.obj_mut(g.as_obj().unwrap());
        (go.shape, go.slots) = (shape, slots);
        assert_eq!(rt.proto_from_ctor(g, P::Object).unwrap(), p2);
        assert_eq!(rt.proto_from_ctor(f, P::Object).unwrap(), p1);
        // `h` con la forma de `acc`: el getter da `p2`.
        let (ashape, aslots) = {
            let a = rt.heap.obj(acc.as_obj().unwrap());
            (a.shape, a.slots.clone())
        };
        let ho = rt.heap.obj_mut(h.as_obj().unwrap());
        (ho.shape, ho.slots) = (ashape, aslots);
        assert_eq!(rt.proto_from_ctor(h, P::Object).unwrap(), p2);
        assert_eq!(rt.proto_from_ctor(h, P::Object).unwrap(), p2);
    }

    /// Las menores respetan el tope de la reserva, que sale del presupuesto de lo nuevo; una
    /// completa con poco vivo lo baja y recorta lo guardado de antes.
    #[test]
    fn reserva_sigue_su_tope_en_menores_y_completas() {
        let minor = |rt: &mut Runtime| {
            rt.heap.want_full = false;
            rt.gc();
        };
        for (heap, garbage_objs) in [(64usize << 20, 30_000), (512 << 20, 80_000)] {
            let mut rt = Runtime::new(Limits { heap_bytes: heap, ..Limits::default() });
            garbage(&mut rt, garbage_objs);
            minor(&mut rt);
            let floor = pool_floor(rt.heap.young_budget());
            // 64 MiB: suelo de 512 KiB; 512 MiB: de 2 MiB, mas que 32 768 vectores.
            let want = (garbage_objs * SPARE_BYTES).min(floor / SPARE_BYTES * SPARE_BYTES);
            assert_eq!(pool_bytes(&rt), want, "heap de {heap}");
        }

        // Mucho vivo: tope de 4 MiB y reserva llena.
        let mut rt = Runtime::new(Limits::default());
        rt.eval("var vivos = []; for (let i = 0; i < 400000; i++) vivos.push({ a: i, b: [i] })", "t.js").unwrap();
        full(&mut rt);
        garbage(&mut rt, 300_000);
        full(&mut rt);
        assert_eq!(pool_bytes(&rt), POOL_MAX_BYTES / SPARE_BYTES * SPARE_BYTES);
        // Sin lo vivo, la completa baja el tope al suelo y la reserva no se queda por encima.
        rt.eval("vivos = null", "t.js").unwrap();
        full(&mut rt);
        let floor = pool_floor(rt.heap.young_budget());
        assert_eq!(rt.heap.pool_cap * POOL_VEC_BYTES, floor);
        assert!(pool_bytes(&rt) <= rt.heap.pool_cap * POOL_VEC_BYTES, "{} con tope {}", pool_bytes(&rt), rt.heap.pool_cap);
    }

    /// Un spread de objeto no pasa del limite del heap: se mira antes de copiar.
    #[test]
    fn spread_respeta_el_limite() {
        let mut rt = Runtime::new(Limits::default());
        // Deja sitio para el objeto (64) y casi todos sus slots, pero no todos.
        rt.register_function("aprieta", 0, |rt, _| {
            rt.heap.limit = rt.heap.bytes + 64 + 20 * 8 - 8;
            Ok(Value::UNDEFINED)
        });
        let src = "var big = {}; for (let i = 0; i < 20; i++) big['p' + i] = i;
            function copia(apretar) { if (apretar) aprieta(); try { const c = { ...big }; return 'copiado' } catch (e) { return 'sin memoria' } }
            var r1 = copia(false), r2 = copia(true);";
        rt.eval(src, "t.js").unwrap();
        // Otra entrada: el limite vuelve a ser el de siempre.
        let v = rt.eval("r1 + '/' + r2", "t.js").unwrap();
        assert_eq!(rt.value_to_string(v).unwrap(), "copiado/sin memoria");
    }

    /// Lo que se carga al crear objetos y arrays es lo que cuenta [`obj_bytes`] al recolectarlos:
    /// los slots y elementos por capacidad, tomen o no el vector de la reserva.
    #[test]
    fn la_cuenta_de_objetos_coincide_con_la_recoleccion() {
        let codigo = "class P { constructor(x) { this.x = x; this.y = x; } }
            function crea(i) {
                switch (i % 8) {
                    case 0: return new P(i);
                    case 1: return { a: i, b: i, c: i, d: i, e: i, f: i };
                    case 2: { const o = {}; o.a = i; o.b = i; o.c = i; o.d = i; o.e = i; o.f = i; o.g = i; o.h = i; o.j = i; return o; }
                    case 3: return [i, i, i];
                    case 4: { const a = []; for (let k = 0; k < 11; k++) a.push(k); return a; }
                    case 5: return function () { return 5; };
                    case 6: return Object.keys(vivos[0]);
                    default: return { ...vivos[0] };
                }
            }
            var vivos = [{ a: 1, b: 2 }];
            for (let i = 0; i < 3000; i++) vivos.push(0);
            function llena() { for (let i = 1; i <= 3000; i++) vivos[i] = crea(i); }
            llena();
            llena";
        for pooled in [false, true] {
            let mut rt = Runtime::new(Limits::default());
            // Se mide lo que se cuenta al asignar: con el recolector en estres, cada recoleccion
            // volveria a contar y taparia un error.
            rt.set_gc_stress(false);
            let llena = rt.eval(codigo, "t.js").unwrap();
            rt.tmp.push(llena);
            full(&mut rt);
            if pooled {
                // Con basura recogida, los vectores salen de la reserva.
                rt.eval("for (let i = 0; i < 5000; i++) [i, i]", "t.js").unwrap();
                garbage(&mut rt, 5000);
                full(&mut rt);
                assert!(rt.heap.pool.len() > 3000 && rt.heap.spare.len() > 3000);
            }
            let (before, gcs, pooled_before) = (rt.heap.bytes, rt.heap.gc_count, pool_bytes(&rt));
            rt.call_function(llena, Value::UNDEFINED, &[]).unwrap();
            assert_eq!(rt.heap.gc_count, gcs, "sin recolectar en medio");
            // Lo que sale de la reserva ya contaba: pasa de ella a los objetos.
            let charged = rt.heap.bytes - before + (pooled_before - pool_bytes(&rt));
            let Some(arr) = rt.eval("vivos", "t.js").unwrap().as_obj() else { panic!() };
            let Kind::Array(elems) = &rt.heap.obj(arr).kind else { panic!() };
            let mut counted = 0;
            for v in &elems[1..] {
                let o = v.as_obj().unwrap();
                counted += obj_bytes(rt.heap.obj(o));
            }
            assert_eq!(charged, counted, "con reserva: {pooled}");
        }
    }

    /// Los datos de los marcos llamantes que guarda `run_fast` no se quedan atras: ni al volver
    /// ni al salir a media pila por una excepcion o por el camino general, tambien desde
    /// funciones llamadas por codigo nativo.
    #[test]
    fn run_fast_no_deja_datos_de_llamantes() {
        let mut rt = Runtime::new(Limits::default());
        let src = "function lanza(n) { throw n } function medio(n) { return n > 0 ? medio(n - 1) : lanza(7) }
            function rest(...a) { return medio(3) } let r = 0;
            for (let i = 0; i < 5; i++) { try { [1, 2].map(x => rest(x)) } catch (e) { r += e } try { medio(4) } catch (e) { r += e } }
            function hondo(n) { return n > 0 ? hondo(n - 1) + 1 : 0 } r + hondo(50)";
        let v = rt.eval(src, "t.js").unwrap();
        assert_eq!(v.as_number(), Some(120.0));
        assert!(rt.callers.is_empty(), "{}", rt.callers.len());
        // Ni las funciones nativas en curso, tambien tras lanzar desde una de ellas.
        assert!(rt.natives.is_empty());
        assert!(rt.eval("[[1]].map(a => a.map(b => JSON.parse('{')))", "t.js").is_err());
        assert!(rt.natives.is_empty());
    }

    /// Una menor descuenta lo que libera de cada objeto corriente muerto (sin slots, con el
    /// vector que se guarda y con otros mayores), tambien con la reserva llena, y los huecos
    /// liberados se reutilizan con su contenido limpio.
    #[test]
    fn la_menor_descuenta_cada_objeto_corriente() {
        let mut rt = Runtime::new(Limits::default());
        full(&mut rt);
        rt.heap.want_full = false;
        rt.gc();
        // Claves de atomos: no hay cadenas nuevas que la menor libere aparte.
        let keys = [atom::NAME, atom::VALUE, atom::DONE, atom::NEXT, atom::RETURN, atom::THROW, atom::THEN, atom::CONSTRUCTOR, atom::LENGTH];
        let before = (rt.heap.bytes, pool_bytes(&rt));
        let mut dead = 0;
        // Bastantes de cuatro para llenar la reserva.
        for (n, count) in [(0, 1000), (4, 36_000), (2, 1000), (7, 1000), (9, 1000)] {
            for _ in 0..count {
                let o = rt.new_object();
                for &k in &keys[..n] {
                    rt.heap.add_prop(o, k, A_WEC, Value::int(1));
                }
                dead += obj_bytes(rt.heap.obj(o));
            }
        }
        rt.tmp.clear();
        // Lo que salio de la reserva ya contaba: pasa de ella a los objetos.
        let charged = rt.heap.bytes - before.0 + (before.1 - pool_bytes(&rt));
        let pool_pre = pool_bytes(&rt);
        assert!(rt.heap.bytes < rt.heap.threshold, "tiene que ser una menor");
        rt.heap.want_full = false;
        rt.gc();
        let cap = rt.heap.pool_cap.max(pool_cap_for(0, rt.heap.young_budget()));
        assert!(!has_room(rt.heap.pool.len(), rt.heap.spare.len(), SPARE_BYTES, cap), "reserva llena");
        let pooled = pool_bytes(&rt) - pool_pre;
        // Se libera lo de los objetos, salvo lo que pasa a la reserva; sus formas nuevas (lo
        // demas cargado) quedan, porque las menores no liberan formas.
        let shapes = charged - dead;
        assert!(shapes < 2048, "{shapes}");
        assert_eq!(rt.heap.bytes, before.0 - before.1 + pool_pre + shapes + pooled);
        // Los huecos vuelven limpios: un objeto nuevo no ve nada del anterior.
        let o = rt.new_object();
        assert!(rt.heap.obj(o).slots.is_empty() && matches!(rt.heap.obj(o).kind, Kind::Plain));
    }

    /// La reserva de vectores cuenta en el heap y guarda como mucho un octavo de lo vivo tras la
    /// ultima completa, con un maximo de 4 MiB. Se cuentan bytes, no tiempo.
    #[test]
    fn reserva_de_vectores_cuenta_y_tiene_tope() {
        // El suelo es la mitad del presupuesto de lo nuevo, sin pasar de 2 MiB; el techo, 4 MiB.
        assert_eq!(pool_cap_for(0, 2 << 20) * POOL_VEC_BYTES, 1 << 20);
        assert_eq!(pool_cap_for(0, 64 << 20) * POOL_VEC_BYTES, POOL_FLOOR_MAX_BYTES);
        assert_eq!(pool_cap_for(1 << 30, 1 << 20) * POOL_VEC_BYTES, POOL_MAX_BYTES);
        // Antes de la primera completa, una menor ya guarda hasta el suelo.
        let mut rt = Runtime::new(Limits::default());
        garbage(&mut rt, 10_000);
        rt.heap.want_full = false;
        rt.gc();
        let floor = pool_floor(rt.heap.young_budget());
        assert!(pool_bytes(&rt) > 0 && pool_bytes(&rt) <= floor, "la menor guarda {}", pool_bytes(&rt));

        // Un realm sin basura no guarda nada.
        let mut rt = Runtime::new(Limits::default());
        full(&mut rt);
        full(&mut rt);
        assert_eq!(pool_bytes(&rt), 0);
        // Con basura y poco vivo, como mucho el suelo; en reposo vuelve a cero.
        garbage(&mut rt, 60_000);
        full(&mut rt);
        let live = rt.heap.bytes - pool_bytes(&rt);
        assert!(pool_bytes(&rt) > 0 && pool_bytes(&rt) <= floor.max(live / 8), "reserva {} con {live} vivos", pool_bytes(&rt));
        // En reposo se vacia y su memoria deja de contar.
        let (before, pooled) = (rt.heap.bytes, pool_bytes(&rt));
        rt.heap.trim();
        assert_eq!(pool_bytes(&rt), 0);
        assert!(before - rt.heap.bytes >= pooled);
        garbage(&mut rt, 60_000);
        rt.collect_garbage();
        assert_eq!(pool_bytes(&rt), 0);
        // El tope sale de lo vivo contado hasta el barrido de objetos: algo menos que el total.
        assert!(pool_bytes(&rt) <= rt.heap.pool_cap * POOL_VEC_BYTES && rt.heap.pool_cap * POOL_VEC_BYTES <= floor.max(live / 8));

        // Con mucho vivo, el tope absoluto: 4 MiB.
        let mut rt = Runtime::new(Limits::default());
        rt.eval("var vivos = []; for (let i = 0; i < 400000; i++) vivos.push({ a: i, b: [i] })", "t.js").unwrap();
        full(&mut rt);
        garbage(&mut rt, 300_000);
        full(&mut rt);
        assert_eq!(pool_bytes(&rt), POOL_MAX_BYTES / SPARE_BYTES * SPARE_BYTES);
        assert_eq!(rt.heap.pool_cap * POOL_VEC_BYTES, POOL_MAX_BYTES);
        // Lo que guarda cuenta en el heap: sin ella, la cuenta exacta baja justo eso.
        let (with_pool, pooled) = (rt.heap.bytes, pool_bytes(&rt));
        rt.heap.pool.clear();
        rt.heap.spare.clear();
        full(&mut rt);
        assert_eq!(pool_bytes(&rt), 0);
        assert_eq!(with_pool - rt.heap.bytes, pooled);

        // En una menor, lo que pasa a la reserva no se descuenta como liberado.
        let before = rt.heap.bytes;
        let dead = garbage(&mut rt, 10_000);
        let charged = rt.heap.bytes - before;
        rt.heap.want_full = false;
        rt.gc();
        assert!(!rt.heap.spare.is_empty(), "la menor no ha guardado vectores");
        assert_eq!(before + charged - rt.heap.bytes, dead - pool_bytes(&rt));
    }
}
