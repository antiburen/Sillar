//! Metodos a los que llega un nodo de otra ventana del mismo origen: lo que se pida corre en la
//! duena del nodo, que es la que lo entiende, con la comprobacion de siempre.

use sillar_js::{HostResult, Runtime, Value};
use sillar_webapi_core::attrs::attr_of;
use sillar_webapi_core::bind::call;
use sillar_webapi_core::blank::{Holder, holder};
use sillar_webapi_core::cx::Cx;

/// La ventana cuyas tablas entienden el nodo (o atributo) `v`: `cx` si es suyo, y tambien si no es
/// de ninguna del mismo origen (quien lo pida da entonces su error de siempre).
pub(crate) fn node_home<'a>(cx: &'a Cx, rt: &Runtime, v: Value) -> Holder<'a> {
    if cx.node_of(rt, v).is_none() {
        let there = holder(cx, rt, v);
        if there.node_of(rt, v).is_some() || attr_of(&there, rt, v).is_some() {
            return there;
        }
    }
    Holder::Here(cx)
}

/// `v` es un nodo de otra ventana del mismo origen.
pub(crate) fn is_elsewhere(cx: &Cx, rt: &Runtime, v: Value) -> bool {
    matches!(node_home(cx, rt, v), Holder::There(..))
}

/// Como [`node_home`] con `f`, para lo que crea un objeto de la interfaz `class`: como en Chrome,
/// es de la interfaz de la ventana a la que se le pide, no de la del nodo.
pub(crate) fn at_node(cx: &Cx, rt: &mut Runtime, v: Value, class: &str, f: impl FnOnce(&Cx, &mut Runtime) -> HostResult) -> HostResult {
    match node_home(cx, rt, v) {
        Holder::Here(cx) => f(cx, rt),
        there => {
            let made = there.enter(rt, f)?;
            let proto = rt.class_prototype(cx.c().get(class));
            let set = cx.misc(rt, "setProto");
            call(cx, rt, set, Value::UNDEFINED, &[made, proto])
        }
    }
}
