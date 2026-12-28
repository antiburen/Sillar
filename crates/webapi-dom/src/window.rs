//! `moveTo`, `moveBy`, `resizeTo` y `resizeBy`. El documento solo pide: el navegador atiende
//! unicamente a una ventana emergente abierta por un script, y acota el sitio y el tamano.

use sillar_js::{CallInfo, HostResult, Runtime};
use sillar_webapi_core::bind::{Cls, to_num};
use sillar_webapi_core::cx::Cx;
use sillar_webapi_host::host::WindowOp;

fn place(cx: &Cx, rt: &mut Runtime, call: &CallInfo, name: &str, resize: bool, relative: bool) -> HostResult {
    if call.args.len() < 2 {
        let n = call.args.len();
        let m = format!("Failed to execute '{name}' on 'Window': 2 arguments required, but only {n} present.");
        return Err(cx.type_error(rt, &m));
    }
    // `long`: `NaN` y los infinitos son cero.
    let x = to_num(cx, rt, call.arg(0))?;
    let y = to_num(cx, rt, call.arg(1))?;
    let long = |v: f64| if v.is_finite() { v as i32 } else { 0 };
    let (top, picture) = {
        let page = cx.page.borrow();
        (page.frame.depth == 0, page.pip_window)
    };
    // La flotante de documento no la coloca la pagina, y su tamano solo tras un gesto.
    if top && picture && resize {
        if !sillar_webapi_core::page::transient_activation(cx) {
            let message = format!("Failed to execute '{name}' on 'Window': {name}() requires user activation in a PiP window.");
            return Err(sillar_webapi_core::exc::dom_err(cx, rt, "NotAllowedError", &message));
        }
        sillar_webapi_core::page::consume_activation(cx);
    }
    // Un marco no mueve la ventana.
    if top && (resize || !picture) {
        cx.host().window_op(WindowOp::Place { resize, relative, x: long(x), y: long(y) });
    }
    Ok(sillar_js::Value::UNDEFINED)
}

pub(crate) fn window_members(c: Cls) -> Cls {
    c.method("moveTo", 2, |cx, rt, call| place(cx, rt, call, "moveTo", false, false))
        .method("moveBy", 2, |cx, rt, call| place(cx, rt, call, "moveBy", false, true))
        .method("resizeTo", 2, |cx, rt, call| place(cx, rt, call, "resizeTo", true, false))
        .method("resizeBy", 2, |cx, rt, call| place(cx, rt, call, "resizeBy", true, true))
}
