//! `ElementInternals` (HTML): la raiz de sombra, `CustomStateSet`, cuyos estados miran los
//! selectores `:state()`, y lo de los elementos personalizados de formulario. El nucleo tiene `attachInternals` y
//! sabe de que elemento es cada objeto
//! (`internals_el`); la fachada pone estos miembros en la clase.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod face;
pub use face::{form_member, labels_member, value_members};

use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::custom::internals_el;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use std::rc::Rc;

/// `shadowRoot`, el primero del IDL.
pub fn shadow_root_member(c: Cls) -> Cls {
    c.getter("shadowRoot", |cx, rt, info| {
        let el = internals_el(cx, rt, info)?;
        let r = cx.doc().shadow_root(el);
        cx.wrap_opt(rt, r)
    })
}

/// `states`, el ultimo del IDL antes de los de ARIA.
pub fn states_member(c: Cls) -> Cls {
    c.getter("states", |cx, rt, info| {
        internals_el(cx, rt, info)?;
        let v = cx.slot_get(rt, info.this, "states")?;
        if v.is_object() {
            return Ok(v);
        }
        let el = cx.slot_get(rt, info.this, "el")?;
        let make = cx.misc(rt, "stateSet");
        let set = call(cx, rt, make, Value::UNDEFINED, &[el])?;
        cx.slot_set(rt, info.this, "states", set)?;
        Ok(set)
    })
}

/// Deja `CustomStateSet` en la ventana: la clase la hace su guion la primera vez que se usa.
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let factory = rt.eval_internal(include_str!("states.js"), "sillar:states").map_err(|e| cx.jerr(e))?;
    let factory = rt.root(factory);
    let c2 = cx.clone();
    let sync = rt.new_function("", 3, move |rt, call| sync(&c2, rt, call));
    let sync = rt.root(sync);
    let [later, ran] = sillar_webapi_core::deferred::helpers(cx, rt);
    let g = rt.global_object();
    let (factory, sync) = (factory.get(rt), sync.get(rt));
    let make = call(cx, rt, factory, Value::UNDEFINED, &[g, sync, later, ran])?;
    cx.set_misc(rt, "stateSet", make);
    Ok(())
}

/// Un cambio en el conjunto del elemento: 0 vaciarlo, 1 anadir y 2 quitar `name`. Lo que dependa
/// de `:state()` se vuelve a calcular.
fn sync(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Result<Value, Value> {
    let Some(el) = cx.node_of(rt, call.arg(0)) else { return UNDEF };
    let op = to_u32(cx, rt, call.arg(1))?;
    let name = to_str(cx, rt, call.arg(2))?;
    {
        let mut d = cx.doc_mut();
        match op {
            0 => d.clear_states(el),
            1 => d.add_state(el, &name),
            _ => d.remove_state(el, &name),
        }
    }
    cx.host.borrow_mut().attribute_changed(&cx.doc(), el, ":state", None);
    cx.doc().note_state_change();
    UNDEF
}
