//! `Temporal` sin motor: aritmetica exacta, cadenas ISO 8601 / RFC 9557, calendarios, zonas
//! horarias y la semantica de la API, escrita contra el rasgo [`Host`]. El motor solo aporta los
//! valores del script, el reloj, las reglas de las zonas e `Intl` (`sillar-js`, `temporal.rs`).
//!
//! Limites para entradas hostiles: las cadenas que se analizan miden como mucho
//! [`parse::MAX_STRING`]; los anos, instantes y duraciones fuera de los de la norma dan
//! `RangeError` antes de entrar en ningun bucle, y ningun bucle depende del tamano de un dato.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod api;
pub mod calendar;
mod diff;
pub mod duration;
mod format;
pub mod iso;
pub mod num;
pub mod parse;
pub mod units;
pub mod zone;

use std::borrow::Cow;

pub use api::{CLASSES, ClassDef, Member, MemberKind, call};
pub use calendar::Calendar;
pub use duration::Duration;
pub use iso::{DateTime, IsoDate, Time};
pub use zone::{NamedZone, TimeZone};

/// Lo que puede fallar: un error nuevo o una excepcion que ya lanzo el anfitrion.
#[derive(Debug)]
pub enum Error {
    Type(Cow<'static, str>),
    Range(Cow<'static, str>),
    Thrown(Val),
}

impl Error {
    pub fn range(msg: impl Into<Cow<'static, str>>) -> Error {
        Error::Range(msg.into())
    }
    pub fn type_(msg: impl Into<Cow<'static, str>>) -> Error {
        Error::Type(msg.into())
    }
}

pub type R<T> = Result<T, Error>;

/// Un valor del script: un numero de los que reparte el anfitrion, valido durante la llamada.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Val(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Type {
    Undefined,
    Null,
    Boolean,
    Number,
    String,
    Symbol,
    BigInt,
    Object,
}

/// El estado interno de un objeto de `Temporal`.
#[derive(Clone, PartialEq, Debug)]
pub enum Slot {
    Duration(Duration),
    /// Nanosegundos desde 1970.
    Instant(i128),
    Date(IsoDate, Calendar),
    Time(Time),
    DateTime(DateTime, Calendar),
    /// La fecha ISO de referencia (el dia solo cuenta fuera del calendario ISO).
    YearMonth(IsoDate, Calendar),
    MonthDay(IsoDate, Calendar),
    Zoned(i128, TimeZone, Calendar),
}

impl Slot {
    /// La clase (indice en [`CLASSES`]) del objeto que lleva este estado.
    pub fn class(&self) -> usize {
        match self {
            Slot::Duration(_) => 0,
            Slot::Instant(_) => 1,
            Slot::Date(..) => 2,
            Slot::Time(_) => 3,
            Slot::DateTime(..) => 4,
            Slot::YearMonth(..) => 5,
            Slot::MonthDay(..) => 6,
            Slot::Zoned(..) => 7,
        }
    }

    pub fn calendar(&self) -> Option<Calendar> {
        match self {
            Slot::Date(_, c) | Slot::DateTime(_, c) | Slot::YearMonth(_, c) | Slot::MonthDay(_, c) | Slot::Zoned(_, _, c) => Some(*c),
            _ => None,
        }
    }
}

/// Lo que `Temporal` pide al motor.
pub trait Host {
    fn type_of(&mut self, v: Val) -> Type;
    fn undefined(&mut self) -> Val;
    fn null(&mut self) -> Val;
    fn boolean(&mut self, b: bool) -> Val;
    fn number(&mut self, n: f64) -> Val;
    fn string(&mut self, s: &str) -> Val;
    fn bigint(&mut self, n: i128) -> R<Val>;
    /// `obj[name]` (puede ejecutar codigo del script).
    fn get(&mut self, obj: Val, name: &str) -> R<Val>;
    fn truthy(&mut self, v: Val) -> bool;
    fn to_number(&mut self, v: Val) -> R<f64>;
    fn to_string(&mut self, v: Val) -> R<String>;
    /// ToPrimitive con la pista `string`.
    fn to_primitive_string(&mut self, v: Val) -> R<Val>;
    /// ToBigInt; `None` si no cabe en 128 bits.
    fn to_bigint(&mut self, v: Val) -> R<Option<i128>>;
    /// El estado interno, si `v` es un objeto de `Temporal`.
    fn slot(&mut self, v: Val) -> Option<Slot>;
    /// Un objeto nuevo con ese estado. Con `new_target`, el prototipo sale de el.
    fn create(&mut self, slot: Slot, new_target: Option<Val>) -> R<Val>;
    /// Milisegundos desde 1970.
    fn now_ms(&mut self) -> i64;
    /// La zona del usuario.
    fn system_zone(&mut self) -> NamedZone;
    /// Una zona por su nombre, sin distinguir mayusculas. `None` si no se conoce.
    fn named_zone(&mut self, id: &str) -> Option<NamedZone>;
    /// `toLocaleString` de un objeto de `Temporal`, con `Intl`.
    fn locale_string(&mut self, this: Val, locales: Val, options: Val) -> R<Val>;
}
