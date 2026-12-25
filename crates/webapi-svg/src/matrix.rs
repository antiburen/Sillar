//! Geometry Interfaces (`DOMPoint`, `DOMMatrix`, `DOMQuad`), escritas en `geometria.js` en el
//! propio lenguaje de las paginas: son calculo puro, sin estado del anfitrion.

use rsm_js::{Runtime, Value};
use rsm_webapi_core::cx::{Cx, Res};

/// Define las clases en el objeto global. Devuelve la funcion que las da, creandolas si hace falta.
pub(crate) fn install(cx: &Cx, rt: &mut Runtime) -> Res<Value> {
    let f = rt.eval_internal(include_str!("geometria.js"), "rsm:matrix").map_err(|e| cx.jerr(e))?;
    let cx_rc = cx.self_rc();
    let [class_of, member, ..] = rsm_webapi_core::deferred::completers(&cx_rc, rt);
    let [later, ran] = rsm_webapi_core::deferred::helpers(&cx_rc, rt);
    let c = cx_rc.clone();
    let is_worker = rt.new_function("", 0, move |_, _| Ok(Value::boolean(rsm_webapi_core::worker::is_worker(&c))));
    let made = rt.call_raw(f, Value::UNDEFINED, &[class_of, member, later, ran, is_worker])?;
    for (k, name) in [("matrix", "domMatrix"), ("point", "domPoint"), ("read", "domRead"), ("make", "domMake"), ("write", "domWrite")] {
        let v = rsm_webapi_core::bind::get(cx, rt, made, k)?;
        cx.set_misc(rt, name, v);
    }
    rsm_webapi_core::bind::get(cx, rt, made, "classes")
}
