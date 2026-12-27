//! Geometry Interfaces (`DOMPoint`, `DOMMatrix`, `DOMQuad`), escritas en `geometria.js` en el
//! propio lenguaje de las paginas: son calculo puro, sin estado del anfitrion.

use sillar_js::{Runtime, Value};
use sillar_webapi_core::cx::{Cx, Res};

/// Define las clases en el objeto global.
pub(crate) fn install(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let f = rt.eval_internal(include_str!("geometria.js"), "sillar:matrix").map_err(|e| cx.jerr(e))?;
    let cx_rc = cx.self_rc();
    let [class_of, ..] = sillar_webapi_core::deferred::completers(&cx_rc, rt);
    let [later, ran] = sillar_webapi_core::deferred::helpers(&cx_rc, rt);
    let c = cx_rc.clone();
    let is_worker = rt.new_function("", 0, move |_, _| Ok(Value::boolean(sillar_webapi_core::worker::is_worker(&c))));
    let made = rt.call_raw(f, Value::UNDEFINED, &[class_of, later, ran, is_worker])?;
    for (k, name) in [("read", "domRead"), ("make", "domMake"), ("write", "domWrite")] {
        let v = sillar_webapi_core::bind::get(cx, rt, made, k)?;
        cx.set_misc(rt, name, v);
    }
    Ok(())
}
