//! API pequenas que los sitios esperan: elementos con nombre como propiedades de la
//! ventana, `PerformanceObserver` y la entrada de navegacion, `navigator.sendBeacon` y
//! `visualViewport`. `document.fonts` y `FontFace` viven en `sillar-webapi-fonts`; aqui queda la
//! clase `FontFaceSet` y avisarle de que el documento cargo.
//!
//! Contra la huella digital: `visualViewport` da lo mismo que `innerWidth`/`innerHeight`
//! (escala 1).

use crate::bind::*;
use crate::cx::{Cx, Res};
use crate::events::{self, Tgt};
use crate::exc::dom_err;
use crate::obj::ObjData;
use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Extras {
    /// Selectores ya analizados por `matches`, `closest` y `querySelector*` (las bibliotecas
    /// repiten los mismos miles de veces). Se vacia entera al llenarse.
    pub selectors: RefCell<HashMap<Box<str>, Option<Rc<sillar_css::SelectorList>>>>,
    /// Bloques `style` ya analizados, por elemento, con el texto del que salen y el modo
    /// (`quirks`): leer y escribir `element.style` en una animacion no reanaliza el atributo.
    pub inline_styles: RefCell<HashMap<NodeId, (String, bool, Rc<sillar_css::DeclarationBlock>)>>,
    /// Cuando empezo este documento, en ms del reloj del bucle: 0 salvo en el documento en blanco
    /// de un marco, cuyo `performance.timeOrigin` es el de su creacion.
    pub started: Cell<f64>,
    /// Instantes (ms desde el origen) de la carga del documento, cada uno anotado al pasar (0 si
    /// aun no ha llegado): empieza, pasa a `interactive`, antes y despues de `DOMContentLoaded`,
    /// pasa a `complete`, y antes y despues de `load`.
    pub loading: Cell<f64>,
    pub interactive: Cell<f64>,
    pub content_loaded_start: Cell<f64>,
    pub content_loaded_end: Cell<f64>,
    pub complete: Cell<f64>,
    pub load_start: Cell<f64>,
    pub load_end: Cell<f64>,
    /// Hay una entrega a los `PerformanceObserver` encolada (la lleva `sillar-webapi-perf`).
    pub observer_task: Cell<bool>,
    /// A quien avisa `sillar-webapi-fonts` de que cambiaron las fuentes: su funcion interna.
    pub fonts_notify: RefCell<Option<sillar_js::Rooted>>,
}

// ---- elementos con nombre en la ventana ----

fn round(v: f64) -> f64 {
    // La misma resolucion que `performance.now()`.
    (v * 10.0).round() / 10.0
}

/// Anota en `at` que ha pasado ahora. Vale la primera vez: un documento que un script vuelve a
/// abrir conserva los de su carga.
#[doc(hidden)] // para los crates de las areas
pub fn mark(cx: &Cx, at: &Cell<f64>) {
    if at.get() == 0.0 {
        at.set(round(cx.now() - cx.ex.started.get()));
    }
}

/// El documento en blanco de un marco empieza ahora y nace ya cargado: todos sus instantes son
/// el primero que no es 0 (que querria decir "aun no").
#[doc(hidden)] // para sillar-webapi-frames
pub fn born_loaded(cx: &Cx) {
    let e = &cx.ex;
    e.started.set(cx.now());
    for at in [&e.loading, &e.interactive, &e.content_loaded_start, &e.content_loaded_end, &e.complete, &e.load_start, &e.load_end] {
        at.set(0.1);
    }
}

/// El documento termino de cargar: `document.fonts.ready` se cumple si no queda ninguna fuente
/// cargando.
#[doc(hidden)] // interno de sillar-webapi
pub fn on_load(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let g = rt.global_object();
    if cx.slot_get(rt, g, "fontSet")?.is_object() {
        (crate::areas::areas().fonts_changed)(cx, rt)?;
    }
    Ok(())
}

// ---- visualViewport ----

fn viewport_obj(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let g = rt.global_object();
    let v = cx.slot_get(rt, g, "visualViewport")?;
    if v.is_object() {
        return Ok(v);
    }
    let c = cx.c().get("VisualViewport");
    let v = cx.new_obj(rt, c, ObjData::Plain)?;
    cx.slot_set(rt, g, "visualViewport", v)?;
    Ok(v)
}

/// Cambio el tamano de la ventana: `resize` tambien en `visualViewport`.
#[doc(hidden)] // interno de sillar-webapi
pub fn on_resize(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let g = rt.global_object();
    let v = cx.slot_get(rt, g, "visualViewport")?;
    if v.is_object() {
        let t = events::target_of(cx, rt, v)?;
        let (ev, d) = events::new_trusted_event(cx, rt, "Event", "resize", false, false)?;
        events::dispatch(cx, rt, t, v, ev, d)?;
    }
    Ok(())
}

fn vp(f: fn(&crate::host::Viewport, &crate::host::ScrollMetrics) -> f64) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, _, _| {
        let v = cx.host().viewport();
        let s = cx.with_host(|h, d| h.scroll_metrics(d, None));
        num(f(&v, &s))
    }
}

pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let wp = Cls::new(cx, "WindowProperties")
        .named_getter(|cx, rt, _, name| crate::named::window_named(cx, rt, name))
        // `window[i]`: la ventana del marco i-esimo.
        .indexed(|cx, rt, _, i| crate::frames::nth_frame(cx, rt, i), |cx, _, _| crate::frames::frame_count(cx))
        .plain(rt, reg);
    let g = rt.global_object();
    let _ = rt.delete_property(g, "WindowProperties");
    let _ = wp;
    (crate::areas::areas().perf_register_observers)(cx, rt, reg)?;
    let fonts = Cls::new(cx, "FontFaceSet")
        .parent(reg.get("EventTarget"))
        .getter("ready", |cx, rt, c| {
            let ready = cx.slot_get(rt, c.this, "ready")?;
            // Cumplida, pero con layout por hacer que pide fuentes: es otra (css-font-loading-3).
            if rt.promise_state(ready).is_none() || !cx.with_host(|h, d| h.fonts_pending(d)) {
                return Ok(ready);
            }
            let next = rt.create_promise();
            cx.slot_set(rt, c.this, "ready", next)?;
            Ok(next)
        })
        .getter("status", |cx, rt, _| {
            let loading = cx.with_host(|h, _| h.fonts_loading());
            sv(rt, if loading { "loading" } else { "loaded" })
        })
        .method("check", 1, |cx, rt, c| {
            need(cx, rt, c, 1, "check")?;
            let font = arg_str(cx, rt, c, 0)?;
            // El texto por defecto es un espacio, como manda CSS Font Loading.
            let text = opt_str(cx, rt, c.arg(1))?.unwrap_or_else(|| " ".into());
            match cx.with_host(|h, d| h.font_check(d, &font, &text)) {
                Some(all) => boolean(all),
                None => {
                    let msg = format!("Failed to execute 'check' on 'FontFaceSet': Could not resolve '{}' as a font.", &*font);
                    Err(dom_err(cx, rt, "SyntaxError", &msg))
                }
            }
        });
    let fonts = events::handler_props(fonts, &["loading", "loadingdone", "loadingerror"]);
    fonts.obj(rt, reg);
    let vv = Cls::new(cx, "VisualViewport")
        .parent(reg.get("EventTarget"))
        .getter("width", vp(|v, _| v.width))
        .getter("height", vp(|v, _| v.height))
        .getter("offsetLeft", |_, _, _| num(0.0))
        .getter("offsetTop", |_, _, _| num(0.0))
        .getter("pageLeft", vp(|_, s| s.scroll_left))
        .getter("pageTop", vp(|_, s| s.scroll_top))
        .getter("scale", |_, _, _| num(1.0));
    let vv = events::handler_props(vv, &["resize", "scroll", "scrollend"]);
    vv.obj(rt, reg);
    Ok(())
}

/// Coloca los objetos en la ventana, el documento y el navegador.
pub(crate) fn install(cx: &Rc<Cx>, rt: &mut Runtime, worker: bool) -> Res<()> {
    // Elementos con nombre: objeto entre `Window.prototype` y `EventTarget.prototype`.
    let wp = rt.new_host_object(cx.c().get("WindowProperties"), 0);
    let winp = rt.class_prototype(cx.c().get("Window"));
    let etp = rt.class_prototype(cx.c().get("EventTarget"));
    let sp = cx.misc(rt, "setProto");
    call(cx, rt, sp, Value::UNDEFINED, &[wp, etp])?;
    call(cx, rt, sp, Value::UNDEFINED, &[winp, wp])?;
    // Su nombre de clase (WebIDL, "named properties object").
    let tag = rt
        .eval_internal("(d=>o=>d(o,Symbol.toStringTag,{__proto__:null,value:'WindowProperties',configurable:true}))(Object.defineProperty)", "sillar:extras")
        .map_err(|e| cx.jerr(e))?;
    call(cx, rt, tag, Value::UNDEFINED, &[wp])?;
    (crate::areas::areas().perf_install)(cx, rt)?;
    let def = rt
        .eval_internal("(d=>(o,n,g)=>d(o,n,{__proto__:null,get:g,enumerable:true,configurable:true}))(Object.defineProperty)", "sillar:extras")
        .map_err(|e| cx.jerr(e))?;
    let c4 = cx.clone();
    let g = rt.new_function("get visualViewport", 0, move |rt, _| viewport_obj(&c4, rt));
    let k = rt.string("visualViewport")?;
    call(cx, rt, def, Value::UNDEFINED, &[winp, k, g])?;
    let navp = rt.class_prototype(cx.c().get("Navigator"));
    let c5 = cx.clone();
    let f = rt.new_function("sendBeacon", 1, move |rt, call| (crate::areas::areas().send_beacon)(&c5, rt, call));
    rt.define_property(navp, "sendBeacon", f, false).map_err(|e| cx.jerr(e))?;
    (crate::areas::areas().fonts_install)(cx, rt, worker)?;
    (crate::areas::areas().navigation_install)(cx, rt)?;
    let _ = Tgt::Window;
    Ok(())
}
