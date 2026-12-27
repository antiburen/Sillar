//! CSS Custom Highlight API: `Highlight`, `HighlightRegistry` y `CSS.highlights`. Los objetos estan
//! en `highlights.js`, que no corre hasta que la pagina usa alguno; el motor lee de aqui lo que hay
//! que pintar ([`highlights`]), con los extremos que los rangos tengan en ese momento.

use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::{call, get, own_list, to_num, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use std::rc::Rc;

/// Rangos que se pintan como mucho, entre todos los resaltados.
const MAX_RANGES: usize = 10_000;
/// Nombres registrados que se pintan como mucho.
const MAX_NAMES: usize = 64;

/// Un extremo de un rango: nodo y desplazamiento en unidades UTF-16.
pub type Point = (NodeId, u32);

/// Un resaltado registrado: su nombre y los extremos de sus rangos.
#[derive(Clone, PartialEq, Debug)]
pub struct HighlightRanges {
    pub name: Box<str>,
    pub ranges: Vec<(Point, Point)>,
}

/// Deja en la ventana los nombres y `CSS.highlights`, sin evaluar el guion.
#[doc(hidden)] // interno de sillar-webapi
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    // Solo en ventanas. La instalacion que sigue al cambio de ambito de un worker llega antes de
    // que conste que lo es: se le conoce por su clase base.
    if sillar_webapi_core::worker::is_worker(cx) || rt.own_data_property(global, "WorkerGlobalScope").is_some() {
        return Ok(());
    }
    for name in ["Highlight", "HighlightRegistry"] {
        let c = cx.clone();
        rt.define_lazy_property(global, name, false, move |rt, _| {
            let api = ensure(&c, rt)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    if let Some(css) = rt.own_data_property(global, "CSS") {
        let c = cx.clone();
        let getter = rt.new_function("get highlights", 0, move |rt, _| {
            let api = ensure(&c, rt)?;
            let registry = get(&c, rt, api, "registry")?;
            call(&c, rt, registry, Value::UNDEFINED, &[])
        });
        rt.define_accessor(css, "highlights", getter, Value::UNDEFINED).map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// Evalua el guion (una vez por ventana) y devuelve su objeto con lo que define.
fn ensure(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<Value> {
    let api = cx.misc(rt, "highlightApi");
    if api.is_object() {
        return Ok(api);
    }
    let init = rt.eval_internal(include_str!("highlights.js"), "sillar:highlights").map_err(|e| cx.jerr(e))?;
    // Lo de abajo ejecuta codigo: el guion se sujeta mientras.
    let keep_init = rt.root(init);
    let c = cx.clone();
    let changed = rt.new_function("changed", 1, move |rt, call| changed(&c, rt, call));
    let keep = rt.root(changed);
    let c = cx.clone();
    let hit = rt.new_function("hit", 3, move |rt, call| hit(&c, rt, call));
    let keep_hit = rt.root(hit);
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let helpers = sillar_webapi_core::deferred::helpers(cx, rt);
    let api = call(cx, rt, init, Value::UNDEFINED, &[changed, hit, originals, helpers[1]])?;
    cx.set_misc(rt, "highlightApi", api);
    drop((keep, keep_hit, keep_init));
    Ok(api)
}

/// `changed()`: algo registrado cambio; la lista que habia ya no vale.
fn changed(cx: &Rc<Cx>, rt: &mut Runtime, _: &CallInfo) -> HostResult {
    cx.set_misc(rt, "highlightStale", Value::boolean(true));
    Ok(Value::UNDEFINED)
}

/// Lo registrado, `[[nombre, rangos], ...]` de abajo arriba, rehecho si cambio desde la ultima
/// vez. Solo ejecuta el guion, que no lee nada que la pagina pueda cambiar.
fn list(cx: &Cx, rt: &mut Runtime) -> Res<Value> {
    if cx.misc(rt, "highlightStale") != Value::boolean(true) {
        return Ok(cx.misc(rt, "highlightList"));
    }
    cx.set_misc(rt, "highlightStale", Value::boolean(false));
    let api = cx.misc(rt, "highlightApi");
    let build = get(cx, rt, api, "build")?;
    let caps = [Value::number(MAX_NAMES as f64), Value::number(MAX_RANGES as f64)];
    let list = call(cx, rt, build, Value::UNDEFINED, &caps)?;
    cx.set_misc(rt, "highlightList", list);
    Ok(list)
}

/// Rangos copiados hasta ahora en las listas que ha pedido el motor.
#[doc(hidden)] // para las pruebas
pub fn highlight_work(cx: &Cx, rt: &mut Runtime) -> f64 {
    let api = cx.misc(rt, "highlightApi");
    if !api.is_object() {
        return 0.0;
    }
    let work = get(cx, rt, api, "work").and_then(|f| call(cx, rt, f, Value::UNDEFINED, &[]));
    work.and_then(|v| to_num(cx, rt, v)).unwrap_or(0.0)
}

/// `hit(rango, x, y)`: si el punto de la ventana cae en alguna de sus cajas, las mismas de
/// `getClientRects()`, que un `StaticRange` no tiene. En Rust, sin pasar por los lectores de
/// `DOMRect`, que la pagina puede cambiar.
fn hit(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some((start, end)) = sillar_webapi_core::range::range_points(cx, rt, call.arg(0)) else { return Ok(Value::boolean(false)) };
    let (x, y) = (to_num(cx, rt, call.arg(1))?, to_num(cx, rt, call.arg(2))?);
    let rects = cx.with_host(|h, d| h.range_rects(d, start, end));
    Ok(Value::boolean(rects.iter().any(|r| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height)))
}

/// Lo que hay registrado en `CSS.highlights`, de abajo arriba. Vacio (y sin coste) si la pagina no
/// lo ha usado.
pub fn highlights(cx: &Cx, rt: &mut Runtime) -> Vec<HighlightRanges> {
    // Listas hechas por el guion: leerlas no ejecuta nada de la pagina.
    match list(cx, rt) {
        Ok(list) if list.is_object() => read(cx, rt, list).unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn read(cx: &Cx, rt: &mut Runtime, list: Value) -> Res<Vec<HighlightRanges>> {
    let mut out = Vec::new();
    let mut left = MAX_RANGES;
    for entry in own_list(cx, rt, list)?.into_iter().take(MAX_NAMES) {
        let pair = own_list(cx, rt, entry)?;
        let [name, ranges] = pair[..] else { continue };
        let name = to_str(cx, rt, name)?;
        let ranges = own_list(cx, rt, ranges)?;
        let count = ranges.len().min(left);
        left -= count;
        let points = ranges[..count].iter().filter_map(|&r| sillar_webapi_core::range::range_points(cx, rt, r)).collect();
        out.push(HighlightRanges { name: name.to_string().into(), ranges: points });
    }
    Ok(out)
}
