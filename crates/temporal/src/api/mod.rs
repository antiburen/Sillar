//! La API que ve el script: las clases con sus miembros y el despacho de una llamada.

mod convert;
mod duration;
mod instant;
mod options;
mod plain_date;
mod plain_date_time;
mod plain_month_day;
mod plain_time;
mod plain_year_month;
mod zoned;

use crate::{Host, R, Type, Val};

/// Una funcion de la API.
pub type Func = fn(&mut Cx<'_>) -> R<Val>;

/// Un miembro: nombre, `length` y lo que hace.
pub type Member = (&'static str, u32, Func);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberKind {
    Constructor,
    Static,
    Method,
    Getter,
}

/// Una clase del espacio de nombres `Temporal`. La ultima, `Now`, es un objeto corriente sin
/// constructor.
pub struct ClassDef {
    pub name: &'static str,
    pub tag: &'static str,
    pub constructor: Option<Member>,
    pub statics: &'static [Member],
    pub methods: &'static [Member],
    pub getters: &'static [(&'static str, Func)],
}

/// Las clases, en el orden de [`crate::Slot::class`], y `Now`.
pub const CLASSES: [ClassDef; 9] = [
    duration::CLASS,
    instant::CLASS,
    plain_date::CLASS,
    plain_time::CLASS,
    plain_date_time::CLASS,
    plain_year_month::CLASS,
    plain_month_day::CLASS,
    zoned::CLASS,
    zoned::NOW,
];

/// Los argumentos de una llamada.
pub struct Cx<'a> {
    pub h: &'a mut dyn Host,
    pub this: Val,
    pub args: &'a [Val],
    pub new_target: Option<Val>,
}

impl Cx<'_> {
    pub fn arg(&mut self, i: usize) -> Val {
        match self.args.get(i) {
            Some(v) => *v,
            None => self.h.undefined(),
        }
    }

    pub fn is_undefined(&mut self, v: Val) -> bool {
        self.h.type_of(v) == Type::Undefined
    }
}

/// Ejecuta el miembro `index` de la clase `class`.
pub fn call(h: &mut dyn Host, class: usize, kind: MemberKind, index: usize, this: Val, args: &[Val], new_target: Option<Val>) -> R<Val> {
    let def = &CLASSES[class];
    let mut cx = Cx { h, this, args, new_target };
    let f = match kind {
        MemberKind::Constructor => {
            if cx.new_target.is_none() {
                return Err(crate::Error::type_(format!("Method invoked on an object that is not {}.", def.tag)));
            }
            def.constructor.map(|c| c.2)
        }
        MemberKind::Static => def.statics.get(index).map(|m| m.2),
        MemberKind::Method => def.methods.get(index).map(|m| m.2),
        MemberKind::Getter => def.getters.get(index).map(|m| m.1),
    };
    match f {
        Some(f) => f(&mut cx),
        None => Ok(cx.h.undefined()),
    }
}
