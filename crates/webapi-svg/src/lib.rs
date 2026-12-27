//! DOM de SVG: geometria de los elementos (`getBBox`, `getCTM`, trazados), medidas del texto y,
//! en `svgdom.js`, los valores animables (`SVGAnimatedLength` y compania). La geometria y la
//! colocacion del texto las calcula el integrador en unidades de usuario. El nucleo crea las
//! interfaces de cada elemento y llama aqui por sus enganches.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod matrix;

use sillar_dom::{Namespace, NodeId};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::element::this_element;
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_core::range::set_selection_points;
use sillar_webapi_host::host::{Rect, SvgChar};
use std::rc::Rc;

/// Un `SVGRect` nuevo con los numeros de `r`.
fn svg_rect(cx: &Cx, rt: &mut Runtime, r: Rect) -> HostResult {
    let f = cx.misc(rt, "svgRect");
    rt.call_raw(f, Value::UNDEFINED, &[r.x, r.y, r.width, r.height].map(Value::number))
}

/// `SVGGraphicsElement.getBBox()`: caja de lo que dibuja, sin trazo. Vacia si no dibuja nada.
fn get_bbox(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = this_element(cx, rt, call)?;
    let g = cx.with_host(|h, d| h.svg_geometry(d, n, None));
    svg_rect(cx, rt, g.and_then(|g| g.bbox).unwrap_or(Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 }))
}

/// El principio de los errores de `SVGGeometryElement`.
fn geometry_error(method: &str, message: &str) -> String {
    format!("Failed to execute '{method}' on 'SVGGeometryElement': {message}")
}

fn get_total_length(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = this_element(cx, rt, call)?;
    if !cx.doc().is_connected(n) {
        return Err(dom_err(cx, rt, "InvalidStateError", &geometry_error("getTotalLength", "This element is non-rendered element.")));
    }
    let g = cx.with_host(|h, d| h.svg_geometry(d, n, None));
    Ok(Value::number(g.map_or(0.0, |g| g.length)))
}

fn get_point_at_length(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = this_element(cx, rt, call)?;
    need(cx, rt, call, 1, "getPointAtLength")?;
    let d = to_num(cx, rt, call.arg(0))?;
    if !d.is_finite() {
        return Err(cx.type_error(rt, &geometry_error("getPointAtLength", "The provided float value is non-finite.")));
    }
    if !cx.doc().is_connected(n) {
        return Err(dom_err(cx, rt, "InvalidStateError", &geometry_error("getPointAtLength", "The element is in an inactive document.")));
    }
    let g = cx.with_host(|h, doc| h.svg_geometry(doc, n, Some(d)));
    let Some((x, y)) = g.and_then(|g| g.point) else {
        return Err(dom_err(cx, rt, "InvalidStateError", &geometry_error("getPointAtLength", "The element's path is empty.")));
    };
    point(cx, rt, x, y)
}

/// `isPointInFill` y `isPointInStroke`, con un `DOMPointInit` en unidades de usuario.
fn is_point_in(cx: &Cx, rt: &mut Runtime, call: &CallInfo, stroke: bool) -> HostResult {
    let n = this_element(cx, rt, call)?;
    let p = call.arg(0);
    let mut at = [0.0, 0.0];
    if p.is_object() {
        for (slot, name) in at.iter_mut().zip(["x", "y"]) {
            let v = rt.get_property(p, name).map_err(|e| cx.jerr(e))?;
            if v != Value::UNDEFINED {
                *slot = to_num(cx, rt, v)?;
            }
        }
    } else if !(p == Value::UNDEFINED || p == Value::NULL) {
        let method = if stroke { "isPointInStroke" } else { "isPointInFill" };
        return Err(cx.type_error(rt, &geometry_error(method, "The provided value is not of type 'DOMPointInit'.")));
    }
    let inside = cx.doc().is_connected(n) && cx.with_host(|h, d| h.svg_point_in(d, n, (at[0], at[1]), stroke));
    Ok(Value::boolean(inside))
}

fn point(cx: &Cx, rt: &mut Runtime, x: f64, y: f64) -> Res<Value> {
    let f = cx.misc(rt, "svgPoint");
    rt.call_raw(f, Value::UNDEFINED, &[Value::number(x), Value::number(y)])
}

/// `getCTM()` y `getScreenCTM()`.
fn get_ctm(cx: &Cx, rt: &mut Runtime, call: &CallInfo, screen: bool) -> HostResult {
    let n = this_element(cx, rt, call)?;
    let Some((near, outer)) = cx.with_host(|h, d| h.svg_ctm(d, n)) else { return Ok(Value::NULL) };
    let values: Vec<Value> = (if screen { outer } else { near }).iter().map(|v| Value::number(*v)).collect();
    let values = array(rt, &values)?;
    let f = cx.misc(rt, "svgMatrix");
    rt.call_raw(f, Value::UNDEFINED, &[values])
}

pub fn graphics(c: Cls) -> Cls {
    c.method("getBBox", 0, get_bbox)
        .method("getCTM", 0, |cx, rt, call| get_ctm(cx, rt, call, false))
        .method("getScreenCTM", 0, |cx, rt, call| get_ctm(cx, rt, call, true))
}

/// Los caracteres del `<text>` o `<tspan>` sobre el que se llama.
fn chars(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Vec<SvgChar>> {
    let n = this_element(cx, rt, call)?;
    Ok(cx.with_host(|h, d| h.svg_text(d, n)))
}

/// Un `unsigned long`: un negativo da la vuelta.
fn unsigned(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<usize> {
    let v = to_num(cx, rt, v)?;
    Ok(if v.is_finite() { v.trunc().rem_euclid(4_294_967_296.0) as usize } else { 0 })
}

/// `IndexSizeError` si el caracter `i` de `len` no existe.
fn check_index(cx: &Cx, rt: &mut Runtime, i: usize, len: usize, method: &str) -> Res<usize> {
    if i < len {
        return Ok(i);
    }
    let than = if i == len { "greater than or equal to" } else { "greater than" };
    let text = format!("Failed to execute '{method}' on 'SVGTextContentElement': The charnum provided ({i}) is {than} the maximum bound ({len}).");
    Err(dom_err(cx, rt, "IndexSizeError", &text))
}

/// El primer argumento como indice de caracter.
fn char_index(cx: &Cx, rt: &mut Runtime, call: &CallInfo, len: usize, method: &str) -> Res<usize> {
    let i = unsigned(cx, rt, call.arg(0))?;
    check_index(cx, rt, i, len, method)
}

fn one_char(cx: &Cx, rt: &mut Runtime, call: &CallInfo, method: &str) -> Res<SvgChar> {
    need(cx, rt, call, 1, method)?;
    let c = chars(cx, rt, call)?;
    let i = char_index(cx, rt, call, c.len(), method)?;
    Ok(c[i])
}

/// Suma de avances; la segunda mitad de un par sustituto no vuelve a contar.
fn advance(chars: &[SvgChar]) -> f64 {
    chars.iter().enumerate().filter(|(i, c)| *i == 0 || !c.trailing).map(|(_, c)| c.advance).sum()
}

/// `SVGTextContentElement`: medidas sobre el texto ya colocado.
pub fn text_content(c: Cls) -> Cls {
    c.method("getNumberOfChars", 0, |cx, rt, call| Ok(Value::number(chars(cx, rt, call)?.len() as f64)))
        .method("getComputedTextLength", 0, |cx, rt, call| Ok(Value::number(advance(&chars(cx, rt, call)?))))
        .method("getSubStringLength", 2, |cx, rt, call| {
            need(cx, rt, call, 2, "getSubStringLength")?;
            let c = chars(cx, rt, call)?;
            let i = char_index(cx, rt, call, c.len(), "getSubStringLength")?;
            let n = unsigned(cx, rt, call.arg(1))?;
            Ok(Value::number(advance(&c[i..i.saturating_add(n).min(c.len())])))
        })
        .method("selectSubString", 2, |cx, rt, call| {
            need(cx, rt, call, 2, "selectSubString")?;
            let node = this_element(cx, rt, call)?;
            let from = unsigned(cx, rt, call.arg(0))?;
            let count = unsigned(cx, rt, call.arg(1))?;
            let len = chars(cx, rt, call)?.len();
            check_index(cx, rt, from, len, "selectSubString")?;
            if let Some((anchor, focus)) = cx.with_host(|h, d| h.svg_text_span(d, node, from, count)) {
                set_selection_points(cx, rt, anchor, focus)?;
            }
            UNDEF
        })
        .method("getStartPositionOfChar", 1, |cx, rt, call| {
            let c = one_char(cx, rt, call, "getStartPositionOfChar")?;
            point(cx, rt, c.start.0, c.start.1)
        })
        .method("getEndPositionOfChar", 1, |cx, rt, call| {
            let c = one_char(cx, rt, call, "getEndPositionOfChar")?;
            point(cx, rt, c.end.0, c.end.1)
        })
        .method("getExtentOfChar", 1, |cx, rt, call| {
            let c = one_char(cx, rt, call, "getExtentOfChar")?;
            svg_rect(cx, rt, c.extent)
        })
        .method("getRotationOfChar", 1, |cx, rt, call| Ok(Value::number(one_char(cx, rt, call, "getRotationOfChar")?.rotate)))
        .method("getCharNumAtPosition", 0, |cx, rt, call| {
            let p = call.arg(0);
            let mut at = [0.0, 0.0];
            if p.is_object() {
                for (slot, name) in at.iter_mut().zip(["x", "y"]) {
                    let v = rt.get_property(p, name).map_err(|e| cx.jerr(e))?;
                    if v != Value::UNDEFINED {
                        *slot = to_num(cx, rt, v)?;
                    }
                }
            }
            let inside = |r: Rect| at[0] >= r.x && at[0] < r.x + r.width && at[1] >= r.y && at[1] < r.y + r.height;
            // El que se pinta encima es el ultimo.
            let found = chars(cx, rt, call)?.iter().enumerate().filter(|(_, c)| !c.trailing && inside(c.extent)).map(|(i, _)| i).next_back();
            Ok(Value::number(found.map_or(-1.0, |i| i as f64)))
        })
}

/// Las primitivas de filtro que se pintan (ver `sillar-svg`), con su interfaz. Las demas quedan en
/// `SVGElement`: un nombre que no hiciera nada seria peor que no tenerlo.
const FILTERS: &[(&str, &str)] = &[
    ("feBlend", "SVGFEBlendElement"),
    ("feColorMatrix", "SVGFEColorMatrixElement"),
    ("feComponentTransfer", "SVGFEComponentTransferElement"),
    ("feComposite", "SVGFECompositeElement"),
    ("feConvolveMatrix", "SVGFEConvolveMatrixElement"),
    ("feDiffuseLighting", "SVGFEDiffuseLightingElement"),
    ("feDistantLight", "SVGFEDistantLightElement"),
    ("feDisplacementMap", "SVGFEDisplacementMapElement"),
    ("feDropShadow", "SVGFEDropShadowElement"),
    ("feFlood", "SVGFEFloodElement"),
    ("feGaussianBlur", "SVGFEGaussianBlurElement"),
    ("feImage", "SVGFEImageElement"),
    ("feMerge", "SVGFEMergeElement"),
    ("feMergeNode", "SVGFEMergeNodeElement"),
    ("feMorphology", "SVGFEMorphologyElement"),
    ("feOffset", "SVGFEOffsetElement"),
    ("fePointLight", "SVGFEPointLightElement"),
    ("feSpecularLighting", "SVGFESpecularLightingElement"),
    ("feSpotLight", "SVGFESpotLightElement"),
    ("feTile", "SVGFETileElement"),
    ("feTurbulence", "SVGFETurbulenceElement"),
    ("feFuncR", "SVGFEFuncRElement"),
    ("feFuncG", "SVGFEFuncGElement"),
    ("feFuncB", "SVGFEFuncBElement"),
    ("feFuncA", "SVGFEFuncAElement"),
];

/// La interfaz de un elemento de `FILTERS`.
pub fn tag_interface(tag: &str) -> Option<&'static str> {
    FILTERS.iter().find(|f| f.0 == tag).map(|f| f.1)
}

/// Define las interfaces de elemento de `FILTERS`; sus miembros los pone `svgdom.js`.
pub fn elements(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let element = reg.get("SVGElement");
    let base = Cls::new(cx, "SVGComponentTransferFunctionElement").parent(element).node(rt, reg);
    for (_, name) in FILTERS {
        let parent = if name.starts_with("SVGFEFunc") { base } else { element };
        Cls::new(cx, name).parent(parent).node(rt, reg);
    }
    Ok(())
}

/// Define las clases de valores de SVG y sus propiedades en los elementos.
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    matrix::install(cx, rt)?;
    let element = |cx: &Cx, rt: &mut Runtime, v: Value| -> Res<NodeId> {
        match cx.node_of(rt, v).filter(|n| cx.doc().element(*n).is_some_and(|e| e.namespace == Namespace::Svg)) {
            Some(n) => Ok(n),
            None => Err(cx.type_error(rt, "Illegal invocation")),
        }
    };
    let c1 = cx.clone();
    let viewport = rt.new_function("", 1, move |rt, call| {
        let n = element(&c1, rt, call.arg(0))?;
        let (w, h, em) = c1.with_host(|h, d| h.svg_viewport(d, n));
        array(rt, &[Value::number(w), Value::number(h), Value::number(em)])
    });
    // `zoom(el, escala, x, y)`: cambia lo que se de, si es el `<svg>` mas externo, y dice
    // `[externo, escala, x, y]`.
    let cz = cx.clone();
    let zoom = rt.new_function("", 4, move |rt, call| {
        let n = element(&cz, rt, call.arg(0))?;
        let (svg, outer) = {
            let d = cz.doc();
            let svg = d.element(n).is_some_and(|e| e.name == *"svg");
            let outer = d.get(n).and_then(|x| x.parent()).is_none_or(|p| d.element(p).is_none_or(|e| e.namespace != Namespace::Svg));
            (svg, outer)
        };
        if !svg {
            return Err(cz.type_error(rt, "Illegal invocation"));
        }
        let mut now = if outer { cz.doc().svg_zoom(n) } else { [1.0, 0.0, 0.0] };
        let mut changed = false;
        for (k, v) in now.iter_mut().enumerate() {
            let given = call.arg(k + 1);
            if outer && !given.is_undefined() {
                *v = to_num(&cz, rt, given)? as f32;
                changed = true;
            }
        }
        if changed {
            cz.doc_mut().set_svg_zoom(n, now);
            cz.with_host(|h, _| h.vectors_changed());
        }
        let [s, x, y] = now.map(|v| Value::number(f64::from(v)));
        array(rt, &[Value::boolean(outer), s, x, y])
    });
    let c2 = cx.clone();
    let anim_string = rt.new_function("", 2, move |rt, call| {
        element(&c2, rt, call.arg(0))?;
        let c = c2.c().get("SVGAnimatedString");
        let o = c2.new_obj(rt, c, ObjData::Plain)?;
        c2.slot_set(rt, o, "el", call.arg(0))?;
        c2.slot_set(rt, o, "attr", call.arg(1))?;
        Ok(o)
    });
    let [later, ran] = sillar_webapi_core::deferred::helpers(cx, rt);
    let [class_of, member, constants, capture] = sillar_webapi_core::deferred::completers(cx, rt);
    // `SVGPoint`, `SVGRect` y `SVGMatrix`, que usan los dos: el anfitrion y `svgdom.js`.
    let f = rt.eval_internal(include_str!("tipos.js"), "sillar:svgtipos").map_err(|e| cx.jerr(e))?;
    let types = rt.call_raw(f, Value::UNDEFINED, &[class_of, member, later, ran])?;
    for (k, name) in [("point", "svgPoint"), ("rect", "svgRect"), ("matrix", "svgMatrix")] {
        let v = sillar_webapi_core::bind::get(cx, rt, types, k)?;
        cx.set_misc(rt, name, v);
    }
    let f = rt.eval_internal(include_str!("svgdom.js"), "sillar:svgdom").map_err(|e| cx.jerr(e))?;
    rt.call_raw(f, Value::UNDEFINED, &[viewport, anim_string, later, ran, class_of, member, constants, capture, types, zoom])?;
    Ok(())
}

pub fn geometry(c: Cls) -> Cls {
    c.method("getTotalLength", 0, get_total_length)
        .method("getPointAtLength", 1, get_point_at_length)
        .method("isPointInFill", 0, |cx, rt, call| is_point_in(cx, rt, call, false))
        .method("isPointInStroke", 0, |cx, rt, call| is_point_in(cx, rt, call, true))
}
