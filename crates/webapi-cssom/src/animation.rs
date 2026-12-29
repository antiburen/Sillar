//! Web Animations (`Element.animate()` y compania). La API y el reloj estan en
//! `animations.js`; aqui solo se pasa al integrador lo que hay que pintar.

use crate::timeline;
use sillar_css::PseudoElement;
use sillar_css::values::{AnimationDirection, AnimationFillMode, CssValue, TimelineRangeName};
use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::blank::{Holder, holder};
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_host::host::{CssAnimation, CssControl, ScriptAnimation};
use sillar_webapi_host::timeline::LinkClock;
use std::rc::Rc;

/// Fotogramas clave por animacion y bytes de declaraciones por fotograma como maximo.
const MAX_KEYFRAMES: u32 = 256;
const MAX_KEYFRAME_TEXT: usize = 64 << 10;

#[doc(hidden)] // interno de sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    Cls::new(cx, "SillarAnimHost")
        .static_method("set", 3, set)
        .static_method("element", 1, element)
        .static_method("frameTime", 0, frame_time)
        .static_method("onFrame", 1, on_frame)
        .static_method("task", 0, task)
        .static_method("computed", 2, computed)
        .static_method("list", 2, css_list)
        .static_method("get", 1, css_get)
        .static_method("eventId", 1, event_id)
        .static_method("frames", 1, css_frames)
        .static_method("control", 7, css_control)
        .static_method("onCss", 1, on_css)
        .static_method("sample", 7, timeline::sample)
        .static_method("cssTimeline", 1, timeline::css_timeline)
        .static_method("parseRange", 2, timeline::parse_range)
        .static_method("parseInset", 1, timeline::parse_inset)
        .static_method("pseudo", 1, pseudo_selector)
        .plain(rt, reg);
    let setup = rt.eval_internal(include_str!("animations.js"), "sillar:animations").map_err(|e| cx.jerr(e))?;
    let natives = sillar_webapi_core::deferred::helpers(cx, rt);
    let bind = rt.call_raw(setup, Value::UNDEFINED, &natives)?;
    cx.set_misc(rt, "animBind", bind);
    Ok(())
}

fn prop(cx: &Cx, rt: &mut Runtime, o: Value, k: &str) -> Res<Value> {
    rt.get_property(o, k).map_err(|e| cx.jerr(e))
}
fn prop_num(cx: &Cx, rt: &mut Runtime, o: Value, k: &str) -> Res<f32> {
    let v = prop(cx, rt, o, k)?;
    Ok(to_num(cx, rt, v)? as f32)
}
fn prop_str(cx: &Cx, rt: &mut Runtime, o: Value, k: &str) -> Res<String> {
    let v = prop(cx, rt, o, k)?;
    Ok(opt_str(cx, rt, v)?.unwrap_or_default())
}

/// Entrega a `animations.js` los globales de la ventana, ya todos puestos y antes de la pagina.
#[doc(hidden)] // interno de sillar-webapi
pub fn bind_globals(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let f = cx.misc(rt, "animBind");
    rt.call_raw(f, Value::UNDEFINED, &[])?;
    Ok(())
}

/// `SillarAnimHost.frameTime()`: instante del fotograma de animacion en curso, o `null` fuera de el.
fn frame_time(cx: &Cx, _: &mut Runtime, _: &CallInfo) -> HostResult {
    Ok(cx.page.borrow().ev.frame_time.map_or(Value::NULL, Value::number))
}

/// `SillarAnimHost.computed(elemento, propiedad)`: el valor computado, sin resolver contra la caja
/// como hace `getComputedStyle`; es lo que escribe `commitStyles`.
fn computed(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some((home, node)) = target(cx, rt, call.arg(0)) else { return UNDEF };
    let name = opt_str(cx, rt, call.arg(1))?.unwrap_or_default();
    let value = home.with_host(|h, d| h.computed_style(d, node, None)).map(|s| s.resolved_value(&name)).unwrap_or_default();
    sv(rt, &value)
}

/// `SillarAnimHost.task()`: numero de la tarea en curso.
fn task(_: &Cx, _: &mut Runtime, _: &CallInfo) -> HostResult {
    Ok(Value::number(sillar_webapi_core::eventloop::task_serial() as f64))
}

/// `SillarAnimHost.onFrame(f)`: `f` corre al empezar cada fotograma (ver `Ev::anim_hook`).
fn on_frame(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let f = call.arg(0);
    if rt.type_of(f) == sillar_js::ValueType::Function {
        let r = rt.root(f);
        cx.page.borrow_mut().ev.anim_hook = Some(r);
    }
    UNDEF
}

/// El pseudoelemento que nombra un `pseudoElement`; los antiguos valen tambien con un solo `:`.
fn pseudo_of(text: &str) -> Option<PseudoElement> {
    let (name, short) = match text.strip_prefix("::") {
        Some(name) => (name, false),
        None => (text.strip_prefix(':')?, true),
    };
    let p = PseudoElement::from_name(name)?;
    let old = matches!(p, PseudoElement::Before | PseudoElement::After | PseudoElement::FirstLine | PseudoElement::FirstLetter);
    (p != PseudoElement::Unknown && (!short || old)).then_some(p)
}

/// `::view-transition-group(nombre)` y sus hermanos. Que numero es cada nombre solo lo sabe la
/// transicion en curso.
fn named_transition(text: &str) -> bool {
    let inner = text.strip_prefix("::view-transition-").and_then(|t| t.strip_suffix(')'));
    inner.and_then(|t| t.split_once('(')).is_some_and(|(kind, name)| {
        matches!(kind, "group" | "image-pair" | "old" | "new")
            && name.chars().next().is_some_and(|c| !c.is_ascii_digit())
            && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_') || !c.is_ascii())
    })
}

/// `SillarAnimHost.pseudo(texto)`: el `pseudoElement` normalizado, o `null` si no lo es.
fn pseudo_selector(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let text = to_str(cx, rt, call.arg(0))?;
    match pseudo_of(&text) {
        Some(p) => Ok(rt.string(&format!("::{}", p.name()))?),
        None if named_transition(&text) => Ok(rt.string(&text)?),
        None => Ok(Value::NULL),
    }
}

fn number(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<f32> {
    let n = to_num(cx, rt, v)? as f32;
    Ok(if n.is_nan() { 0.0 } else { n })
}

/// Los campos de una transicion o animacion, en el orden en que los lee `animations.js`. Los
/// tiempos, en ms.
fn record(cx: &Cx, rt: &mut Runtime, a: &CssAnimation) -> Res<Value> {
    let ms = |s: f32| Value::number(f64::from(s) * 1000.0);
    let items = [
        Value::number(a.id as f64),
        cx.wrap(rt, a.node)?,
        match a.pseudo {
            Some(p) => {
                // Los de una transicion de vista, con su nombre.
                let named = if p.of_transition() { cx.with_host(|h, _| h.transition_pseudo_text(p)) } else { None };
                rt.string(&named.unwrap_or_else(|| format!("::{}", p.name())))?
            }
            None => Value::NULL,
        },
        Value::boolean(a.transition),
        rt.string(&a.name)?,
        ms(a.time),
        Value::boolean(a.paused),
        Value::number(f64::from(a.rate)),
        Value::number(f64::from(a.rev)),
        ms(a.delay),
        ms(a.duration),
        Value::number(f64::from(a.count)),
        rt.string(&a.direction.to_css())?,
        rt.string(&a.fill.to_css())?,
        rt.string(&a.easing.to_css())?,
        Value::boolean(a.finished),
        Value::boolean(a.cancelled),
        Value::boolean(a.removed),
        match &a.link {
            None => Value::UNDEFINED,
            Some(link) => timeline::css_link(rt, link)?,
        },
    ];
    array(rt, &items)
}

/// `SillarAnimHost.list(elemento | null, subtree)`.
fn css_list(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let target = cx.node_of(rt, call.arg(0));
    if target.is_none() && !call.arg(0).is_nullish() {
        return array(rt, &[]);
    }
    let subtree = rt.to_boolean(call.arg(1));
    let list = cx.with_host(|h, d| h.css_animations(d, target, subtree));
    let mut out = Vec::with_capacity(list.len());
    for a in &list {
        out.push(record(cx, rt, a)?);
    }
    array(rt, &out)
}

/// `SillarAnimHost.get(id)`: como esta ahora, o `null` si ya no existe.
fn css_get(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let id = to_num(cx, rt, call.arg(0))? as u64;
    match cx.with_host(|h, d| h.css_animation(d, id)) {
        Some(a) => Ok(record(cx, rt, &a)?),
        None => Ok(Value::NULL),
    }
}

/// `SillarAnimHost.eventId(evento)`: la animacion de la que avisa un evento del motor, o 0.
fn event_id(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let v = cx.slot_get(rt, call.arg(0), "animationId")?;
    Ok(if v.is_undefined() { Value::number(0.0) } else { v })
}

/// `SillarAnimHost.frames(id)`: `[posicion, curva, [[propiedad, valor]...], composicion, tramo]`
/// por fotograma; el tramo es `[nombre, porcentaje]` o `null`.
fn css_frames(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let id = to_num(cx, rt, call.arg(0))? as u64;
    let frames = cx.with_host(|h, d| h.css_keyframes(d, id));
    let mut out = Vec::with_capacity(frames.len());
    for f in frames {
        let mut values = Vec::with_capacity(f.values.len());
        for (name, value) in &f.values {
            let pair = [rt.string(name)?, rt.string(value)?];
            values.push(array(rt, &pair)?);
        }
        let composite = f.composite.map_or_else(|| "auto".to_string(), |c| c.to_css());
        let range = match f.range {
            Some((name, part)) => {
                let pair = [rt.string(name.as_str())?, Value::number(f64::from(part) * 100.0)];
                array(rt, &pair)?
            }
            None => Value::NULL,
        };
        let item = [Value::number(f64::from(f.offset)), rt.string(&f.easing.to_css())?, array(rt, &values)?, rt.string(&composite)?, range];
        out.push(array(rt, &item)?);
    }
    array(rt, &out)
}

/// `SillarAnimHost.control(id, orden, ...)`. Devuelve la revision, o `null` si ya no existe.
fn css_control(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let id = to_num(cx, rt, call.arg(0))? as u64;
    let what = to_str(cx, rt, call.arg(1))?;
    let control = match &*what {
        "cancel" => CssControl::Cancel,
        "detach" => CssControl::Detach,
        "linked" => {
            let (kind, value) = (number(cx, rt, call.arg(2))?, number(cx, rt, call.arg(3))?);
            CssControl::Linked {
                clock: match kind as i32 {
                    1 => LinkClock::Start(value),
                    2 => LinkClock::Hold(value),
                    _ => LinkClock::Auto,
                },
                rate: number(cx, rt, call.arg(4))?,
                paused: rt.to_boolean(call.arg(5)),
                own: rt.to_boolean(call.arg(6)),
            }
        }
        "range" => {
            let (start, end) = (to_str(cx, rt, call.arg(2))?, to_str(cx, rt, call.arg(3))?);
            CssControl::Range(Box::new(timeline::range_of(&start, &end)))
        }
        "playback" => CssControl::Playback {
            time: number(cx, rt, call.arg(2))? / 1000.0,
            rate: number(cx, rt, call.arg(3))?,
            paused: rt.to_boolean(call.arg(4)),
            own: rt.to_boolean(call.arg(5)),
        },
        _ => {
            // `null` es que el script no lo dio.
            let given = |cx: &Cx, rt: &mut Runtime, i: usize| -> Res<Option<f32>> {
                if call.arg(i).is_nullish() { Ok(None) } else { number(cx, rt, call.arg(i)).map(Some) }
            };
            let direction = opt_str(cx, rt, call.arg(5))?;
            let fill = opt_str(cx, rt, call.arg(6))?;
            CssControl::Timing {
                delay: given(cx, rt, 2)?.map(|v| v / 1000.0),
                duration: given(cx, rt, 3)?.map(|v| v / 1000.0),
                count: given(cx, rt, 4)?,
                direction: direction.and_then(|d| AnimationDirection::from_keyword(&d)),
                fill: fill.and_then(|f| AnimationFillMode::from_keyword(&f)),
            }
        }
    };
    Ok(cx.with_host(|h, d| h.css_control(d, id, control)).map_or(Value::NULL, |rev| Value::number(f64::from(rev))))
}

/// `SillarAnimHost.onCss(f)`: ver `Ev::css_anim_hook`.
fn on_css(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let f = call.arg(0);
    if rt.type_of(f) == sillar_js::ValueType::Function {
        let r = rt.root(f);
        cx.page.borrow_mut().ev.css_anim_hook = Some(r);
    }
    UNDEF
}

/// `SillarAnimHost.set(elemento, id, descripcion | null)`, solo para `animations.js`.
/// La ventana del nodo `v` y el nodo, sea de esta o de otra del mismo origen: alli esta lo que se
/// pinta y se mide.
fn target<'a>(cx: &'a Cx, rt: &Runtime, v: Value) -> Option<(Holder<'a>, NodeId)> {
    if let Some(n) = cx.node_of(rt, v) {
        return Some((Holder::Here(cx), n));
    }
    let home = holder(cx, rt, v);
    let n = home.node_of(rt, v)?;
    Some((home, n))
}

/// `SillarAnimHost.element(v)`: `v` es un elemento al que esta ventana alcanza.
fn element(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    Ok(Value::boolean(target(cx, rt, call.arg(0)).is_some_and(|(home, n)| home.doc().element(n).is_some())))
}

/// La clave con la que el motor de la ventana del elemento guarda la animacion `id` de `cx`: en un
/// documento ajeno lleva el realm de quien la pide, para no pisar las de ese documento.
fn engine_key(cx: &Cx, home: &Holder<'_>, id: u64) -> u64 {
    match (home, cx.realm.get()) {
        (Holder::There(..), Some(realm)) => {
            let mut h = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&realm, &mut h);
            id & u64::from(u32::MAX) | std::hash::Hasher::finish(&h) << 32 | 1 << 63
        }
        _ => id,
    }
}

fn set(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let Some((home, node)) = target(cx, rt, call.arg(0)) else { return UNDEF };
    let id = to_num(cx, rt, call.arg(1))?;
    if id.is_nan() || id < 0.0 {
        return UNDEF;
    }
    let id = engine_key(cx, &home, id as u64);
    let spec = call.arg(2);
    if !spec.is_object() {
        home.with_host(|h, d| h.script_animation(d, node, id, None));
        return UNDEF;
    }
    let list = prop(cx, rt, spec, "k")?;
    let len = prop_num(cx, rt, list, "length")?.clamp(0.0, MAX_KEYFRAMES as f32) as u32;
    let mut keyframes = Vec::with_capacity(len as usize);
    for i in 0..len {
        let f = rt.get_index(list, i).map_err(|e| cx.jerr(e))?;
        let at = rt.get_index(f, 0).map_err(|e| cx.jerr(e))?;
        let at = to_num(cx, rt, at)? as f32;
        let easing = rt.get_index(f, 1).map_err(|e| cx.jerr(e))?;
        let easing = if easing.is_nullish() { None } else { opt_str(cx, rt, easing)? };
        let css = rt.get_index(f, 2).map_err(|e| cx.jerr(e))?;
        let css = opt_str(cx, rt, css)?.unwrap_or_default();
        // En un tramo con nombre, la posicion es la parte de ese tramo.
        let range = rt.get_index(f, 3).map_err(|e| cx.jerr(e))?;
        let range = if range.is_nullish() { None } else { opt_str(cx, rt, range)? };
        let range = range.and_then(|n| TimelineRangeName::from_keyword(&n));
        if !at.is_finite() || css.len() > MAX_KEYFRAME_TEXT || easing.as_ref().is_some_and(|e| e.len() > 1024) {
            continue;
        }
        keyframes.push((sillar_css::KeyframeOffset { range, at }, easing, css));
    }
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let pseudo = prop_str(cx, rt, spec, "pe")?;
    let target = match pseudo_of(&pseudo) {
        None if named_transition(&pseudo) => match home.with_host(|h, _| h.transition_pseudo(&pseudo)) {
            // Sin transicion con ese nombre no hay a quien animar (y no es al elemento).
            None => {
                home.with_host(|h, d| h.script_animation(d, node, id, None));
                return UNDEF;
            }
            found => found,
        },
        known => known,
    };
    let anim = ScriptAnimation {
        pseudo: target,
        keyframes,
        duration: finite(prop_num(cx, rt, spec, "d")?),
        delay: finite(prop_num(cx, rt, spec, "de")?),
        iterations: prop_num(cx, rt, spec, "it")?.max(0.0),
        iteration_start: finite(prop_num(cx, rt, spec, "is")?).max(0.0),
        direction: AnimationDirection::from_keyword(&prop_str(cx, rt, spec, "dir")?).unwrap_or(AnimationDirection::Normal),
        fill: AnimationFillMode::from_keyword(&prop_str(cx, rt, spec, "fill")?).unwrap_or(AnimationFillMode::None),
        easing: prop_str(cx, rt, spec, "e")?.chars().take(1024).collect(),
        link: {
            let link = prop(cx, rt, spec, "l")?;
            // La linea es de este documento: el motor de otro no la tiene.
            timeline::script_link(cx, rt, link)?.filter(|_| matches!(home, Holder::Here(_)))
        },
        current_time: finite(prop_num(cx, rt, spec, "t")?),
        rate: finite(prop_num(cx, rt, spec, "r")?),
        paused: {
            let p = prop(cx, rt, spec, "p")?;
            rt.to_boolean(p)
        },
    };
    home.with_host(|h, d| h.script_animation(d, node, id, Some(&anim)));
    UNDEF
}
