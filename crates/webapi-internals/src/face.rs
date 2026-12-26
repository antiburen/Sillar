//! Elementos personalizados de formulario (HTML): lo que su `ElementInternals` pone de ellos
//! (`setFormValue`, `setValidity`) y su formulario y etiquetas. El nucleo lleva quien es de
//! formulario y avisa de su formulario y de si esta deshabilitado; la validez se pregunta como la
//! de los demas controles, en `rsm-webapi-forms`.

use rsm_dom::{Namespace, NodeId};
use rsm_js::{CallInfo, Runtime, Value};
use rsm_webapi_core::bind::*;
use rsm_webapi_core::collections::{CollKind, live_list};
use rsm_webapi_core::custom::face_el;
use rsm_webapi_core::cx::{Cx, Res, UNDEF};
use rsm_webapi_core::data::{FdValue, blob_of, form_data_entries};
use rsm_webapi_core::exc::dom_err;
use rsm_webapi_core::forms::{Entry, form_owner, state_changed};

/// Miembros de `ValidityStateFlags`, en el orden en que se leen, y su bit en el de
/// `ValidityState`.
const FLAGS: [(&str, u16); 10] = [
    ("badInput", 8),
    ("customError", 9),
    ("patternMismatch", 2),
    ("rangeOverflow", 6),
    ("rangeUnderflow", 5),
    ("stepMismatch", 7),
    ("tooLong", 3),
    ("tooShort", 4),
    ("typeMismatch", 1),
    ("valueMissing", 0),
];

/// `form`, delante de lo que dice de la validez.
pub fn form_member(c: Cls) -> Cls {
    c.getter("form", |cx, rt, info| {
        let el = face_el(cx, rt, info)?;
        let f = form_owner(cx, &cx.doc(), el);
        cx.wrap_opt(rt, f)
    })
}

/// `labels`, detras de la validez.
pub fn labels_member(c: Cls) -> Cls {
    c.getter("labels", |cx, rt, info| {
        let el = face_el(cx, rt, info)?;
        let v = cx.slot_get(rt, info.this, "labels")?;
        if v.is_object() {
            return Ok(v);
        }
        let l = live_list(cx, rt, el, CollKind::Labels)?;
        cx.slot_set(rt, info.this, "labels", l)?;
        Ok(l)
    })
}

/// Los metodos que escriben, al final de la interfaz.
pub fn value_members(c: Cls) -> Cls {
    c.method("setFormValue", 1, set_form_value).method("setValidity", 1, set_validity)
}

/// `(File or USVString or FormData)?` como entradas; sin nombre, con el del elemento.
fn submission(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Vec<(Option<String>, Entry)>> {
    if v.is_null() || v.is_undefined() {
        return Ok(Vec::new());
    }
    if let Some(entries) = form_data_entries(cx, rt, v) {
        return Ok(entries
            .into_iter()
            .map(|(k, v)| match v {
                FdValue::Str(s) => (Some(k), Entry::Str(s)),
                FdValue::File(b) => (Some(k), Entry::File(b)),
            })
            .collect());
    }
    // Un `Blob` que no es `File` se convierte a texto, como en Chrome.
    if let Some(b) = blob_of(cx, rt, v).filter(|b| b.file.is_some()) {
        return Ok(vec![(None, Entry::File(b))]);
    }
    Ok(vec![(None, Entry::Str(to_str(cx, rt, v)?.into()))])
}

fn set_form_value(cx: &Cx, rt: &mut Runtime, info: &CallInfo) -> Result<Value, Value> {
    let el = face_el(cx, rt, info)?;
    need(cx, rt, info, 1, "setFormValue")?;
    let value = submission(cx, rt, info.arg(0))?;
    cx.s.borrow_mut().node_extra.entry(el).or_default().face.get_or_insert_default().value = value;
    UNDEF
}

fn set_validity(cx: &Cx, rt: &mut Runtime, info: &CallInfo) -> Result<Value, Value> {
    let el = face_el(cx, rt, info)?;
    need(cx, rt, info, 1, "setValidity")?;
    let dict = info.arg(0);
    let mut flags = 0;
    if !(dict.is_null() || dict.is_undefined()) {
        if !dict.is_object() {
            return Err(cx.type_error(rt, "The provided value is not of type 'ValidityStateFlags'."));
        }
        for (name, bit) in FLAGS {
            let v = dict_get(cx, rt, dict, name)?;
            if rt.to_boolean(v) {
                flags |= 1 << bit;
            }
        }
    }
    let mut message = match info.args.get(1) {
        Some(v) if !v.is_undefined() => String::from(to_str(cx, rt, *v)?).replace("\r\n", "\n").replace('\r', "\n"),
        _ => String::new(),
    };
    if flags == 0 {
        message.clear();
    } else if message.is_empty() {
        return Err(cx.type_error(rt, "The second argument should not be empty if one or more flags in the first argument are true."));
    }
    let anchor = anchor_of(cx, rt, el, info.arg(2))?;
    {
        let mut s = cx.s.borrow_mut();
        let face = s.node_extra.entry(el).or_default().face.get_or_insert_default();
        (face.flags, face.message, face.anchor) = (flags, message, anchor);
    }
    state_changed(cx, rt, el);
    UNDEF
}

/// El elemento donde se ensenia el aviso: un `HTMLElement` de dentro, sombras incluidas.
fn anchor_of(cx: &Cx, rt: &mut Runtime, el: NodeId, v: Value) -> Res<Option<NodeId>> {
    if v.is_undefined() {
        return Ok(None);
    }
    let Some(n) = cx.node_of(rt, v).filter(|&n| cx.doc().element(n).is_some_and(|e| e.namespace == Namespace::Html)) else {
        return Err(cx.type_error(rt, "parameter 3 is not of type 'HTMLElement'."));
    };
    if !cx.doc().shadow_including_inclusive_descendants(el).any(|x| x == n) {
        return Err(dom_err(cx, rt, "NotFoundError", "The Element argument should be a shadow-including inclusive descendant of the target element."));
    }
    Ok(Some(n))
}
