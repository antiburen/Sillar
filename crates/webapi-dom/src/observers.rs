//! `ResizeObserver` e `IntersectionObserver`. La geometria la da el
//! integrador; el disparo lo pide con `Window::run_resize_observers` y
//! `Window::run_intersection_observers` en "update the rendering".

use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Runtime, Value, ValueType};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::blank::{Holder, holder};
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_core::observers::{ObsData, Target};
use sillar_webapi_host::host::{BoxSizes, Intersection, Rect, RootMargin};
use std::rc::Rc;

/// Vueltas maximas de `ResizeObserver` por fotograma.
const MAX_RESIZE_ROUNDS: u32 = 4;
/// Objetivos maximos por observador.
const MAX_TARGETS: usize = 1 << 16;

fn obs_of(cx: &Cx, rt: &Runtime, v: Value, intersection: bool) -> Option<u64> {
    let d = cx.obj_data(rt, v)?;
    matches!(cx.s.borrow().objs.get(d), Some(ObjData::Observer(o)) if o.intersection == intersection).then_some(d)
}
fn this_obs(cx: &Cx, rt: &mut Runtime, call: &CallInfo, intersection: bool) -> Res<u64> {
    match obs_of(cx, rt, call.this, intersection) {
        Some(d) => Ok(d),
        None => Err(cx.type_error(rt, "Illegal invocation")),
    }
}

/// Lista global de observadores activos (los mantiene vivos mientras observan).
fn registry(cx: &Cx, rt: &mut Runtime) -> Res<Value> {
    let g = rt.global_object();
    cx.slot_obj(rt, g, "observers")
}
fn set_active(cx: &Cx, rt: &mut Runtime, v: Value, d: u64, active: bool) -> Res<()> {
    let r = registry(cx, rt)?;
    if active {
        define(cx, rt, r, &d.to_string(), v)
    } else {
        rt.delete_property(r, &d.to_string()).map_err(|e| cx.jerr(e))?;
        Ok(())
    }
}

// Un elemento de otra ventana del mismo runtime y origen (el documento de un marco) lo mira un
// auxiliar de aquella, con su geometria, y lo que ve se entrega al observador de esta.

/// `v` si es un elemento de otra ventana que `cx` alcanza.
fn far_element<'a>(cx: &'a Cx, rt: &Runtime, v: Value) -> Option<(Holder<'a>, NodeId)> {
    let home = holder(cx, rt, v);
    let Holder::There(owner, _) = &home else { return None };
    let n = owner.node_of(rt, v).filter(|&n| owner.doc().element(n).is_some())?;
    Some((home, n))
}

/// El auxiliar de `this` en la ventana de `home` (ranura "far" de `this`, uno por realm); con
/// `make`, creandolo si falta.
fn helper(cx: &Cx, rt: &mut Runtime, this: Value, d: u64, home: &Holder<'_>, make: bool) -> Res<Option<Value>> {
    let Holder::There(owner, realm) = home else { return Ok(None) };
    let far = cx.slot_obj(rt, this, "far")?;
    let key = format!("{realm:?}");
    let v = get(cx, rt, far, &key)?;
    if v.is_object() || !make {
        return Ok(v.is_object().then_some(v));
    }
    // Los auxiliares de ventanas que ya no estan no se guardan: retendrian la ventana entera.
    for k in rt.own_property_names(far).map_err(|e| cx.jerr(e))? {
        let old = get(cx, rt, far, &k)?;
        if matches!(holder(cx, rt, old), Holder::Here(_)) {
            rt.delete_property(far, &k).map_err(|e| cx.jerr(e))?;
        }
    }
    let root = cx.slot_get(rt, this, "root")?;
    let data = match cx.s.borrow().objs.get(d) {
        Some(ObjData::Observer(o)) => {
            let there = if root.is_object() { owner.node_of(rt, root) } else { None };
            ObsData {
                intersection: o.intersection,
                targets: Vec::new(),
                root: there,
                far_root: root.is_object() && there.is_none(),
                helper: true,
                margin: o.margin.clone(),
                scroll_margin: o.scroll_margin.clone(),
                thresholds: o.thresholds.clone(),
                delay: o.delay,
                track_visibility: o.track_visibility,
            }
        }
        _ => return Ok(None),
    };
    let name = if data.intersection { "IntersectionObserver" } else { "ResizeObserver" };
    let v = home.enter(rt, |owner, rt| {
        let c = owner.c().get(name);
        let v = owner.new_obj(rt, c, ObjData::Observer(Box::new(data)))?;
        owner.slot_set(rt, v, "for", this)?;
        Ok::<_, Value>(v)
    })?;
    define(cx, rt, far, &key, v)?;
    Ok(Some(v))
}

fn observe(cx: &Cx, rt: &mut Runtime, call: &CallInfo, intersection: bool) -> HostResult {
    let d = this_obs(cx, rt, call, intersection)?;
    let far = far_element(cx, rt, call.arg(0));
    let local = || cx.node_of(rt, call.arg(0)).filter(|&n| cx.doc().element(n).is_some());
    let Some(n) = far.as_ref().map(|f| f.1).or_else(local) else {
        return Err(cx.type_error(rt, "Failed to execute 'observe': parameter 1 is not of type 'Element'."));
    };
    let box_kind = if intersection {
        0
    } else {
        match dict_str(cx, rt, call.arg(1), "box")?.as_deref() {
            None | Some("content-box") => 0,
            Some("border-box") => 1,
            Some("device-pixel-content-box") => 2,
            Some(_) => return Err(cx.type_error(rt, "The provided value is not a valid enum value of type ResizeObserverBoxOptions.")),
        }
    };
    match far {
        None => watch(cx, rt, call.this, d, n, box_kind)?,
        Some((home, n)) => {
            let Some(v) = helper(cx, rt, call.this, d, &home, true)? else { return UNDEF };
            home.enter(rt, |owner, rt| match obs_of(owner, rt, v, intersection) {
                Some(d) => watch(owner, rt, v, d, n, box_kind),
                None => Ok(()),
            })?;
        }
    }
    UNDEF
}

/// Apunta `n` como objetivo del observador `ov`, los dos de la ventana de `cx`.
fn watch(cx: &Cx, rt: &mut Runtime, ov: Value, d: u64, n: NodeId, box_kind: u8) -> Res<()> {
    {
        let mut s = cx.s.borrow_mut();
        let Some(ObjData::Observer(o)) = s.objs.get_mut(d) else { return Ok(()) };
        o.targets.retain(|t| t.node != n);
        if o.targets.len() >= MAX_TARGETS {
            drop(s);
            return Err(dom_err(cx, rt, "QuotaExceededError", "Too many observation targets."));
        }
        o.targets.push(Target { node: n, last: (-1.0, -1.0), box_kind, at: f64::NEG_INFINITY, visible: false });
    }
    let w = cx.wrap(rt, n)?;
    let t = cx.slot_obj(rt, ov, "t")?;
    define(cx, rt, t, &n.index().to_string(), w)?;
    set_active(cx, rt, ov, d, true)?;
    let implicit = match cx.s.borrow().objs.get(d) {
        Some(ObjData::Observer(o)) if o.intersection && o.root.is_none() && !o.far_root => Some(has_margin(o)),
        _ => None,
    };
    let mut page = cx.page.borrow_mut();
    (page.ev.observers, page.ev.observing) = (true, true);
    if let Some(margin) = implicit {
        page.ev.implicit_root.0 = true;
        page.ev.implicit_root.1 |= margin;
    }
    Ok(())
}

fn unobserve(cx: &Cx, rt: &mut Runtime, call: &CallInfo, intersection: bool) -> HostResult {
    let d = this_obs(cx, rt, call, intersection)?;
    if let Some((home, n)) = far_element(cx, rt, call.arg(0)) {
        if let Some(v) = helper(cx, rt, call.this, d, &home, false)? {
            home.enter(rt, |owner, rt| match obs_of(owner, rt, v, intersection) {
                Some(d) => unwatch(owner, rt, v, d, n),
                None => Ok(()),
            })?;
        }
        return UNDEF;
    }
    let Some(n) = cx.node_of(rt, call.arg(0)) else {
        return Err(cx.type_error(rt, "Failed to execute 'unobserve': parameter 1 is not of type 'Element'."));
    };
    unwatch(cx, rt, call.this, d, n)?;
    UNDEF
}

fn unwatch(cx: &Cx, rt: &mut Runtime, ov: Value, d: u64, n: NodeId) -> Res<()> {
    let empty = {
        let mut s = cx.s.borrow_mut();
        let Some(ObjData::Observer(o)) = s.objs.get_mut(d) else { return Ok(()) };
        o.targets.retain(|t| t.node != n);
        o.targets.is_empty()
    };
    let t = cx.slot_obj(rt, ov, "t")?;
    rt.delete_property(t, &n.index().to_string()).map_err(|e| cx.jerr(e))?;
    if empty {
        set_active(cx, rt, ov, d, false)?;
    }
    Ok(())
}

fn disconnect(cx: &Cx, rt: &mut Runtime, call: &CallInfo, intersection: bool) -> HostResult {
    let d = this_obs(cx, rt, call, intersection)?;
    let far = cx.slot_get(rt, call.this, "far")?;
    if far.is_object() {
        for key in rt.own_property_names(far).map_err(|e| cx.jerr(e))? {
            let v = get(cx, rt, far, &key)?;
            holder(cx, rt, v).enter(rt, |owner, rt| match obs_of(owner, rt, v, intersection) {
                Some(d) => forget(owner, rt, v, d),
                None => Ok(()),
            })?;
        }
        cx.slot_set(rt, call.this, "far", Value::UNDEFINED)?;
    }
    forget(cx, rt, call.this, d)?;
    UNDEF
}

/// Quita los objetivos del observador `ov` y lo que tuviera pendiente.
fn forget(cx: &Cx, rt: &mut Runtime, ov: Value, d: u64) -> Res<()> {
    if let Some(ObjData::Observer(o)) = cx.s.borrow_mut().objs.get_mut(d) {
        o.targets.clear();
    }
    let n = cx.nobj(rt)?;
    cx.slot_set(rt, ov, "t", n)?;
    let q = array(rt, &[])?;
    cx.slot_set(rt, ov, "q", q)?;
    set_active(cx, rt, ov, d, false)
}

/// El observador al que se avisa por `ov` y su ventana: el mismo, o aquel del que es auxiliar en
/// otra. `None` si la suya ya no se alcanza.
fn front<'a>(cx: &'a Cx, rt: &mut Runtime, ov: Value) -> Res<Option<(Value, Holder<'a>)>> {
    let of = cx.slot_get(rt, ov, "for")?;
    if !of.is_object() {
        return Ok(Some((ov, Holder::Here(cx))));
    }
    Ok(match holder(cx, rt, of) {
        Holder::Here(_) => None,
        home => Some((of, home)),
    })
}

fn active_observers(cx: &Cx, rt: &mut Runtime, intersection: bool) -> Res<Vec<(Value, u64)>> {
    let r = registry(cx, rt)?;
    let keys = rt.own_property_names(r).map_err(|e| cx.jerr(e))?;
    let mut out = Vec::new();
    for k in keys {
        let v = get(cx, rt, r, &k)?;
        if let Some(d) = obs_of(cx, rt, v, intersection) {
            out.push((v, d));
        }
    }
    Ok(out)
}

fn size_obj(cx: &Cx, rt: &mut Runtime, inline: f64, block: f64) -> HostResult {
    let c = cx.c().get("ResizeObserverSize");
    let v = cx.new_obj(rt, c, ObjData::Plain)?;
    cx.slot_set(rt, v, "inlineSize", Value::number(inline))?;
    cx.slot_set(rt, v, "blockSize", Value::number(block))?;
    Ok(v)
}

fn resize_entry(cx: &Cx, rt: &mut Runtime, target: Value, sizes: &BoxSizes) -> HostResult {
    let c = cx.c().get("ResizeObserverEntry");
    let e = cx.new_obj(rt, c, ObjData::Plain)?;
    cx.slot_set(rt, e, "target", target)?;
    let cr = sillar_webapi_core::geometry::dom_rect(cx, rt, sizes.content)?;
    cx.slot_set(rt, e, "contentRect", cr)?;
    for (k, s) in [("borderBoxSize", sizes.border_box), ("contentBoxSize", sizes.content_box), ("devicePixelContentBoxSize", sizes.device_pixel_content_box)] {
        let so = size_obj(cx, rt, s.0, s.1)?;
        let a = array(rt, &[so])?;
        let f = cx.misc(rt, "freeze");
        call(cx, rt, f, Value::UNDEFINED, &[a])?;
        cx.slot_set(rt, e, k, a)?;
    }
    Ok(e)
}

/// Una pasada de `ResizeObserver`. Devuelve si quedaron cambios sin entregar.
fn resize_round(cx: &Cx, rt: &mut Runtime) -> Res<bool> {
    let list = active_observers(cx, rt, false)?;
    let mut any = false;
    for (ov, d) in list {
        let targets: Vec<(NodeId, (f64, f64), u8)> = match cx.s.borrow().objs.get(d) {
            Some(ObjData::Observer(o)) => o.targets.iter().map(|t| (t.node, t.last, t.box_kind)).collect(),
            _ => continue,
        };
        let Some((to, home)) = front(cx, rt, ov)? else {
            // La ventana del observador ya no esta: el auxiliar se suelta.
            forget(cx, rt, ov, d)?;
            continue;
        };
        let mut entries = Vec::new();
        for (n, last, kind) in targets {
            if cx.doc().get(n).is_none() {
                continue;
            }
            let sizes = cx.with_host(|h, doc| h.box_sizes(doc, n)).unwrap_or_default();
            let cur = match kind {
                1 => sizes.border_box,
                2 => sizes.device_pixel_content_box,
                _ => sizes.content_box,
            };
            if cur == last {
                continue;
            }
            if let Some(ObjData::Observer(o)) = cx.s.borrow_mut().objs.get_mut(d)
                && let Some(t) = o.targets.iter_mut().find(|t| t.node == n)
            {
                t.last = cur;
            }
            let tw = cx.wrap(rt, n)?;
            let e = home.enter(rt, |cx, rt| resize_entry(cx, rt, tw, &sizes))?;
            entries.push(e);
        }
        if !entries.is_empty() {
            any = true;
            home.enter(rt, |cx, rt| {
                let a = array(rt, &entries)?;
                let cb = cx.slot_get(rt, to, "cb")?;
                cx.invoke(rt, cb, to, &[a, to])
            })?;
        }
    }
    Ok(any)
}

#[doc(hidden)] // interno de sillar-webapi
pub fn run_resize(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let mut rounds = 0;
    while resize_round(cx, rt)? {
        rounds += 1;
        if rounds >= MAX_RESIZE_ROUNDS {
            // Observadores que se realimentan: se corta y se avisa como los navegadores.
            let (ev, d) = sillar_webapi_core::events::new_trusted_event(cx, rt, "ErrorEvent", "error", false, true)?;
            sillar_webapi_core::events::with_event(cx, d, |e| {
                e.set_str("message", Some("ResizeObserver loop completed with undelivered notifications.".into()))
            });
            let g = rt.global_object();
            if sillar_webapi_core::events::dispatch(cx, rt, sillar_webapi_core::events::Tgt::Window, g, ev, d)? {
                cx.console(sillar_webapi_host::host::ConsoleLevel::Error, "ResizeObserver loop completed with undelivered notifications.");
            }
            break;
        }
    }
    Ok(())
}

fn parse_margin(s: &str) -> Option<[String; 4]> {
    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    for p in &parts {
        let ok = p.strip_suffix("px").or_else(|| p.strip_suffix('%')).is_some_and(|n| n.parse::<f64>().is_ok()) || *p == "0";
        if !ok {
            return None;
        }
    }
    let g = |i: usize| parts[i].to_string();
    Some(match parts.len() {
        1 => [g(0), g(0), g(0), g(0)],
        2 => [g(0), g(1), g(0), g(1)],
        3 => [g(0), g(1), g(2), g(1)],
        _ => [g(0), g(1), g(2), g(3)],
    })
}
/// `rootMargin` o `scrollMargin` de las opciones del constructor.
fn read_margin(cx: &Cx, rt: &mut Runtime, options: Value, name: &str) -> Res<[String; 4]> {
    let text = dict_str(cx, rt, options, name)?.unwrap_or_else(|| "0px".into());
    match parse_margin(&text) {
        Some(m) => Ok(m),
        None => {
            let message = format!("Failed to construct 'IntersectionObserver': {name} must be specified in pixels or percent.");
            Err(dom_err(cx, rt, "SyntaxError", &message))
        }
    }
}

/// Como lo dice el atributo: los cuatro lados, con `0px` donde se dio `0`.
fn margin_text(cx: &Cx, rt: &mut Runtime, call: &CallInfo, which: fn(&ObsData) -> &[String; 4]) -> HostResult {
    let d = this_obs(cx, rt, call, true)?;
    let m = match cx.s.borrow().objs.get(d) {
        Some(ObjData::Observer(o)) => which(o).join(" "),
        _ => String::new(),
    };
    let m = m.split(' ').map(|p| if p == "0" { "0px" } else { p }).collect::<Vec<_>>().join(" ");
    sv(rt, &m)
}

fn has_margin(o: &ObsData) -> bool {
    o.margin.iter().chain(&o.scroll_margin).any(|m| m.trim_end_matches(['p', 'x', '%']).parse::<f64>().is_ok_and(|v| v != 0.0))
}

fn root_margin(m: &[String; 4]) -> RootMargin {
    let mut out = RootMargin::default();
    for (i, s) in m.iter().enumerate() {
        match s.strip_suffix('%') {
            Some(p) => out.percent[i] = p.parse().unwrap_or(0.0),
            None => out.px[i] = s.trim_end_matches("px").parse().unwrap_or(0.0),
        }
    }
    out
}

/// Un objetivo que toca mirar en esta pasada.
struct Due {
    observer: usize,
    target: usize,
    node: NodeId,
    info: Intersection,
    ratio: f64,
}

/// Los pasos de "update intersection observations": primero se mira todo y se encolan las
/// entradas, y despues se avisa a cada observador que tenga alguna.
#[doc(hidden)] // interno de sillar-webapi
pub fn run_intersection(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let list = active_observers(cx, rt, true)?;
    let now = sillar_webapi_core::window_api::coarse_now(cx);
    let mut retry: Option<f64> = None;
    let mut tracking = false;
    let mut due = Vec::new();
    let mut thresholds = Vec::new();
    let mut fronts = Vec::new();
    let mut implicit = (false, false);
    for (k, &(ov, d)) in list.iter().enumerate() {
        let to = front(cx, rt, ov)?;
        if to.is_none() {
            forget(cx, rt, ov, d)?;
        }
        fronts.push(to);
        let (targets, far_root, root, margin, scroll, track) = match cx.s.borrow_mut().objs.get_mut(d) {
            Some(ObjData::Observer(o)) => {
                let delay = f64::from(o.delay);
                let mut targets = Vec::new();
                for (i, t) in o.targets.iter_mut().enumerate() {
                    // Aun no paso `delay` desde la ultima mirada: queda para entonces.
                    let next = t.at + delay;
                    if delay > 0.0 && now < next {
                        retry = Some(retry.map_or(next, |r| r.min(next)));
                    } else {
                        t.at = now;
                        targets.push((i, t.node));
                    }
                }
                tracking |= o.track_visibility && !o.targets.is_empty();
                if o.root.is_none() && !o.far_root && !o.targets.is_empty() {
                    implicit = (true, implicit.1 || has_margin(o));
                }
                thresholds.push(o.thresholds.clone());
                (targets, o.far_root, o.root, root_margin(&o.margin), root_margin(&o.scroll_margin), o.track_visibility)
            }
            _ => {
                thresholds.push(Vec::new());
                continue;
            }
        };
        for (at, n) in targets {
            if cx.doc().get(n).is_none() {
                continue;
            }
            let info = match far_root {
                true => Intersection::default(),
                false => cx.with_host(|h, doc| h.intersection(doc, n, root, margin, scroll)).unwrap_or_default(),
            };
            if info.pending {
                continue;
            }
            let area = |r: &Rect| r.width.max(0.0) * r.height.max(0.0);
            let ba = area(&info.bounding);
            let ratio = if ba > 0.0 {
                (area(&info.intersection) / ba).clamp(0.0, 1.0)
            } else if info.is_intersecting {
                1.0
            } else {
                0.0
            };
            due.push((Due { observer: k, target: at, node: n, info, ratio }, track));
        }
    }
    {
        let mut page = cx.page.borrow_mut();
        page.ev.tracking_visibility = tracking;
        page.ev.implicit_root = implicit;
        page.ev.observer_retry = retry;
    }
    // La visibilidad, de todos a la vez: el anfitrion recorre lo pintado una sola vez.
    let asked: Vec<NodeId> = due.iter().filter(|(d, track)| *track && d.info.is_intersecting).map(|(d, _)| d.node).collect();
    let mut seen = if asked.is_empty() { Vec::new() } else { cx.with_host(|h, doc| h.unoccluded(doc, &asked)) }.into_iter();
    let mut queued = vec![Vec::new(); list.len()];
    for (Due { observer: k, target, node: n, info, ratio }, track) in due {
        let visible = track && info.is_intersecting && seen.next().unwrap_or(false);
        let d = list[k].1;
        let idx = thresholds[k].iter().filter(|&&t| ratio >= t && (t > 0.0 || info.is_intersecting)).count() as f64;
        let state = (idx, info.is_intersecting as u8 as f64);
        let changed = match cx.s.borrow_mut().objs.get_mut(d) {
            // Desde la primera pasada no ha corrido ningun script: cada uno sigue en su sitio.
            Some(ObjData::Observer(o)) => o.targets.get_mut(target).filter(|t| t.node == n).is_some_and(|t| {
                let changed = t.last != state || t.visible != visible;
                (t.last, t.visible) = (state, visible);
                changed
            }),
            _ => false,
        };
        if !changed {
            continue;
        }
        let Some((_, home)) = &fronts[k] else { continue };
        let tw = cx.wrap(rt, n)?;
        let e = home.enter(rt, |cx, rt| intersection_entry(cx, rt, tw, now, &info, visible, ratio))?;
        queued[k].push(e);
    }
    // A cada cola de una vez: ampliarla entrada a entrada la copiaria entera cada vez.
    let mut notify = Vec::new();
    for (entries, front) in queued.into_iter().zip(&fronts) {
        let Some((to, home)) = front else { continue };
        if entries.is_empty() {
            continue;
        }
        home.enter(rt, |cx, rt| {
            let q = cx.slot_get(rt, *to, "q")?;
            let mut all = if q.is_object() { own_list(cx, rt, q)? } else { Vec::new() };
            all.extend(entries);
            let a = array(rt, &all)?;
            cx.slot_set(rt, *to, "q", a)
        })?;
        notify.push((*to, home));
    }
    for (to, home) in notify {
        home.enter(rt, |cx, rt| {
            // Lo que un aviso anterior se llevo (`takeRecords`, `disconnect`) ya no se entrega.
            let q = cx.slot_get(rt, to, "q")?;
            if !q.is_object() || own_list(cx, rt, q)?.is_empty() {
                return Ok::<_, Value>(());
            }
            let empty = array(rt, &[])?;
            cx.slot_set(rt, to, "q", empty)?;
            let cb = cx.slot_get(rt, to, "cb")?;
            cx.invoke(rt, cb, to, &[q, to])?;
            Ok(())
        })?;
    }
    Ok(())
}

fn intersection_entry(cx: &Cx, rt: &mut Runtime, target: Value, now: f64, info: &Intersection, visible: bool, ratio: f64) -> HostResult {
    let c = cx.c().get("IntersectionObserverEntry");
    let e = cx.new_obj(rt, c, ObjData::Plain)?;
    cx.slot_set(rt, e, "target", target)?;
    cx.slot_set(rt, e, "time", Value::number(now))?;
    let rb = match info.hidden_root {
        true => Value::NULL,
        false => sillar_webapi_core::geometry::dom_rect_read_only(cx, rt, info.root_bounds)?,
    };
    cx.slot_set(rt, e, "rootBounds", rb)?;
    let bb = sillar_webapi_core::geometry::dom_rect_read_only(cx, rt, info.bounding)?;
    cx.slot_set(rt, e, "boundingClientRect", bb)?;
    let ir = sillar_webapi_core::geometry::dom_rect_read_only(cx, rt, info.intersection)?;
    cx.slot_set(rt, e, "intersectionRect", ir)?;
    cx.slot_set(rt, e, "isIntersecting", Value::boolean(info.is_intersecting))?;
    cx.slot_set(rt, e, "isVisible", Value::boolean(visible))?;
    cx.slot_set(rt, e, "intersectionRatio", Value::number(ratio))?;
    Ok(e)
}

/// `new IntersectionObserverEntry(init)`: todos los miembros de `IntersectionObserverEntryInit`
/// son obligatorios, y se convierten en orden alfabetico.
fn new_entry(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    need(cx, rt, call, 1, "IntersectionObserverEntry")?;
    let init = call.arg(0);
    if !init.is_nullish() && !init.is_object() {
        return Err(cx.type_error(rt, "The provided value is not of type 'IntersectionObserverEntryInit'."));
    }
    let e = cx.new_obj_for(rt, call, cx.c().get("IntersectionObserverEntry"), ObjData::Plain)?;
    for k in ["boundingClientRect", "intersectionRatio", "intersectionRect", "isIntersecting", "isVisible", "rootBounds", "target", "time"] {
        let v = dict_get(cx, rt, init, k)?;
        if v.is_undefined() {
            return Err(cx.type_error(rt, &format!("Failed to read the '{k}' property: Required member is undefined.")));
        }
        let v = match k {
            "rootBounds" if v.is_null() => v,
            "boundingClientRect" | "intersectionRect" | "rootBounds" => rect_from_init(cx, rt, v)?,
            "intersectionRatio" | "time" => {
                let n = to_num(cx, rt, v)?;
                if !n.is_finite() {
                    return Err(cx.type_error(rt, "The provided double value is non-finite."));
                }
                Value::number(n)
            }
            "target" => {
                if !cx.node_of(rt, v).is_some_and(|n| cx.doc().element(n).is_some()) {
                    return Err(cx.type_error(rt, "Failed to read the 'target' property: not an 'Element'."));
                }
                v
            }
            _ => Value::boolean(rt.to_boolean(v)),
        };
        cx.slot_set(rt, e, k, v)?;
    }
    Ok(e)
}

/// Un `DOMRectReadOnly` de un `DOMRectInit`.
fn rect_from_init(cx: &Cx, rt: &mut Runtime, v: Value) -> HostResult {
    if !v.is_nullish() && !v.is_object() {
        return Err(cx.type_error(rt, "The provided value is not of type 'DOMRectInit'."));
    }
    let mut r = [0.0; 4];
    // En orden alfabetico.
    for (i, k) in [(3, "height"), (2, "width"), (0, "x"), (1, "y")] {
        r[i] = dict_num(cx, rt, v, k)?.unwrap_or(0.0);
    }
    sillar_webapi_core::geometry::dom_rect_read_only(cx, rt, Rect { x: r[0], y: r[1], width: r[2], height: r[3] })
}

fn slot_getter(k: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let v = cx.slot_get(rt, call.this, k)?;
        Ok(if v.is_undefined() { Value::NULL } else { v })
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    Cls::new(cx, "ResizeObserver")
        .ctor(|cx, rt, call| {
            if rt.type_of(call.arg(0)) != ValueType::Function {
                return Err(cx.type_error(rt, "Failed to construct 'ResizeObserver': parameter 1 is not of type 'Function'."));
            }
            let c = cx.c().get("ResizeObserver");
            let v = cx.new_obj_for(
                rt,
                call,
                c,
                ObjData::Observer(Box::new(ObsData {
                    intersection: false,
                    targets: Vec::new(),
                    root: None,
                    far_root: false,
                    helper: false,
                    margin: Default::default(),
                    scroll_margin: Default::default(),
                    thresholds: Vec::new(),
                    delay: 0,
                    track_visibility: false,
                })),
            )?;
            cx.slot_set(rt, v, "cb", call.arg(0))?;
            Ok(v)
        })
        .method("observe", 1, |cx, rt, call| observe(cx, rt, call, false))
        .method("unobserve", 1, |cx, rt, call| unobserve(cx, rt, call, false))
        .method("disconnect", 0, |cx, rt, call| disconnect(cx, rt, call, false))
        .obj(rt, reg);
    let mut e = Cls::new(cx, "ResizeObserverEntry");
    for k in ["target", "contentRect", "borderBoxSize", "contentBoxSize", "devicePixelContentBoxSize"] {
        e = e.getter(k, slot_getter(k));
    }
    e.obj(rt, reg);
    Cls::new(cx, "ResizeObserverSize").getter("inlineSize", slot_getter("inlineSize")).getter("blockSize", slot_getter("blockSize")).obj(rt, reg);
    Cls::new(cx, "IntersectionObserver")
        .ctor(|cx, rt, call| {
            if rt.type_of(call.arg(0)) != ValueType::Function {
                return Err(cx.type_error(rt, "Failed to construct 'IntersectionObserver': parameter 1 is not of type 'Function'."));
            }
            // Los miembros del diccionario se leen en orden alfabetico.
            let o = call.arg(1);
            let dv = dict_get(cx, rt, o, "delay")?;
            let mut delay = if dv.is_undefined() { 0 } else { to_i32(cx, rt, dv)? };
            let rootv = dict_get(cx, rt, o, "root")?;
            // Una raiz de otro documento del mismo origen vale: nada de este la corta.
            let mut far_root = false;
            let root = if rootv.is_nullish() {
                None
            } else {
                match cx.node_of(rt, rootv) {
                    Some(n) => Some(n),
                    None => {
                        far_root = matches!(holder(cx, rt, rootv), Holder::There(owner, _) if owner.node_of(rt, rootv).is_some());
                        if !far_root {
                            return Err(
                                cx.type_error(rt, "Failed to construct 'IntersectionObserver': The provided value is not of type '(Document or Element)'.")
                            );
                        }
                        None
                    }
                }
            };
            let margin = read_margin(cx, rt, o, "rootMargin")?;
            let scroll_margin = read_margin(cx, rt, o, "scrollMargin")?;
            let tv = dict_get(cx, rt, o, "threshold")?;
            let mut thresholds = if tv.is_undefined() {
                vec![0.0]
            } else if tv.is_object() {
                let items = list_from(cx, rt, tv, 1 << 12)?;
                let mut v = Vec::new();
                for i in items {
                    v.push(to_num(cx, rt, i)?);
                }
                v
            } else {
                vec![to_num(cx, rt, tv)?]
            };
            if thresholds.iter().any(|t| !(0.0..=1.0).contains(t)) {
                return Err(cx.range_error(rt, "Failed to construct 'IntersectionObserver': Threshold values must be numbers between 0 and 1"));
            }
            if thresholds.is_empty() {
                thresholds.push(0.0);
            }
            thresholds.sort_by(f64::total_cmp);
            let tv = dict_get(cx, rt, o, "trackVisibility")?;
            let track_visibility = !tv.is_undefined() && rt.to_boolean(tv);
            // La comprobacion es cara: con visibilidad, al menos 100 ms entre miradas.
            if track_visibility {
                delay = delay.max(100);
            }
            let c = cx.c().get("IntersectionObserver");
            let data =
                ObsData { intersection: true, targets: Vec::new(), root, far_root, helper: false, margin, scroll_margin, thresholds, delay, track_visibility };
            let v = cx.new_obj_for(rt, call, c, ObjData::Observer(Box::new(data)))?;
            cx.slot_set(rt, v, "cb", call.arg(0))?;
            cx.slot_set(rt, v, "root", if root.is_some() || far_root { rootv } else { Value::NULL })?;
            let q = array(rt, &[])?;
            cx.slot_set(rt, v, "q", q)?;
            Ok(v)
        })
        .getter("root", slot_getter("root"))
        .getter("rootMargin", |cx, rt, call| margin_text(cx, rt, call, |o| &o.margin))
        .getter("scrollMargin", |cx, rt, call| margin_text(cx, rt, call, |o| &o.scroll_margin))
        .getter("thresholds", |cx, rt, call| {
            let d = this_obs(cx, rt, call, true)?;
            let t: Vec<f64> = match cx.s.borrow().objs.get(d) {
                Some(ObjData::Observer(o)) => o.thresholds.clone(),
                _ => Vec::new(),
            };
            let vals: Vec<Value> = t.into_iter().map(Value::number).collect();
            let a = array(rt, &vals)?;
            let f = cx.misc(rt, "freeze");
            call_fn(cx, rt, f, a)
        })
        .getter("delay", |cx, rt, call| {
            let d = this_obs(cx, rt, call, true)?;
            let delay = match cx.s.borrow().objs.get(d) {
                Some(ObjData::Observer(o)) => o.delay,
                _ => 0,
            };
            Ok(Value::number(f64::from(delay)))
        })
        .getter("trackVisibility", |cx, rt, call| {
            let d = this_obs(cx, rt, call, true)?;
            Ok(Value::boolean(matches!(cx.s.borrow().objs.get(d), Some(ObjData::Observer(o)) if o.track_visibility)))
        })
        .method("observe", 1, |cx, rt, call| observe(cx, rt, call, true))
        .method("unobserve", 1, |cx, rt, call| unobserve(cx, rt, call, true))
        .method("disconnect", 0, |cx, rt, call| disconnect(cx, rt, call, true))
        .method("takeRecords", 0, |cx, rt, call| {
            this_obs(cx, rt, call, true)?;
            let q = cx.slot_get(rt, call.this, "q")?;
            let empty = array(rt, &[])?;
            cx.slot_set(rt, call.this, "q", empty)?;
            Ok(if q.is_object() { q } else { array(rt, &[])? })
        })
        .obj(rt, reg);
    let mut ie = Cls::new(cx, "IntersectionObserverEntry").ctor(new_entry);
    for k in ["target", "time", "rootBounds", "boundingClientRect", "intersectionRect", "isIntersecting", "isVisible", "intersectionRatio"] {
        ie = ie.getter(k, slot_getter(k));
    }
    ie.obj(rt, reg);
    Ok(())
}

fn call_fn(cx: &Cx, rt: &mut Runtime, f: Value, a: Value) -> HostResult {
    call(cx, rt, f, Value::UNDEFINED, &[a])
}
