//! `FileList`, `input.files`, `showPicker()` y el selector de un `input type=file`.
//!
//! El documento solo conoce de cada archivo su nombre, tamaño, tipo, fecha y el numero de su
//! permiso de lectura: nunca una ruta.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::{Cls, Reg, num};
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::data::{self, BlobData};
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::files::{self, Choosing};
use sillar_webapi_core::obj::{ObjData, Picked};
use sillar_webapi_host::files::{BlobBytes, ChosenFile};
use std::rc::Rc;
use std::sync::Arc;

/// Archivos de una sola eleccion, como mucho.
const MAX_FILES: usize = 20_000;

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    Cls::new(cx, "FileList")
        .own_indices()
        .getter("length", |cx, rt, call| match files::list_of(cx, rt, call.this) {
            Some(f) => num(f.len() as f64),
            None => Err(cx.type_error(rt, "Illegal invocation")),
        })
        .method("item", 1, |cx, rt, call| {
            let Some(list) = files::list_of(cx, rt, call.this) else { return Err(cx.type_error(rt, "Illegal invocation")) };
            let i = sillar_webapi_core::bind::to_u32(cx, rt, call.arg(0))?;
            if i as usize >= list.len() {
                return Ok(Value::NULL);
            }
            rt.get_index(call.this, i).map_err(|e| cx.jerr(e))
        })
        .obj(rt, reg);
    // Solo en los workers: la ventana no puede quedarse esperando a un disco.
    Cls::new(cx, "FileReaderSync")
        .ctor(|cx, rt, call| {
            let c = cx.c().get("FileReaderSync");
            cx.new_obj_for(rt, call, c, ObjData::Plain)
        })
        .method("readAsText", 1, |cx, rt, call| read_sync(cx, rt, call, 0))
        .method("readAsArrayBuffer", 1, |cx, rt, call| read_sync(cx, rt, call, 1))
        .method("readAsDataURL", 1, |cx, rt, call| read_sync(cx, rt, call, 2))
        .method("readAsBinaryString", 1, |cx, rt, call| read_sync(cx, rt, call, 3))
        .obj(rt, reg);
    Ok(())
}

fn read_sync(cx: &Cx, rt: &mut Runtime, call: &CallInfo, how: u8) -> HostResult {
    let c = cx.c().get("FileReaderSync");
    if !matches!(rt.host_data(call.this), Some((class, _)) if class == c) {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    let Some(b) = data::blob_of(cx, rt, call.arg(0)) else {
        return Err(cx.type_error(rt, "parameter 1 is not of type 'Blob'."));
    };
    let enc = match call.arg(1) {
        v if v.is_undefined() => None,
        v => Some(sillar_webapi_core::bind::to_str(cx, rt, v)?),
    };
    let Some(bytes) = files::read_now(cx, &b.bytes) else { return Err(data::not_readable(cx, rt)) };
    data::read_result(cx, rt, &b.ty, &bytes, how, enc.as_deref())
}

/// Lo que los archivos anaden a `HTMLInputElement`.
pub fn input_members(c: Cls) -> Cls {
    c.accessor("files", files_get, files_set).method("showPicker", 0, show_picker)
}

fn input(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<NodeId> {
    let n = sillar_webapi_core::element::this_element(cx, rt, call)?;
    if cx.doc().element(n).is_none_or(|e| &*e.name.as_str() != "input") {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    Ok(n)
}

fn is_file(cx: &Cx, n: NodeId) -> bool {
    sillar_webapi_core::domcore::get_attr(&cx.doc(), n, "type").is_some_and(|t| t.eq_ignore_ascii_case("file"))
}

fn files_get(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = input(cx, rt, call)?;
    if !is_file(cx, n) {
        return Ok(Value::NULL);
    }
    if let Some(p) = files::picked(cx, n) {
        return Ok(p.list.get(rt));
    }
    let list = files::new_list(cx, rt, Vec::new())?;
    let keep = rt.root(list);
    // Una lista vacia recien hecha no cambia nada de lo pintado.
    cx.s.borrow_mut().node_extra.entry(n).or_default().picked = Some(Rc::new(Picked { files: Rc::from([]), list: keep }));
    Ok(list)
}

fn files_set(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = input(cx, rt, call)?;
    let v = call.arg(0);
    if v.is_nullish() {
        return UNDEF;
    }
    let Some(list) = files::list_of(cx, rt, v) else {
        return Err(cx.type_error(rt, "Failed to set the 'files' property on 'HTMLInputElement': Failed to convert value to 'FileList'."));
    };
    if is_file(cx, n) {
        let keep = rt.root(v);
        files::set_picked(cx, rt, n, Some(Picked { files: list, list: keep }));
    }
    UNDEF
}

fn show_picker(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = input(cx, rt, call)?;
    let immutable = {
        let d = cx.doc();
        sillar_webapi_core::domcore::get_attr(&d, n, "readonly").is_some() || sillar_webapi_core::forms::is_disabled(&d, n)
    };
    if immutable {
        return Err(dom_err(
            cx,
            rt,
            "InvalidStateError",
            "Failed to execute 'showPicker' on 'HTMLInputElement': HTMLInputElement::showPicker() cannot be used on immutable controls.",
        ));
    }
    // Como la norma: en un marco de otro origen que la pestaña solo abren el de archivos y el de
    // color.
    let kind = sillar_webapi_core::domcore::get_attr(&cx.doc(), n, "type").map(|t| t.to_ascii_lowercase());
    if !matches!(kind.as_deref(), Some("file" | "color")) && in_foreign_frame(cx) {
        return Err(dom_err(cx, rt, "SecurityError", "Failed to execute 'showPicker' on 'HTMLInputElement': showPicker() called from cross-origin iframe."));
    }
    if !sillar_webapi_core::page::transient_activation(cx) {
        return Err(dom_err(
            cx,
            rt,
            "NotAllowedError",
            "Failed to execute 'showPicker' on 'HTMLInputElement': HTMLInputElement::showPicker() requires user activation.",
        ));
    }
    if is_file(cx, n) {
        choose(cx, rt, n)?;
    } else if sillar_webapi_core::blank::up(cx).is_none() {
        sillar_webapi_core::page::consume_activation(cx);
        cx.with_host(|h, d| h.show_picker(d, n));
    }
    UNDEF
}

/// El documento es un marco de otro origen que el de la pestaña.
fn in_foreign_frame(cx: &Cx) -> bool {
    let page = cx.page.borrow();
    let own = page.origin().serialize();
    page.frame.ancestor_origins.last().is_some_and(|top| own == "null" || *top != own)
}

/// Pide el selector para el campo `n`: activarlo (un clic, Intro, su etiqueta) o `showPicker()`.
/// Sin una pulsacion reciente del usuario no hay selector, y cada una sirve para uno.
pub fn choose(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    if !sillar_webapi_core::page::transient_activation(cx) {
        cx.console(sillar_webapi_host::host::ConsoleLevel::Warn, "File chooser dialog can only be shown with a user activation.");
        return Ok(());
    }
    let (multiple, directory, accept) = {
        let d = cx.doc();
        if sillar_webapi_core::forms::is_disabled(&d, n) {
            return Ok(());
        }
        let has = |a| sillar_webapi_core::domcore::get_attr(&d, n, a).is_some();
        (has("multiple"), has("webkitdirectory"), sillar_webapi_core::domcore::get_attr(&d, n, "accept").unwrap_or_default())
    };
    let accept: String = accept.chars().take(4096).collect();
    let request = cx.host().file_choose(multiple, directory, &accept);
    sillar_webapi_core::page::consume_activation(cx);
    let Some(request) = request else { return Ok(()) };
    let w = cx.wrap(rt, n)?;
    let keep = rt.root(w);
    cx.page.borrow_mut().choosing.insert(request, Choosing { input: n, keep, got: Vec::new() });
    Ok(())
}

/// El navegador contesta al selector `request`: un lote de lo elegido (`more`: vienen mas) o
/// `None` si se cerro sin elegir.
pub fn chosen(cx: &Cx, request: u32, got: Option<Vec<ChosenFile>>, more: bool) {
    let done = {
        let mut p = cx.page.borrow_mut();
        let cancelled = got.is_none();
        let Some(c) = p.choosing.get_mut(&request) else { return };
        if let Some(g) = got {
            let room = MAX_FILES.saturating_sub(c.got.len());
            c.got.extend(g.into_iter().take(room));
        }
        (cancelled || !more).then(|| p.choosing.remove(&request)).flatten().map(|c| (c, cancelled))
    };
    let Some((c, cancelled)) = done else { return };
    sillar_webapi_core::eventloop::queue_task(cx, Box::new(move |cx, rt| deliver(cx, rt, c, cancelled)));
}

fn deliver(cx: &Cx, rt: &mut Runtime, c: Choosing, cancelled: bool) -> Res<()> {
    let n = c.input;
    let _alive = &c.keep;
    if !is_file(cx, n) {
        return Ok(());
    }
    if cancelled {
        events::fire(cx, rt, Tgt::Node(n), "cancel", true, false, true)?;
        return Ok(());
    }
    let files: Vec<BlobData> = c
        .got
        .into_iter()
        .map(|f| BlobData {
            bytes: BlobBytes::file(f.id, f.size),
            ty: f.mime,
            file: Some((f.name, f.modified)),
            path: (!f.relative.is_empty()).then(|| Arc::from(f.relative)),
        })
        .collect();
    let list = files::new_list(cx, rt, files.clone())?;
    let keep = rt.root(list);
    files::set_picked(cx, rt, n, Some(Picked { files: files.into(), list: keep }));
    // `input` cruza las raices en la sombra; `change`, no.
    let w = cx.wrap(rt, n)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "Event", "input", true, false)?;
    events::with_event(cx, d, |e| e.composed = true);
    events::dispatch(cx, rt, Tgt::Node(n), w, ev, d)?;
    events::fire(cx, rt, Tgt::Node(n), "change", true, false, true)?;
    Ok(())
}
