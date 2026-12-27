//! `requestAnimationFrame` de los workers dedicados (la ventana tiene el suyo en el nucleo).

use crate::{Script, ensure};
use sillar_js::Runtime;
use sillar_webapi_core::bind::get;
use sillar_webapi_core::cx::{Cx, Res};
use std::rc::Rc;

/// Para un worker dedicado, ya con su global: define las dos funciones, sin cargar el guion.
#[doc(hidden)] // interno de sillar-webapi
pub fn dedicated_worker(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    for name in ["requestAnimationFrame", "cancelAnimationFrame"] {
        let c = cx.clone();
        rt.define_lazy_property(global, name, true, move |rt, _| {
            let api = ensure(&c, rt, Script::Frames)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}
