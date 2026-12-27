//! La API de `Range` y `Selection` para los scripts (`StaticRange` incluido). El estado, su ajuste en cada mutacion y
//! la seleccion que mueve el integrador se quedan en `sillar_webapi_core::range`.

use crate::foreign::{is_elsewhere, node_home};
use sillar_dom::{Document, NodeData, NodeId};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::blank::{Holder, holder};
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::domcore::{self, child_count, index_of, is_inclusive_ancestor, node_length, root_of};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::node::{arg_node, arg_node_moving};
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_core::range::*;
use std::cmp::Ordering;
use std::rc::Rc;

/// Profundidad maxima que recorren `extractContents` y `cloneContents`.
pub const MAX_RANGE_DEPTH: usize = 512;

fn this_range(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<(u64, RangeData)> {
    match range_of(cx, rt, call.this) {
        Some(x) => Ok(x),
        None => Err(cx.type_error(rt, "Illegal invocation")),
    }
}

fn check_point(cx: &Cx, rt: &mut Runtime, at: &Cx, n: NodeId, off: u32) -> Res<()> {
    let d = at.doc();
    if matches!(d.get(n).map(|x| &x.data), Some(NodeData::Doctype { .. })) {
        drop(d);
        return Err(dom_err(cx, rt, "InvalidNodeTypeError", "The node provided is of type 'DocumentType'."));
    }
    if off > node_length(&d, n) {
        drop(d);
        return Err(dom_err(cx, rt, "IndexSizeError", "The offset is larger than the node's length."));
    }
    Ok(())
}

/// Si el nodo es de otra ventana del mismo origen (`at`), el rango se muda a ella y se dice que si.
/// Se llama con todo ya comprobado: como en la norma, una llamada que falla no lo toca.
fn follow(cx: &Cx, rt: &mut Runtime, at: &Holder<'_>, range: Value, n: NodeId) -> Res<bool> {
    let Holder::There(_, realm) = at else { return Ok(false) };
    move_range(cx, rt, at, *realm, range, n)?;
    Ok(true)
}

/// El extremo que dice `start` pasa a `p`, un punto de la ventana `at`.
fn set_boundary(cx: &Cx, rt: &mut Runtime, call: &CallInfo, at: &Holder<'_>, p: (NodeId, u32), start: bool) -> HostResult {
    this_range(cx, rt, call)?;
    check_point(cx, rt, at, p.0, p.1)?;
    let moved = follow(cx, rt, at, call.this, p.0)?;
    at.enter(rt, |cx, rt| {
        let (d, mut r) = this_range(cx, rt, call)?;
        {
            let doc = cx.doc();
            // El que acaba de llegar no tiene aun nada aqui: se recoge sobre el punto.
            if start {
                if moved || root_of(&doc, r.start.0) != root_of(&doc, p.0) || cmp_points(&doc, p, r.end) == Ordering::Greater {
                    r.end = p;
                }
                r.start = p;
            } else {
                if moved || root_of(&doc, r.start.0) != root_of(&doc, p.0) || cmp_points(&doc, p, r.start) == Ordering::Less {
                    r.start = p;
                }
                r.end = p;
            }
        }
        store(cx, rt, call.this, d, r)?;
        UNDEF
    })
}

fn node_pos(cx: &Cx, rt: &mut Runtime, at: &Cx, n: NodeId, after: bool) -> Res<(NodeId, u32)> {
    let p = domcore::parent(&at.doc(), n);
    match p {
        Some(p) => Ok((p, index_of(&at.doc(), n) + after as u32)),
        None => Err(dom_err(cx, rt, "InvalidNodeTypeError", "The node provided has no parent.")),
    }
}

fn contains_node(d: &Document, r: &RangeData, n: NodeId) -> bool {
    // Contenido del todo: (n, 0) tras el inicio y (n, len) antes del final.
    root_of(d, n) == root_of(d, r.start.0)
        && cmp_points(d, (n, 0), r.start) == Ordering::Greater
        && cmp_points(d, (n, node_length(d, n)), r.end) == Ordering::Less
}

fn partially_contained(d: &Document, r: &RangeData, n: NodeId) -> bool {
    is_inclusive_ancestor(d, n, r.start.0) != is_inclusive_ancestor(d, n, r.end.0)
}

fn common_ancestor(d: &Document, a: NodeId, b: NodeId) -> NodeId {
    let mut c = a;
    loop {
        if is_inclusive_ancestor(d, c, b) {
            return c;
        }
        match d.get(c).and_then(|x| x.parent()) {
            Some(p) => c = p,
            None => return c,
        }
    }
}

fn is_chardata(d: &Document, n: NodeId) -> bool {
    domcore::is_chardata(d, n)
}

/// "extract" (clone=false) o "clone the contents" (clone=true).
fn extract(cx: &Cx, rt: &mut Runtime, r: RangeData, clone: bool, depth: usize) -> Res<NodeId> {
    if depth > MAX_RANGE_DEPTH {
        return Err(dom_err(cx, rt, "NotSupportedError", "The range spans a tree that is too deep."));
    }
    domcore::check_capacity(cx, rt, 1)?;
    let frag = cx.doc_mut().create(NodeData::DocumentFragment);
    cx.s.borrow_mut().pending_free.push(frag);
    if r.start == r.end {
        return Ok(frag);
    }
    let (sn, so) = r.start;
    let (en, eo) = r.end;
    if sn == en && is_chardata(&cx.doc(), sn) {
        let c = domcore::clone_node(cx, rt, sn, false)?;
        let data = domcore::char_data(&cx.doc(), sn).unwrap_or_default();
        let sub: String = String::from_utf16_lossy(&data.encode_utf16().skip(so as usize).take((eo - so) as usize).collect::<Vec<_>>());
        domcore::set_char_data(cx, c, sub);
        domcore::append(cx, rt, c, frag)?;
        if !clone {
            domcore::replace_data(cx, rt, sn, so, eo - so, "")?;
        }
        return Ok(frag);
    }
    let (common, first_partial, last_partial, contained) = {
        let d = cx.doc();
        let common = common_ancestor(&d, sn, en);
        let kids: Vec<NodeId> = d.children(common).collect();
        let first_partial = if is_inclusive_ancestor(&d, sn, en) { None } else { kids.iter().copied().find(|&c| partially_contained(&d, &r, c)) };
        let last_partial = if is_inclusive_ancestor(&d, en, sn) { None } else { kids.iter().rev().copied().find(|&c| partially_contained(&d, &r, c)) };
        let contained: Vec<NodeId> = kids.iter().copied().filter(|&c| contains_node(&d, &r, c)).collect();
        if contained.iter().any(|&c| matches!(d.get(c).map(|x| &x.data), Some(NodeData::Doctype { .. }))) {
            drop(d);
            return Err(dom_err(cx, rt, "HierarchyRequestError", "The range contains a doctype."));
        }
        (common, first_partial, last_partial, contained)
    };
    let (new_node, new_off) = if clone || is_inclusive_ancestor(&cx.doc(), sn, en) {
        (sn, so)
    } else {
        let d = cx.doc();
        let mut reference = sn;
        while let Some(p) = d.get(reference).and_then(|x| x.parent()) {
            if is_inclusive_ancestor(&d, p, en) {
                break;
            }
            reference = p;
        }
        let p = d.get(reference).and_then(|x| x.parent()).unwrap_or(common);
        (p, index_of(&d, reference) + 1)
    };
    if let Some(fp) = first_partial {
        if is_chardata(&cx.doc(), fp) {
            let c = domcore::clone_node(cx, rt, fp, false)?;
            let data = domcore::char_data(&cx.doc(), sn).unwrap_or_default();
            let len = domcore::utf16_len(&data);
            let sub: String = String::from_utf16_lossy(&data.encode_utf16().skip(so as usize).collect::<Vec<_>>());
            domcore::set_char_data(cx, c, sub);
            domcore::append(cx, rt, c, frag)?;
            if !clone {
                domcore::replace_data(cx, rt, sn, so, len - so, "")?;
            }
        } else {
            let c = domcore::clone_node(cx, rt, fp, false)?;
            domcore::append(cx, rt, c, frag)?;
            let len = node_length(&cx.doc(), fp);
            let sub = RangeData { start: (sn, so), end: (fp, len) };
            let inner = extract(cx, rt, sub, clone, depth + 1)?;
            domcore::append(cx, rt, inner, c)?;
        }
    }
    for c in contained {
        if clone {
            let k = domcore::clone_node(cx, rt, c, true)?;
            domcore::append(cx, rt, k, frag)?;
        } else {
            domcore::append(cx, rt, c, frag)?;
        }
    }
    if let Some(lp) = last_partial {
        if is_chardata(&cx.doc(), lp) {
            let c = domcore::clone_node(cx, rt, lp, false)?;
            let data = domcore::char_data(&cx.doc(), en).unwrap_or_default();
            let sub: String = String::from_utf16_lossy(&data.encode_utf16().take(eo as usize).collect::<Vec<_>>());
            domcore::set_char_data(cx, c, sub);
            domcore::append(cx, rt, c, frag)?;
            if !clone {
                domcore::replace_data(cx, rt, en, 0, eo, "")?;
            }
        } else {
            let c = domcore::clone_node(cx, rt, lp, false)?;
            domcore::append(cx, rt, c, frag)?;
            let sub = RangeData { start: (lp, 0), end: (en, eo) };
            let inner = extract(cx, rt, sub, clone, depth + 1)?;
            domcore::append(cx, rt, inner, c)?;
        }
    }
    if !clone {
        cx.s.borrow_mut().pending_free.push(frag);
        let _ = (new_node, new_off);
    }
    Ok(frag)
}

fn delete_contents(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let (d, r) = this_range(cx, rt, call)?;
    if r.start == r.end {
        return UNDEF;
    }
    let (new_node, new_off) = {
        let doc = cx.doc();
        let (sn, so) = r.start;
        if is_inclusive_ancestor(&doc, sn, r.end.0) {
            (sn, so)
        } else {
            let mut reference = sn;
            while let Some(p) = doc.get(reference).and_then(|x| x.parent()) {
                if is_inclusive_ancestor(&doc, p, r.end.0) {
                    break;
                }
                reference = p;
            }
            (doc.get(reference).and_then(|x| x.parent()).unwrap_or(sn), index_of(&doc, reference) + 1)
        }
    };
    extract(cx, rt, r, false, 0)?;
    let mut nr = range_of(cx, rt, call.this).map(|x| x.1).unwrap_or(r);
    if cx.doc().get(new_node).is_some() {
        let off = new_off.min(node_length(&cx.doc(), new_node));
        nr.start = (new_node, off);
        nr.end = (new_node, off);
    }
    store(cx, rt, call.this, d, nr)?;
    UNDEF
}

fn extract_contents(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let (d, r) = this_range(cx, rt, call)?;
    let frag = extract(cx, rt, r, false, 0)?;
    // Los rangos vivos ya se ajustaron; se colapsa al inicio.
    if let Some((_, mut nr)) = range_of(cx, rt, call.this) {
        nr.end = nr.start;
        store(cx, rt, call.this, d, nr)?;
    }
    cx.wrap(rt, frag)
}

fn clone_contents(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let (_, r) = this_range(cx, rt, call)?;
    let frag = extract(cx, rt, r, true, 0)?;
    cx.wrap(rt, frag)
}

/// Donde pondria `insertNode` a `node`, con sus comprobaciones: el padre, la referencia y si hay que
/// partir un texto.
fn insert_site(cx: &Cx, rt: &mut Runtime, r: &RangeData, node: NodeId) -> Res<(bool, NodeId, Option<NodeId>)> {
    let (sn, so) = r.start;
    {
        let doc = cx.doc();
        let bad = matches!(doc.get(sn).map(|x| &x.data), Some(NodeData::ProcessingInstruction { .. } | NodeData::Comment(_)))
            || (matches!(doc.get(sn).map(|x| &x.data), Some(NodeData::Text(_))) && doc.get(sn).and_then(|x| x.parent()).is_none())
            || sn == node;
        if bad {
            drop(doc);
            return Err(dom_err(cx, rt, "HierarchyRequestError", "The node cannot be inserted at this position."));
        }
    }
    let is_text = matches!(cx.doc().get(sn).map(|x| &x.data), Some(NodeData::Text(_)));
    let (parent, reference) = if is_text { (domcore::parent(&cx.doc(), sn).unwrap_or(sn), Some(sn)) } else { (sn, cx.doc().children(sn).nth(so as usize)) };
    domcore::check_pre_insert(cx, rt, node, parent, reference)?;
    Ok((is_text, parent, reference))
}

fn insert_node(cx: &Cx, rt: &mut Runtime, range: Value, node: NodeId) -> Res<()> {
    let Some((d, r)) = range_of(cx, rt, range) else { return Ok(()) };
    let (sn, so) = r.start;
    let (is_text, parent, mut reference) = insert_site(cx, rt, &r, node)?;
    if is_text {
        reference = Some(sillar_webapi_core::node::split_text(cx, rt, sn, so)?);
    }
    if reference == Some(node) {
        reference = cx.doc().get(node).and_then(|x| x.next_sibling());
    }
    if domcore::parent(&cx.doc(), node).is_some() {
        domcore::remove(cx, rt, node, false)?;
    }
    let new_off = match reference {
        Some(rf) => index_of(&cx.doc(), rf),
        None => child_count(&cx.doc(), parent),
    };
    let added = if domcore::is_fragment(&cx.doc(), node) { child_count(&cx.doc(), node) } else { 1 };
    domcore::pre_insert(cx, rt, node, parent, reference)?;
    if let Some((_, mut nr)) = range_of(cx, rt, range)
        && nr.start == nr.end
    {
        nr.end = (parent, new_off + added);
        store(cx, rt, range, d, nr)?;
    }
    Ok(())
}

/// El texto de `r`; con `lines` (el de `Selection`), tambien los `<br>` con algo detras, como Chrome.
fn to_string(cx: &Cx, r: &RangeData, lines: bool) -> String {
    let (d, (sn, so), (en, eo)) = (cx.doc(), r.start, r.end);
    let sub = |n: NodeId, a: u32, b: Option<u32>| -> String {
        let t = d.get(n).and_then(|x| x.as_text()).unwrap_or("");
        let u: Vec<u16> = t.encode_utf16().collect();
        let b = b.unwrap_or(u.len() as u32).min(u.len() as u32);
        String::from_utf16_lossy(&u[a.min(b) as usize..b as usize])
    };
    if sn == en && d.get(sn).and_then(|x| x.as_text()).is_some() {
        return sub(sn, so, Some(eo));
    }
    let mut out = String::new();
    if d.get(sn).and_then(|x| x.as_text()).is_some() {
        out.push_str(&sub(sn, so, None));
    }
    let root = root_of(&d, sn);
    for n in d.descendants(root) {
        let br = lines && d.element(n).is_some_and(|e| e.is_html("br")) && d.get(n).is_some_and(|x| x.next_sibling().is_some());
        if let Some(t) = d.get(n).and_then(|x| x.as_text()).or(br.then_some("\n")).filter(|_| contains_node(&d, r, n)) {
            out.push_str(t);
        }
    }
    if d.get(en).and_then(|x| x.as_text()).is_some() {
        out.push_str(&sub(en, 0, Some(eo)));
    }
    out
}

fn range_getter(which: u8) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        let (_, r) = this_range(cx, rt, call)?;
        match which {
            0 => cx.wrap(rt, r.start.0),
            1 => num(r.start.1 as f64),
            2 => cx.wrap(rt, r.end.0),
            3 => num(r.end.1 as f64),
            4 => boolean(r.start == r.end),
            _ => {
                let c = common_ancestor(&cx.doc(), r.start.0, r.end.0);
                cx.wrap(rt, c)
            }
        }
    }
}

fn arg_range(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<(u64, RangeData)> {
    match range_of(cx, rt, v) {
        Some(x) => Ok(x),
        None => Err(cx.type_error(rt, "parameter is not of type 'Range'.")),
    }
}

/// `AbstractRange`, `NodeRange`, `Range`, `StaticRange` y `Selection`.
#[doc(hidden)] // interno de sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let abs = Cls::new(cx, "AbstractRange")
        .getter("startOffset", range_getter(1))
        .getter("endOffset", range_getter(3))
        .getter("collapsed", range_getter(4))
        .plain(rt, reg);
    let node = Cls::new(cx, "NodeRange").parent(abs).getter("startContainer", range_getter(0)).getter("endContainer", range_getter(2)).plain(rt, reg);
    Cls::new(cx, "StaticRange")
        .parent(node)
        .ctor(|cx, rt, call| {
            let init = call.arg(0);
            let sc = dict_get(cx, rt, init, "startContainer")?;
            let ec = dict_get(cx, rt, init, "endContainer")?;
            let at = crate::foreign::node_home(cx, rt, sc);
            let (Some(s), Some(e)) = (at.node_of(rt, sc), at.node_of(rt, ec)) else {
                return Err(cx.type_error(rt, "Failed to construct 'StaticRange': required member is not of type 'Node'."));
            };
            if domcore::is_doctype(&at.doc(), s) || domcore::is_doctype(&at.doc(), e) {
                return Err(dom_err(cx, rt, "InvalidNodeTypeError", "The node provided is of type 'DocumentType'."));
            }
            let so = dict_get(cx, rt, init, "startOffset")?;
            let so = to_u32(cx, rt, so)?;
            let eo = dict_get(cx, rt, init, "endOffset")?;
            let eo = to_u32(cx, rt, eo)?;
            // El prototipo sigue siendo el de `new.target`, de la ventana que construye.
            at.enter(rt, |cx, rt| {
                let c = cx.c().get("StaticRange");
                let v = cx.new_obj_for(rt, call, c, ObjData::Range(Box::new(RangeData { start: (s, so), end: (e, eo) })))?;
                let sw = cx.wrap(rt, s)?;
                let ew = cx.wrap(rt, e)?;
                cx.slot_set(rt, v, "ks", sw)?;
                cx.slot_set(rt, v, "ke", ew)?;
                Ok(v)
            })
        })
        .obj(rt, reg);
    let range = Cls::new(cx, "Range")
        // Se muda con sus extremos (`range::move_range`).
        .movable()
        .parent(node)
        .ctor(|cx, rt, call| {
            let root = cx.doc().root();
            let v = new_range(cx, rt, (root, 0), (root, 0))?;
            if let Some(nt) = call.new_target {
                let p = rt.get_property(nt, "prototype").map_err(|e| cx.jerr(e))?;
                if p.is_object() {
                    let f = cx.misc(rt, "setProto");
                    sillar_webapi_core::bind::call(cx, rt, f, Value::UNDEFINED, &[v, p])?;
                }
            }
            Ok(v)
        })
        .getter("commonAncestorContainer", range_getter(5))
        .method("setStart", 2, |cx, rt, call| {
            need(cx, rt, call, 2, "setStart")?;
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "setStart")?;
            let o = to_u32(cx, rt, call.arg(1))?;
            set_boundary(cx, rt, call, &at, (n, o), true)
        })
        .method("setEnd", 2, |cx, rt, call| {
            need(cx, rt, call, 2, "setEnd")?;
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "setEnd")?;
            let o = to_u32(cx, rt, call.arg(1))?;
            set_boundary(cx, rt, call, &at, (n, o), false)
        })
        .method("setStartBefore", 1, |cx, rt, call| {
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "setStartBefore")?;
            let p = node_pos(cx, rt, &at, n, false)?;
            set_boundary(cx, rt, call, &at, p, true)
        })
        .method("setStartAfter", 1, |cx, rt, call| {
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "setStartAfter")?;
            let p = node_pos(cx, rt, &at, n, true)?;
            set_boundary(cx, rt, call, &at, p, true)
        })
        .method("setEndBefore", 1, |cx, rt, call| {
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "setEndBefore")?;
            let p = node_pos(cx, rt, &at, n, false)?;
            set_boundary(cx, rt, call, &at, p, false)
        })
        .method("setEndAfter", 1, |cx, rt, call| {
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "setEndAfter")?;
            let p = node_pos(cx, rt, &at, n, true)?;
            set_boundary(cx, rt, call, &at, p, false)
        })
        .method("collapse", 0, |cx, rt, call| {
            let (d, mut r) = this_range(cx, rt, call)?;
            if to_bool(rt, call.arg(0)) {
                r.end = r.start;
            } else {
                r.start = r.end;
            }
            store(cx, rt, call.this, d, r)?;
            UNDEF
        })
        .method("selectNode", 1, |cx, rt, call| {
            this_range(cx, rt, call)?;
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "selectNode")?;
            let p = node_pos(cx, rt, &at, n, false)?;
            follow(cx, rt, &at, call.this, n)?;
            at.enter(rt, |cx, rt| {
                let (d, mut r) = this_range(cx, rt, call)?;
                r.start = p;
                r.end = (p.0, p.1 + 1);
                store(cx, rt, call.this, d, r)?;
                UNDEF
            })
        })
        .method("selectNodeContents", 1, |cx, rt, call| {
            this_range(cx, rt, call)?;
            let at = node_home(cx, rt, call.arg(0));
            let n = arg_node(&at, rt, call, 0, "selectNodeContents")?;
            if domcore::is_doctype(&at.doc(), n) {
                return Err(dom_err(cx, rt, "InvalidNodeTypeError", "The node provided is of type 'DocumentType'."));
            }
            let len = node_length(&at.doc(), n);
            follow(cx, rt, &at, call.this, n)?;
            at.enter(rt, |cx, rt| {
                let (d, mut r) = this_range(cx, rt, call)?;
                r.start = (n, 0);
                r.end = (n, len);
                store(cx, rt, call.this, d, r)?;
                UNDEF
            })
        })
        .method("compareBoundaryPoints", 2, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            let how = to_u16(cx, rt, call.arg(0))?;
            let other = holder(cx, rt, call.arg(1));
            let (_, o) = arg_range(&other, rt, call.arg(1))?;
            if how > 3 {
                return Err(dom_err(
                    cx,
                    rt,
                    "NotSupportedError",
                    "The comparison method provided must be one of 'START_TO_START', 'START_TO_END', 'END_TO_END', or 'END_TO_START'.",
                ));
            }
            let d = cx.doc();
            // Los numeros de un rango de otra ventana no dicen nada aqui.
            if matches!(other, Holder::There(..)) || root_of(&d, r.start.0) != root_of(&d, o.start.0) {
                drop(d);
                return Err(dom_err(cx, rt, "WrongDocumentError", "The two Ranges are not in the same tree."));
            }
            let (a, b) = match how {
                0 => (r.start, o.start),
                1 => (r.end, o.start),
                2 => (r.end, o.end),
                _ => (r.start, o.end),
            };
            num(match cmp_points(&d, a, b) {
                Ordering::Less => -1.0,
                Ordering::Equal => 0.0,
                Ordering::Greater => 1.0,
            })
        })
        .method("deleteContents", 0, delete_contents)
        .method("extractContents", 0, extract_contents)
        .method("cloneContents", 0, clone_contents)
        .method("insertNode", 1, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            let n = arg_node_moving(cx, rt, call, 0, "insertNode", |cx, rt, n| insert_site(cx, rt, &r, n).map(|_| ()))?;
            insert_node(cx, rt, call.this, n)?;
            UNDEF
        })
        .method("surroundContents", 1, |cx, rt, call| {
            let (d, r) = this_range(cx, rt, call)?;
            let check = |cx: &Cx, rt: &mut Runtime, n: NodeId| -> Res<()> {
                let doc = cx.doc();
                let bad = doc.descendants(root_of(&doc, r.start.0)).any(|x| !domcore::is_chardata(&doc, x) && partially_contained(&doc, &r, x));
                if bad {
                    drop(doc);
                    return Err(dom_err(cx, rt, "InvalidStateError", "The Range has partially selected a non-Text node."));
                }
                if matches!(doc.get(n).map(|x| &x.data), Some(NodeData::Document | NodeData::Doctype { .. } | NodeData::DocumentFragment)) {
                    drop(doc);
                    return Err(dom_err(cx, rt, "InvalidNodeTypeError", "The node provided is not valid here."));
                }
                Ok(())
            };
            let n = arg_node_moving(cx, rt, call, 0, "surroundContents", check)?;
            // Uno propio se comprueba ahora; el que acaba de llegar, otra vez.
            check(cx, rt, n)?;
            let frag = extract(cx, rt, r, false, 0)?;
            domcore::replace_all(cx, rt, None, n)?;
            insert_node(cx, rt, call.this, n)?;
            domcore::append(cx, rt, frag, n)?;
            let p = node_pos(cx, rt, cx, n, false)?;
            let nr = RangeData { start: p, end: (p.0, p.1 + 1) };
            store(cx, rt, call.this, d, nr)?;
            UNDEF
        })
        .method("cloneRange", 0, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            new_range(cx, rt, r.start, r.end)
        })
        .method("detach", 0, |_, _, _| UNDEF)
        .method("isPointInRange", 2, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            if is_elsewhere(cx, rt, call.arg(0)) {
                return boolean(false);
            }
            let n = arg_node(cx, rt, call, 0, "isPointInRange")?;
            let o = to_u32(cx, rt, call.arg(1))?;
            if root_of(&cx.doc(), n) != root_of(&cx.doc(), r.start.0) {
                return boolean(false);
            }
            check_point(cx, rt, cx, n, o)?;
            let d = cx.doc();
            boolean(cmp_points(&d, (n, o), r.start) != Ordering::Less && cmp_points(&d, (n, o), r.end) != Ordering::Greater)
        })
        .method("comparePoint", 2, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            if is_elsewhere(cx, rt, call.arg(0)) {
                return Err(dom_err(cx, rt, "WrongDocumentError", "The node provided and the Range are not in the same tree."));
            }
            let n = arg_node(cx, rt, call, 0, "comparePoint")?;
            let o = to_u32(cx, rt, call.arg(1))?;
            if root_of(&cx.doc(), n) != root_of(&cx.doc(), r.start.0) {
                return Err(dom_err(cx, rt, "WrongDocumentError", "The node provided and the Range are not in the same tree."));
            }
            check_point(cx, rt, cx, n, o)?;
            let d = cx.doc();
            num(if cmp_points(&d, (n, o), r.start) == Ordering::Less {
                -1.0
            } else if cmp_points(&d, (n, o), r.end) == Ordering::Greater {
                1.0
            } else {
                0.0
            })
        })
        .method("intersectsNode", 1, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            if is_elsewhere(cx, rt, call.arg(0)) {
                return boolean(false);
            }
            let n = arg_node(cx, rt, call, 0, "intersectsNode")?;
            let d = cx.doc();
            if root_of(&d, n) != root_of(&d, r.start.0) {
                return boolean(false);
            }
            let Some(p) = d.get(n).and_then(|x| x.parent()) else { return boolean(true) };
            let o = index_of(&d, n);
            boolean(cmp_points(&d, (p, o), r.end) == Ordering::Less && cmp_points(&d, (p, o + 1), r.start) == Ordering::Greater)
        })
        .method("toString", 0, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            let s = to_string(cx, &r, false);
            sv(rt, &s)
        })
        .method("createContextualFragment", 1, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            let markup = sillar_webapi_core::csp::trusted_text(cx, rt, call.arg(0), sillar_webapi_core::csp::Trusted::Html, "Range createContextualFragment")?;
            let ctx = {
                let d = cx.doc();
                let n = r.start.0;
                if d.element(n).is_some() { Some(n) } else { d.get(n).and_then(|x| x.parent()).filter(|&p| d.element(p).is_some()) }
            };
            let ctx = match ctx {
                Some(c) => c,
                None => {
                    let b = domcore::create_element(cx, rt, sillar_dom::Namespace::Html, "body")?;
                    cx.s.borrow_mut().pending_free.push(b);
                    b
                }
            };
            let frag = sillar_webapi_core::element::parse_fragment(cx, rt, ctx, &markup)?;
            let parsed = cx.doc().children(frag).collect();
            sillar_webapi_core::custom::upgrade_parsed(cx, rt, r.start.0, parsed);
            // Aqui los scripts si se pueden ejecutar al insertarse.
            {
                let d = cx.doc();
                let mut s = cx.s.borrow_mut();
                for x in d.descendants(frag) {
                    if let Some(e) = s.node_extra.get_mut(&x) {
                        e.script.already_started = false;
                    }
                }
            }
            cx.wrap(rt, frag)
        })
        .method("getClientRects", 0, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            let rects = cx.with_host(|h, d| h.range_rects(d, r.start, r.end));
            sillar_webapi_core::geometry::rect_list(cx, rt, &rects)
        })
        .method("getBoundingClientRect", 0, |cx, rt, call| {
            let (_, r) = this_range(cx, rt, call)?;
            let rects = cx.with_host(|h, d| h.range_rects(d, r.start, r.end));
            sillar_webapi_core::geometry::dom_rect(cx, rt, sillar_webapi_core::geometry::union(&rects))
        })
        .obj(rt, reg);
    sillar_webapi_core::classes::constants(rt, range, &[("START_TO_START", 0), ("START_TO_END", 1), ("END_TO_END", 2), ("END_TO_START", 3)])?;
    register_selection(cx, rt, reg)
}

/// Las comprobaciones del punto (nodo del argumento `i` y su desplazamiento), sea el nodo de la
/// ventana que sea: la seleccion no toma los de otro documento, pero algunas fallan antes.
fn check_arg_point(cx: &Cx, rt: &mut Runtime, call: &CallInfo, i: usize, what: &str) -> Res<()> {
    let at = node_home(cx, rt, call.arg(i));
    let n = arg_node(&at, rt, call, i, what)?;
    let o = to_u32(cx, rt, call.arg(i + 1))?;
    check_point(cx, rt, &at, n, o)
}

fn set_selection_range(cx: &Cx, rt: &mut Runtime, r: Option<Value>) -> Res<()> {
    store_selection_range(cx, rt, r)?;
    // Como Chrome, una seleccion puesta por un script dentro de un editable le da el foco.
    let Some((_, _, r)) = selection_range(cx, rt)? else { return Ok(()) };
    let host = sillar_webapi_core::elements::editing_host_of(&cx.doc(), r.start.0);
    match host {
        Some(h) if cx.page.borrow().focused != Some(h) => sillar_webapi_core::focus::set_focus(cx, rt, Some(h), false),
        _ => Ok(()),
    }
}

fn anchor_focus(cx: &Cx, rt: &mut Runtime) -> Res<Option<((NodeId, u32), (NodeId, u32))>> {
    let Some((_, _, r)) = selection_range(cx, rt)? else { return Ok(None) };
    let back = cx.page.borrow().ev.selection_backward;
    Ok(Some(if back { (r.end, r.start) } else { (r.start, r.end) }))
}

fn register_selection(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    let point = |which: u8| {
        move |cx: &Cx, rt: &mut Runtime, _call: &CallInfo| -> HostResult {
            let af = anchor_focus(cx, rt)?;
            match (af, which) {
                (None, 0 | 2) => Ok(Value::NULL),
                (None, _) => num(0.0),
                (Some((a, _)), 0) => cx.wrap(rt, a.0),
                (Some((a, _)), 1) => num(a.1 as f64),
                (Some((_, f)), 2) => cx.wrap(rt, f.0),
                (Some((_, f)), _) => num(f.1 as f64),
            }
        }
    };
    let collapse = |cx: &Cx, rt: &mut Runtime, call: &CallInfo| -> HostResult {
        if call.arg(0).is_null() {
            set_selection_range(cx, rt, None)?;
            return UNDEF;
        }
        if is_elsewhere(cx, rt, call.arg(0)) {
            check_arg_point(cx, rt, call, 0, "collapse")?;
            return UNDEF;
        }
        let n = arg_node(cx, rt, call, 0, "collapse")?;
        let o = to_u32(cx, rt, call.arg(1))?;
        check_point(cx, rt, cx, n, o)?;
        if !cx.doc().is_connected(n) {
            return UNDEF;
        }
        let r = new_range(cx, rt, (n, o), (n, o))?;
        set_selection_range(cx, rt, Some(r))?;
        UNDEF
    };
    (sillar_webapi_core::areas::areas().dom_members)("Selection", Cls::new(cx, "Selection"))
        .getter("anchorNode", point(0))
        .getter("anchorOffset", point(1))
        .getter("focusNode", point(2))
        .getter("focusOffset", point(3))
        .getter("isCollapsed", |cx, rt, _| {
            let r = selection_range(cx, rt)?;
            boolean(r.is_none_or(|x| x.2.start == x.2.end))
        })
        .getter("rangeCount", |cx, rt, _| num(if selection_range(cx, rt)?.is_some() { 1.0 } else { 0.0 }))
        .getter("type", |cx, rt, _| {
            let r = selection_range(cx, rt)?;
            sv(
                rt,
                match r {
                    None => "None",
                    Some(x) if x.2.start == x.2.end => "Caret",
                    Some(_) => "Range",
                },
            )
        })
        .getter("direction", |cx, rt, _| {
            let r = selection_range(cx, rt)?;
            let back = cx.page.borrow().ev.selection_backward;
            sv(
                rt,
                match r {
                    Some(x) if x.2.start != x.2.end => {
                        if back {
                            "backward"
                        } else {
                            "forward"
                        }
                    }
                    _ => "none",
                },
            )
        })
        .method("getRangeAt", 1, |cx, rt, call| {
            let i = to_u32(cx, rt, call.arg(0))?;
            match selection_range(cx, rt)? {
                Some((v, _, _)) if i == 0 => Ok(v),
                _ => Err(dom_err(cx, rt, "IndexSizeError", "The index provided is not a valid range index.")),
            }
        })
        .method("addRange", 1, |cx, rt, call| {
            // Un rango de otro documento tampoco entra.
            let at = holder(cx, rt, call.arg(0));
            if matches!(at, Holder::There(..)) && range_of(&at, rt, call.arg(0)).is_some() {
                return UNDEF;
            }
            let (_, r) = arg_range(cx, rt, call.arg(0))?;
            if selection_range(cx, rt)?.is_none() && cx.doc().is_connected(r.start.0) {
                set_selection_range(cx, rt, Some(call.arg(0)))?;
            }
            UNDEF
        })
        .method("removeRange", 1, |cx, rt, call| {
            let cur = selection_range(cx, rt)?;
            match cur {
                Some((v, _, _)) if rt.strict_equals(v, call.arg(0)) => {
                    set_selection_range(cx, rt, None)?;
                    UNDEF
                }
                _ => Err(dom_err(cx, rt, "NotFoundError", "The given range isn't in document.")),
            }
        })
        .method("removeAllRanges", 0, |cx, rt, _| {
            set_selection_range(cx, rt, None)?;
            UNDEF
        })
        .method("empty", 0, |cx, rt, _| {
            set_selection_range(cx, rt, None)?;
            UNDEF
        })
        .method("collapse", 1, collapse)
        .method("setPosition", 1, collapse)
        .method("collapseToStart", 0, |cx, rt, _| {
            let Some((_, _, r)) = selection_range(cx, rt)? else { return Err(dom_err(cx, rt, "InvalidStateError", "There is no selection to collapse.")) };
            let nr = new_range(cx, rt, r.start, r.start)?;
            set_selection_range(cx, rt, Some(nr))?;
            UNDEF
        })
        .method("collapseToEnd", 0, |cx, rt, _| {
            let Some((_, _, r)) = selection_range(cx, rt)? else { return Err(dom_err(cx, rt, "InvalidStateError", "There is no selection to collapse.")) };
            let nr = new_range(cx, rt, r.end, r.end)?;
            set_selection_range(cx, rt, Some(nr))?;
            UNDEF
        })
        .method("extend", 1, |cx, rt, call| {
            // En la norma el documento se mira antes que el desplazamiento.
            if is_elsewhere(cx, rt, call.arg(0)) {
                to_u32(cx, rt, call.arg(1))?;
                return UNDEF;
            }
            let n = arg_node(cx, rt, call, 0, "extend")?;
            let o = to_u32(cx, rt, call.arg(1))?;
            check_point(cx, rt, cx, n, o)?;
            let Some(((a, _), _)) = anchor_focus(cx, rt)?.map(|x| (x.0, x.1)) else {
                return Err(dom_err(cx, rt, "InvalidStateError", "This Selection object doesn't have any Ranges."));
            };
            let anchor = anchor_focus(cx, rt)?.map(|x| x.0).unwrap_or((a, 0));
            let back = cmp_points(&cx.doc(), (n, o), anchor) == Ordering::Less;
            let nr = if back { new_range(cx, rt, (n, o), anchor)? } else { new_range(cx, rt, anchor, (n, o))? };
            set_selection_range(cx, rt, Some(nr))?;
            cx.page.borrow_mut().ev.selection_backward = back;
            UNDEF
        })
        .method("setBaseAndExtent", 4, |cx, rt, call| {
            need(cx, rt, call, 4, "setBaseAndExtent")?;
            // Con que uno sea de otro documento no se hace nada, pero antes se miran los dos puntos.
            if is_elsewhere(cx, rt, call.arg(0)) || is_elsewhere(cx, rt, call.arg(2)) {
                check_arg_point(cx, rt, call, 0, "setBaseAndExtent")?;
                check_arg_point(cx, rt, call, 2, "setBaseAndExtent")?;
                return UNDEF;
            }
            let a = arg_node(cx, rt, call, 0, "setBaseAndExtent")?;
            let ao = to_u32(cx, rt, call.arg(1))?;
            let f = arg_node(cx, rt, call, 2, "setBaseAndExtent")?;
            let fo = to_u32(cx, rt, call.arg(3))?;
            check_point(cx, rt, cx, a, ao)?;
            check_point(cx, rt, cx, f, fo)?;
            let back = root_of(&cx.doc(), a) == root_of(&cx.doc(), f) && cmp_points(&cx.doc(), (f, fo), (a, ao)) == Ordering::Less;
            let nr = if back { new_range(cx, rt, (f, fo), (a, ao))? } else { new_range(cx, rt, (a, ao), (f, fo))? };
            set_selection_range(cx, rt, Some(nr))?;
            cx.page.borrow_mut().ev.selection_backward = back;
            UNDEF
        })
        .method("selectAllChildren", 1, |cx, rt, call| {
            if is_elsewhere(cx, rt, call.arg(0)) {
                return UNDEF;
            }
            let n = arg_node(cx, rt, call, 0, "selectAllChildren")?;
            if domcore::is_doctype(&cx.doc(), n) {
                return Err(dom_err(cx, rt, "InvalidNodeTypeError", "The node provided is of type 'DocumentType'."));
            }
            let len = child_count(&cx.doc(), n);
            let nr = new_range(cx, rt, (n, 0), (n, len))?;
            set_selection_range(cx, rt, Some(nr))?;
            UNDEF
        })
        .method("deleteFromDocument", 0, |cx, rt, _| {
            if let Some((v, _, _)) = selection_range(cx, rt)? {
                let f = sillar_webapi_core::bind::get(cx, rt, v, "deleteContents")?;
                sillar_webapi_core::bind::call(cx, rt, f, v, &[])?;
            }
            UNDEF
        })
        .method("containsNode", 1, |cx, rt, call| {
            if is_elsewhere(cx, rt, call.arg(0)) {
                return boolean(false);
            }
            let n = arg_node(cx, rt, call, 0, "containsNode")?;
            let partial = to_bool(rt, call.arg(1));
            let Some((_, _, r)) = selection_range(cx, rt)? else { return boolean(false) };
            let d = cx.doc();
            if root_of(&d, n) != root_of(&d, r.start.0) {
                return boolean(false);
            }
            let Some(p) = d.get(n).and_then(|x| x.parent()) else { return boolean(false) };
            let o = index_of(&d, n);
            let len = node_length(&d, n);
            let start_in = cmp_points(&d, r.start, (n, 0)) != Ordering::Greater;
            let end_in = cmp_points(&d, r.end, (n, len)) != Ordering::Less;
            let _ = (p, o);
            if partial {
                boolean(cmp_points(&d, r.start, (n, len)) != Ordering::Greater && cmp_points(&d, r.end, (n, 0)) != Ordering::Less)
            } else {
                boolean(start_in && end_in)
            }
        })
        .method("toString", 0, |cx, rt, _| {
            let s = match selection_range(cx, rt)? {
                Some((_, _, r)) => to_string(cx, &r, true),
                None => String::new(),
            };
            sv(rt, &s)
        })
        .obj(rt, reg);
    Ok(())
}
