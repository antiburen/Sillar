//! `Range` (vivos, con su ajuste en cada mutacion) y la seleccion: el estado. Su API para los scripts, con
//! `StaticRange`, esta en `sillar-webapi-dom` (`range`).

use crate::cx::{Cx, Res};
use crate::domcore::{child_count, index_of, is_inclusive_ancestor};
use crate::node::{compare_position, this_node};
use crate::obj::ObjData;
use sillar_dom::{Document, NodeId};
use sillar_js::{CallInfo, HostResult, RealmId, Runtime, Value};
use std::cmp::Ordering;

#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct RangeData {
    pub start: (NodeId, u32),
    pub end: (NodeId, u32),
}

pub(crate) fn ranges(cx: &Cx) -> Vec<u64> {
    let mut p = cx.page.borrow_mut();
    let s = cx.s.borrow();
    p.ev.live_ranges.retain(|&d| matches!(s.objs.get(d), Some(ObjData::Range(_))));
    p.ev.live_ranges.clone()
}
fn update(cx: &Cx, f: impl Fn(&Document, &mut RangeData)) {
    let list = ranges(cx);
    if list.is_empty() {
        return;
    }
    let d = cx.doc();
    let mut s = cx.s.borrow_mut();
    for r in list {
        if let Some(ObjData::Range(x)) = s.objs.get_mut(r) {
            f(&d, x);
        }
    }
}

pub(crate) fn has_live(cx: &Cx) -> bool {
    !cx.page.borrow().ev.live_ranges.is_empty()
}

pub(crate) fn on_insert(cx: &Cx, parent: NodeId, child: Option<NodeId>, count: u32) {
    if !has_live(cx) {
        return;
    }
    // El indice solo se calcula si algun extremo esta en `parent`.
    let idx = std::cell::Cell::new(None::<u32>);
    update(cx, |d, r| {
        for b in [&mut r.start, &mut r.end] {
            if b.0 != parent {
                continue;
            }
            let i = match idx.get() {
                Some(i) => i,
                None => {
                    let i = match child {
                        Some(c) => index_of(d, c),
                        None => child_count(d, parent),
                    };
                    idx.set(Some(i));
                    i
                }
            };
            if b.1 > i {
                b.1 += count;
            }
        }
    });
}
pub(crate) fn on_remove(cx: &Cx, node: NodeId, parent: NodeId, idx: u32) {
    update(cx, |d, r| {
        for b in [&mut r.start, &mut r.end] {
            if is_inclusive_ancestor(d, node, b.0) {
                *b = (parent, idx);
            } else if b.0 == parent && b.1 > idx {
                b.1 -= 1;
            }
        }
    });
    // La seleccion tambien es un rango vivo; no hace falta mas.
}
pub(crate) fn on_replace_data(cx: &Cx, node: NodeId, offset: u32, count: u32, len: u32) {
    update(cx, |_, r| {
        for b in [&mut r.start, &mut r.end] {
            if b.0 != node {
                continue;
            }
            if b.1 > offset && b.1 <= offset + count {
                b.1 = offset;
            } else if b.1 > offset + count {
                b.1 = b.1 + len - count;
            }
        }
    });
}
pub(crate) fn on_split(cx: &Cx, old: NodeId, new: NodeId, offset: u32, parent: NodeId) {
    update(cx, |d, r| {
        let oi = index_of(d, old);
        for b in [&mut r.start, &mut r.end] {
            if b.0 == old && b.1 > offset {
                *b = (new, b.1 - offset);
            } else if b.0 == parent && b.1 == oi + 1 {
                b.1 += 1;
            }
        }
    });
}
pub(crate) fn on_merge(cx: &Cx, into: NodeId, from: NodeId, offset: u32) {
    update(cx, |d, r| {
        let parent = d.get(from).and_then(|x| x.parent());
        let fi = index_of(d, from);
        for b in [&mut r.start, &mut r.end] {
            if b.0 == from {
                *b = (into, offset + b.1);
            } else if Some(b.0) == parent && b.1 == fi {
                *b = (into, offset);
            }
        }
    });
}

/// Compara dos puntos frontera del mismo arbol.
#[doc(hidden)] // interno de sillar-webapi
pub fn cmp_points(d: &Document, a: (NodeId, u32), b: (NodeId, u32)) -> Ordering {
    if a.0 == b.0 {
        return a.1.cmp(&b.1);
    }
    let pos = compare_position(d, a.0, b.0);
    if pos & crate::node::FOLLOWING == 0 && pos & crate::node::CONTAINED_BY == 0 {
        // b precede a: se invierte.
        return cmp_points(d, b, a).reverse();
    }
    if pos & crate::node::CONTAINED_BY != 0 {
        // a.0 es antepasado de b.0.
        let mut child = b.0;
        while let Some(p) = d.get(child).and_then(|x| x.parent()) {
            if p == a.0 {
                break;
            }
            child = p;
        }
        if index_of(d, child) < a.1 {
            return Ordering::Greater;
        }
    }
    Ordering::Less
}

#[doc(hidden)] // interno de sillar-webapi
pub fn range_of(cx: &Cx, rt: &Runtime, v: Value) -> Option<(u64, RangeData)> {
    let d = cx.obj_data(rt, v)?;
    match cx.s.borrow().objs.get(d) {
        Some(ObjData::Range(r)) => Some((d, **r)),
        _ => None,
    }
}
/// Los extremos que tiene ahora un `Range` o un `StaticRange`.
#[doc(hidden)] // interno de sillar-webapi
pub fn range_points(cx: &Cx, rt: &Runtime, v: Value) -> Option<((NodeId, u32), (NodeId, u32))> {
    range_of(cx, rt, v).map(|(_, r)| (r.start, r.end))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn store(cx: &Cx, rt: &mut Runtime, v: Value, d: u64, r: RangeData) -> Res<()> {
    if let Some(ObjData::Range(x)) = cx.s.borrow_mut().objs.get_mut(d) {
        **x = r;
    }
    pin_ends(cx, rt, v, r)?;
    if cx.page.borrow().ev.selection_range == Some(d) {
        cx.with_host(|h, doc| h.selection_changed(doc));
    }
    Ok(())
}

/// El rango `v` mantiene vivos los arboles de sus extremos.
pub(crate) fn pin_ends(cx: &Cx, rt: &mut Runtime, v: Value, r: RangeData) -> Res<()> {
    let ks = {
        let root = cx.tree_root(r.start.0);
        cx.keeper_for(rt, root)?
    };
    cx.slot_set(rt, v, "ks", ks)?;
    let ke = {
        let root = cx.tree_root(r.end.0);
        cx.keeper_for(rt, root)?
    };
    cx.slot_set(rt, v, "ke", ke)?;
    Ok(())
}

/// El rango vivo `v` pasa de la ventana `from` a la de `to`, que tiene `node`, recogido al principio
/// de su documento: el objeto es el mismo, lo que cambie en el documento que deja ya no lo mueve y, si
/// era su seleccion, deja de serlo. Los extremos los pone despues quien lo pidio.
#[doc(hidden)] // interno de sillar-webapi
pub fn move_range(from: &Cx, rt: &mut Runtime, to: &Cx, realm: RealmId, v: Value, node: NodeId) -> Res<()> {
    let (Some((old, _)), Some(home)) = (range_of(from, rt, v), from.realm.get()) else { return Ok(()) };
    if from.page.borrow().ev.selection_range == Some(old) {
        crate::blank::in_realm(rt, home, |rt| store_selection_range(from, rt, None))?;
    }
    let kept = from.slots(rt, v)?;
    let Some(state) = from.s.borrow_mut().objs.remove(old) else { return Ok(()) };
    let data = to.s.borrow_mut().objs.insert(state);
    let class = to.c().get("Range");
    if !rt.rehome_host_object(v, class, data, realm) {
        // No pasa (no deberia: se llega con las dos ventanas abiertas): vuelve a donde estaba.
        let state = to.s.borrow_mut().objs.remove(data);
        if let Some(state) = state {
            let back = from.s.borrow_mut().objs.insert(state);
            rt.set_host_data(v, back);
            attach(from, v, back, old);
        }
        return Err(from.type_error(rt, "Illegal invocation"));
    }
    // Las ranuras de la que deja sujetaban sus arboles: fuera.
    if kept.is_object() {
        rt.drop_private_holding(v, kept);
    }
    from.page.borrow_mut().ev.live_ranges.retain(|&d| d != old);
    from.s.borrow_mut().holds.ranges.remove(&old);
    attach(to, v, data, data);
    let at = (crate::node::owner_document(to, node), 0);
    crate::blank::in_realm(rt, realm, |rt| store(to, rt, v, data, RangeData { start: at, end: at }))
}

/// Apunta en `cx` el rango `v` de dato `data`, en lugar del que tuviera el dato `old`.
fn attach(cx: &Cx, v: Value, data: u64, old: u64) {
    let mut p = cx.page.borrow_mut();
    p.ev.live_ranges.retain(|&d| d != old);
    p.ev.live_ranges.push(data);
    let mut s = cx.s.borrow_mut();
    s.holds.ranges.remove(&old);
    s.holds.ranges.insert(data, v);
}

/// Crea un rango (vivo) con los extremos dados.
#[doc(hidden)] // interno de sillar-webapi
pub fn new_range(cx: &Cx, rt: &mut Runtime, start: (NodeId, u32), end: (NodeId, u32)) -> Res<Value> {
    let c = cx.c().get("Range");
    let r = RangeData { start, end };
    let v = cx.new_obj(rt, c, ObjData::Range(Box::new(r)))?;
    let d = cx.obj_data(rt, v).unwrap_or(0);
    cx.page.borrow_mut().ev.live_ranges.push(d);
    cx.s.borrow_mut().holds.ranges.insert(d, v);
    store(cx, rt, v, d, r)?;
    Ok(v)
}

pub(crate) fn create_range(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let doc = this_node(cx, rt, call)?;
    new_range(cx, rt, (doc, 0), (doc, 0))
}

// ---- Selection ----

#[doc(hidden)] // interno de sillar-webapi
pub fn selection_range(cx: &Cx, rt: &mut Runtime) -> Res<Option<(Value, u64, RangeData)>> {
    let g = rt.global_object();
    let r = cx.slot_get(rt, g, "selRange")?;
    match range_of(cx, rt, r) {
        Some((d, rd)) => {
            let d_ok = cx.doc();
            if d_ok.get(rd.start.0).is_some() && d_ok.get(rd.end.0).is_some() && d_ok.is_connected(rd.start.0) { Ok(Some((r, d, rd))) } else { Ok(None) }
        }
        None => Ok(None),
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn store_selection_range(cx: &Cx, rt: &mut Runtime, r: Option<Value>) -> Res<()> {
    let g = rt.global_object();
    let v = r.unwrap_or(Value::UNDEFINED);
    cx.slot_set(rt, g, "selRange", v)?;
    let d = r.and_then(|x| cx.obj_data(rt, x));
    cx.page.borrow_mut().ev.selection_range = d;
    cx.page.borrow_mut().ev.selection_backward = false;
    cx.with_host(|h, doc| h.selection_changed(doc));
    let root = cx.doc().root();
    crate::eventloop::queue_fire(cx, rt, crate::events::Tgt::Node(root), "selectionchange", false, false)?;
    Ok(())
}

#[doc(hidden)] // interno de sillar-webapi
pub fn get_selection(cx: &Cx, rt: &mut Runtime, _call: &CallInfo) -> HostResult {
    if crate::blank::is_discarded(cx) {
        return Ok(Value::NULL);
    }
    let g = rt.global_object();
    let v = cx.slot_get(rt, g, "selection")?;
    if v.is_object() {
        return Ok(v);
    }
    let c = cx.c().get("Selection");
    let s = cx.new_obj(rt, c, ObjData::Selection)?;
    cx.slot_set(rt, g, "selection", s)?;
    Ok(s)
}

/// Seleccion actual (anclaje, foco).
#[doc(hidden)] // interno de sillar-webapi
pub fn selection_points(cx: &Cx) -> Option<((NodeId, u32), (NodeId, u32))> {
    let d = cx.page.borrow().ev.selection_range?;
    let back = cx.page.borrow().ev.selection_backward;
    let r = match cx.s.borrow().objs.get(d) {
        Some(ObjData::Range(r)) => **r,
        _ => return None,
    };
    Some(if back { (r.end, r.start) } else { (r.start, r.end) })
}
/// Seleccion fijada por el integrador.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_selection_points(cx: &Cx, rt: &mut Runtime, anchor: (NodeId, u32), focus: (NodeId, u32)) -> Res<()> {
    let back = cmp_points(&cx.doc(), focus, anchor) == Ordering::Less;
    let r = if back { new_range(cx, rt, focus, anchor)? } else { new_range(cx, rt, anchor, focus)? };
    store_selection_range(cx, rt, Some(r))?;
    cx.page.borrow_mut().ev.selection_backward = back;
    Ok(())
}

/// El usuario quito la seleccion.
#[doc(hidden)] // interno de sillar-webapi
pub fn clear_selection_points(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if cx.page.borrow().ev.selection_range.is_none() {
        return Ok(());
    }
    store_selection_range(cx, rt, None)
}

/// La seleccion esta dentro de `host`.
pub(crate) fn selection_inside(cx: &Cx, host: NodeId) -> bool {
    let d = cx.doc();
    let Some(data) = cx.page.borrow().ev.selection_range else { return false };
    let start = match cx.s.borrow().objs.get(data) {
        Some(ObjData::Range(r)) => r.start.0,
        _ => return false,
    };
    start == host || d.ancestors(start).any(|a| a == host)
}

/// Pone el cursor al principio de `host`, si la seleccion no esta ya dentro.
pub(crate) fn caret_into(cx: &Cx, rt: &mut Runtime, host: NodeId) -> Res<()> {
    if selection_inside(cx, host) {
        return Ok(());
    }
    let start = {
        let d = cx.doc();
        let (mut at, mut offset) = (host, 0);
        let mut n = d.get(host).and_then(|x| x.first_child());
        let mut index = 0;
        // Bajando por los primeros hijos hasta el primer texto visible o algo sin contenido.
        while let Some(c) = n {
            if let Some(t) = d.get(c).and_then(|x| x.as_text()) {
                if !t.chars().all(|c| c.is_ascii_whitespace()) {
                    (at, offset) = (c, 0);
                    break;
                }
                n = d.get(c).and_then(|x| x.next_sibling());
                index += 1;
                continue;
            }
            let Some(e) = d.element(c) else {
                n = d.get(c).and_then(|x| x.next_sibling());
                index += 1;
                continue;
            };
            let atomic = matches!(
                &*e.name.as_str(),
                "br" | "img" | "input" | "select" | "textarea" | "button" | "video" | "audio" | "canvas" | "iframe" | "svg" | "hr" | "table"
            ) || e.attr("contenteditable").is_some_and(|v| v.eq_ignore_ascii_case("false"));
            if atomic {
                offset = index;
                break;
            }
            (at, offset, index) = (c, 0, 0);
            n = d.get(c).and_then(|x| x.first_child());
        }
        (at, offset)
    };
    let r = new_range(cx, rt, start, start)?;
    store_selection_range(cx, rt, Some(r))
}
