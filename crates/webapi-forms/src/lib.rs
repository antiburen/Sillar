//! Formularios: valores, comprobacion de validez, envio, activacion (`click`), `dialog`,
//! `details`, `img`, `meter`, `progress` y popover. Las consultas puras estan en el nucleo
//! (`sillar_webapi_core::forms`), que llama aqui por sus enganches ([`HOOKS`]).

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_css::StateFlags;
use sillar_dom::{Document, Namespace, NodeId};
use sillar_formvalue::{Kind, Limits, MomentType, Style, civil_from_days, days_from_civil};
use sillar_html::encoding::Encoding;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::areas::areas;
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, State, UNDEF};
use sillar_webapi_core::data::BlobData;
use sillar_webapi_core::domcore::{self, get_attr, has_attr};
use sillar_webapi_core::element::this_element;
use sillar_webapi_core::elements::{parse_float, parse_int};
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::forms::{
    Entry, Validity, ValiditySeen, checked, checked_in, display_size, entry_str, explicit_selected, form_owner, html_is, image_source, input_type, is_disabled,
    is_listed, label_control, local, multipart, node_of_data, option_disabled, option_select, option_selected, option_selected_in, select_options,
    set_user_validity, state_changed, tag,
};
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_host::host::ConsoleLevel;

/// Lo que el nucleo llama de este crate.
pub const HOOKS: sillar_webapi_core::areas::Forms = sillar_webapi_core::areas::Forms {
    register,
    install: install_named_constructors,
    click: click_method,
    image_members: image_extras,
    control_members: form_extras,
    set_checked,
    set_length: options_set_length,
    selected_index: options_selected_index_get,
    set_selected_index: options_selected_index_set,
    add_option: options_add,
    remove_option: options_remove,
    set_option: options_index_set,
    entries: construct_entries,
    entry_texts,
    sync_controls,
    state_flags,
    invalid,
    dispatch_click,
    commit_value,
    // Lo demas lo pone `sillar-webapi-dialogs`.
    ..sillar_webapi_core::areas::Forms::NONE
};

fn is_submittable(d: &Document, n: NodeId) -> bool {
    matches!(local(d, n).as_str(), "button" | "input" | "select" | "textarea") || d.is_form_associated(n)
}
#[derive(PartialEq)]
enum Mode {
    Value,
    Default,
    DefaultOn,
    Filename,
}
fn value_mode(t: &str) -> Mode {
    match t {
        "hidden" | "submit" | "image" | "reset" | "button" => Mode::Default,
        "checkbox" | "radio" => Mode::DefaultOn,
        "file" => Mode::Filename,
        _ => Mode::Value,
    }
}

/// El numero que vale un valor en los campos que lo tienen (numeros, fechas y horas).
fn numeric_value(t: &str, v: &str) -> Option<f64> {
    sillar_formvalue::number(Kind::of(t)?, v)
}

/// El valor de un campo de tipo `t` que vale `x`.
fn format_number(t: &str, x: f64) -> Option<String> {
    match Kind::of(t)? {
        Kind::Number | Kind::Range => x.is_finite().then(|| sillar_webapi_core::window_api::fmt_num(x)),
        Kind::Moment(ty) => sillar_formvalue::format(ty, x),
    }
}

/// `min`, `max` y `step` de un control.
fn limits(d: &Document, n: NodeId, kind: Kind) -> Limits {
    let attr = |a: &str| get_attr(d, n, a);
    Limits::new(kind, attr("min").as_deref(), attr("max").as_deref(), attr("step").as_deref(), attr("value").as_deref())
}

/// Saneado del valor segun el tipo.
fn sanitize(t: &str, v: &str, d: &Document, n: NodeId) -> String {
    let strip_nl = |s: &str| s.chars().filter(|c| *c != '\n' && *c != '\r').collect::<String>();
    let trim = |s: &str| s.trim_matches(|c: char| c.is_ascii_whitespace()).to_string();
    match t {
        "text" | "search" | "tel" | "password" => strip_nl(v),
        "url" => trim(&strip_nl(v)),
        "email" => {
            let s = strip_nl(v);
            if has_attr(d, n, "multiple") { s.split(',').map(trim).collect::<Vec<_>>().join(",") } else { trim(&s) }
        }
        "number" => {
            if sillar_formvalue::valid_float(v) {
                v.to_string()
            } else {
                String::new()
            }
        }
        "range" => match v.parse::<f64>().ok().filter(|_| sillar_formvalue::valid_float(v)) {
            Some(x) => sillar_webapi_core::window_api::fmt_num(x),
            None => String::new(),
        },
        "color" => sillar_css::Color::well(v, has_attr(d, n, "alpha"), get_attr(d, n, "colorspace").as_deref()),
        "date" | "time" | "month" | "week" | "datetime-local" => MomentType::of(t).and_then(|ty| sillar_formvalue::sanitize(ty, v)).unwrap_or_default(),
        _ => v.to_string(),
    }
}

fn range_bounds(d: &Document, n: NodeId) -> (f64, f64) {
    let min = get_attr(d, n, "min").and_then(|s| parse_float(&s)).unwrap_or(0.0);
    let max = get_attr(d, n, "max").and_then(|s| parse_float(&s)).unwrap_or(100.0);
    (min, if max < min { min } else { max })
}

/// Valor actual de un control (`input`, `textarea`, `select`).
pub(crate) fn control_value(cx: &Cx, d: &Document, n: NodeId) -> String {
    let s = cx.s.borrow();
    control_value_in(d, &s, n)
}
/// Lo que se pinta en el control: el valor, salvo en un campo de archivo, donde es el nombre del
/// elegido o cuantos son (vacio sin ninguno).
fn shown_value_in(d: &Document, s: &State, n: NodeId) -> String {
    if local(d, n) != "input" || input_type(d, n) != "file" {
        return control_value_in(d, s, n);
    }
    let files = s.node_extra.get(&n).and_then(|x| x.picked.as_ref()).map(|p| &p.files[..]).unwrap_or_default();
    match files {
        [] => String::new(),
        [one] if one.path.is_none() => one.file.as_ref().map_or(String::new(), |f| f.0.to_string()),
        many => sillar_strings::file_count(many.len()),
    }
}
fn control_value_in(d: &Document, s: &State, n: NodeId) -> String {
    let x = s.node_extra.get(&n);
    match local(d, n).as_str() {
        "input" => {
            let t = input_type(d, n);
            match value_mode(&t) {
                Mode::Value => {
                    let raw = match x.and_then(|x| x.value.clone()) {
                        Some(v) => v,
                        None => sanitize(&t, &get_attr(d, n, "value").unwrap_or_default(), d, n),
                    };
                    if t == "range" {
                        let (min, max) = range_bounds(d, n);
                        let v = raw.parse::<f64>().ok().filter(|v| v.is_finite()).unwrap_or(if max < min { min } else { min + (max - min) / 2.0 });
                        let step = get_attr(d, n, "step").and_then(|s| parse_float(&s)).filter(|s| *s > 0.0).unwrap_or(1.0);
                        let base = min;
                        let mut v = v.clamp(min, max);
                        let k = ((v - base) / step).round();
                        v = base + k * step;
                        if v > max {
                            v -= step;
                        }
                        return sillar_webapi_core::window_api::fmt_num(v);
                    }
                    raw
                }
                Mode::Default => get_attr(d, n, "value").unwrap_or_default(),
                Mode::DefaultOn => get_attr(d, n, "value").unwrap_or_else(|| "on".into()),
                // Como Chrome: nunca la ruta, solo el nombre del primero.
                Mode::Filename => match x.and_then(|x| x.picked.as_ref()).and_then(|p| p.files.first()) {
                    Some(f) => format!("C:\\fakepath\\{}", f.file.as_ref().map_or("", |f| f.0.as_str())),
                    None => String::new(),
                },
            }
        }
        "textarea" => x.and_then(|x| x.value.clone()).unwrap_or_else(|| textarea_default(d, n)).replace("\r\n", "\n").replace('\r', "\n"),
        "select" => select_options(d, n).into_iter().find(|&o| option_selected_in(d, s, o)).map(|o| option_value(d, o)).unwrap_or_default(),
        "output" => d.text_content(n),
        _ => String::new(),
    }
}
fn textarea_default(d: &Document, n: NodeId) -> String {
    domcore::child_text(d, n)
}

/// Grupo de radio: misma raiz, mismo formulario y mismo nombre.
fn radio_group(cx: &Cx, d: &Document, n: NodeId) -> Vec<NodeId> {
    let Some(name) = get_attr(d, n, "name").filter(|s| !s.is_empty()) else { return vec![n] };
    let form = form_owner(cx, d, n);
    let root = domcore::root_of(d, n);
    std::iter::once(root)
        .chain(d.descendants(root))
        .filter(|&x| {
            html_is(d, x, "input") && input_type(d, x) == "radio" && get_attr(d, x, "name").as_deref() == Some(name.as_str()) && form_owner(cx, d, x) == form
        })
        .collect()
}

pub(crate) fn set_checked(cx: &Cx, rt: &mut Runtime, n: NodeId, v: bool) -> Res<()> {
    let group = {
        let d = cx.doc();
        if v && html_is(&d, n, "input") && input_type(&d, n) == "radio" { radio_group(cx, &d, n) } else { Vec::new() }
    };
    {
        let mut s = cx.s.borrow_mut();
        for g in group {
            if g != n {
                let x = s.node_extra.entry(g).or_default();
                x.checked = Some(false);
            }
        }
        let x = s.node_extra.entry(n).or_default();
        x.checked = Some(v);
        x.dirty_checked = true;
    }
    state_changed(cx, rt, n);
    Ok(())
}

/// Las opciones elegidas de un `<select>`, de una sola pasada (hay listas de miles).
fn selected_options(d: &Document, s: &State, sel: NodeId) -> Vec<NodeId> {
    let opts = select_options(d, sel);
    let mut marked = opts.iter().copied().filter(|&o| explicit_selected(d, s, o));
    if has_attr(d, sel, "multiple") {
        return marked.collect();
    }
    let first = || opts.iter().copied().find(|&o| display_size(d, sel) == 1 && !option_disabled(d, o));
    marked.next_back().or_else(first).into_iter().collect()
}
fn option_text(d: &Document, o: NodeId) -> String {
    let mut t = String::new();
    for x in d.descendants(o) {
        if d.ancestors(x).take_while(|&a| a != o).any(|a| html_is(d, a, "script")) {
            continue;
        }
        if let Some(s) = d.get(x).and_then(|y| y.as_text()) {
            t.push_str(s);
        }
    }
    t.split_ascii_whitespace().collect::<Vec<_>>().join(" ")
}
fn option_value(d: &Document, o: NodeId) -> String {
    get_attr(d, o, "value").unwrap_or_else(|| option_text(d, o))
}
fn select_option(cx: &Cx, rt: &mut Runtime, o: NodeId, v: bool) {
    let others = {
        let d = cx.doc();
        match option_select(&d, o) {
            Some(sel) if v && !has_attr(&d, sel, "multiple") => select_options(&d, sel),
            _ => Vec::new(),
        }
    };
    {
        let mut s = cx.s.borrow_mut();
        for x in others {
            if x != o {
                let e = s.node_extra.entry(x).or_default();
                e.selected = Some(false);
            }
        }
        let e = s.node_extra.entry(o).or_default();
        e.selected = Some(v);
        e.dirty_selected = true;
    }
    state_changed(cx, rt, o);
    // Quien muestra la eleccion es el `<select>`: sin avisar de el seguiria la anterior.
    let select = option_select(&cx.doc(), o);
    if let Some(select) = select {
        state_changed(cx, rt, select);
    }
}
fn selected_index(cx: &Cx, sel: NodeId) -> i32 {
    let d = cx.doc();
    let s = cx.s.borrow();
    select_options(&d, sel).iter().position(|&o| option_selected_in(&d, &s, o)).map_or(-1, |i| i as i32)
}
fn set_selected_index(cx: &Cx, rt: &mut Runtime, sel: NodeId, i: i32) {
    let opts = select_options(&cx.doc(), sel);
    {
        let mut s = cx.s.borrow_mut();
        for &o in &opts {
            let e = s.node_extra.entry(o).or_default();
            e.selected = Some(false);
        }
    }
    if i >= 0
        && let Some(&o) = opts.get(i as usize)
    {
        select_option(cx, rt, o, true);
    } else {
        state_changed(cx, rt, sel);
    }
}
/// El `select` de una coleccion `options`.
fn options_root(cx: &Cx, data: u64) -> Option<NodeId> {
    match cx.s.borrow().objs.get(data) {
        Some(ObjData::Collection(c)) if c.kind == sillar_webapi_core::collections::CollKind::Options => Some(c.root),
        _ => None,
    }
}
fn coll_root(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<NodeId> {
    match cx.obj_data(rt, v).and_then(|d| options_root(cx, d)) {
        Some(n) => Ok(n),
        None => Err(cx.type_error(rt, "Illegal invocation")),
    }
}
pub(crate) fn options_set_length(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let sel = coll_root(cx, rt, call.this)?;
    set_length(cx, rt, sel, call.arg(0))
}
fn set_length(cx: &Cx, rt: &mut Runtime, sel: NodeId, v: Value) -> HostResult {
    let n = to_u32(cx, rt, v)?.min(100_000);
    let opts = select_options(&cx.doc(), sel);
    if (n as usize) < opts.len() {
        for &o in &opts[n as usize..] {
            domcore::remove(cx, rt, o, false)?;
        }
    } else {
        for _ in opts.len()..n as usize {
            let o = domcore::create_element(cx, rt, Namespace::Html, "option")?;
            domcore::append(cx, rt, o, sel)?;
        }
    }
    UNDEF
}
pub(crate) fn options_selected_index_get(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let sel = coll_root(cx, rt, call.this)?;
    num(selected_index(cx, sel) as f64)
}
pub(crate) fn options_selected_index_set(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let sel = coll_root(cx, rt, call.this)?;
    let i = to_i32(cx, rt, call.arg(0))?;
    set_selected_index(cx, rt, sel, i);
    UNDEF
}
fn add_option(cx: &Cx, rt: &mut Runtime, sel: NodeId, call: &CallInfo) -> HostResult {
    let Some(el) = cx.node_of(rt, call.arg(0)).filter(|&n| {
        let d = cx.doc();
        html_is(&d, n, "option") || html_is(&d, n, "optgroup")
    }) else {
        return Err(cx.type_error(rt, "The provided value is not of type '(HTMLOptionElement or HTMLOptGroupElement)'."));
    };
    if domcore::is_inclusive_ancestor(&cx.doc(), el, sel) {
        return Err(dom_err(cx, rt, "HierarchyRequestError", "The new element contains the select."));
    }
    let before = call.arg(1);
    let reference = if before.is_nullish() {
        None
    } else if let Some(b) = cx.node_of(rt, before) {
        if !domcore::is_inclusive_ancestor(&cx.doc(), sel, b) {
            return Err(dom_err(cx, rt, "NotFoundError", "The node before which the new node is to be inserted is not a descendant of this node."));
        }
        Some(b)
    } else {
        let i = to_i32(cx, rt, before)?;
        select_options(&cx.doc(), sel).get(i.max(0) as usize).copied().filter(|_| i >= 0)
    };
    let parent = reference.and_then(|r| domcore::parent(&cx.doc(), r)).unwrap_or(sel);
    domcore::pre_insert(cx, rt, el, parent, reference)?;
    UNDEF
}
pub(crate) fn options_add(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let sel = coll_root(cx, rt, call.this)?;
    add_option(cx, rt, sel, call)
}
fn remove_index(cx: &Cx, rt: &mut Runtime, sel: NodeId, i: i32) -> HostResult {
    if i < 0 {
        return UNDEF;
    }
    let o = select_options(&cx.doc(), sel).get(i as usize).copied();
    if let Some(o) = o {
        domcore::remove(cx, rt, o, false)?;
    }
    UNDEF
}
pub(crate) fn options_remove(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let sel = coll_root(cx, rt, call.this)?;
    let i = to_i32(cx, rt, call.arg(0))?;
    remove_index(cx, rt, sel, i)
}
fn set_option_at(cx: &Cx, rt: &mut Runtime, sel: NodeId, i: u32, v: Value) -> Res<bool> {
    if v.is_null() {
        remove_index(cx, rt, sel, i as i32)?;
        return Ok(true);
    }
    let Some(o) = cx.node_of(rt, v).filter(|&n| html_is(&cx.doc(), n, "option")) else {
        return Err(cx.type_error(rt, "The provided value is not of type 'HTMLOptionElement'."));
    };
    let opts = select_options(&cx.doc(), sel);
    if (i as usize) < opts.len() {
        let old = opts[i as usize];
        let p = domcore::parent(&cx.doc(), old).unwrap_or(sel);
        domcore::replace(cx, rt, old, o, p)?;
    } else {
        for _ in opts.len()..(i as usize).min(100_000) {
            let e = domcore::create_element(cx, rt, Namespace::Html, "option")?;
            domcore::append(cx, rt, e, sel)?;
        }
        domcore::append(cx, rt, o, sel)?;
    }
    Ok(true)
}
pub(crate) fn options_index_set(cx: &Cx, rt: &mut Runtime, data: u64, i: u32, v: Value) -> Result<bool, Value> {
    match options_root(cx, data) {
        Some(sel) => set_option_at(cx, rt, sel, i, v),
        None => Ok(false),
    }
}

pub fn will_validate(d: &Document, n: NodeId) -> bool {
    let name = local(d, n);
    if d.is_form_associated(n) {
        return !(is_disabled(d, n) || has_attr(d, n, "readonly") || d.ancestors(n).any(|a| html_is(d, a, "datalist")));
    }
    if !matches!(name.as_str(), "input" | "select" | "textarea" | "button") {
        return false;
    }
    if is_disabled(d, n) || d.ancestors(n).any(|a| html_is(d, a, "datalist")) {
        return false;
    }
    match name.as_str() {
        "input" => {
            let t = input_type(d, n);
            !matches!(t.as_str(), "hidden" | "reset" | "button") && !has_attr(d, n, "readonly")
        }
        "button" => (areas().forms.button_type)(d, n) == "submit",
        "textarea" => !has_attr(d, n, "readonly"),
        _ => true,
    }
}

/// Todo lo de `validity` menos `pattern`, que comprueba quien llama: con su patron y lo escrito.
fn built_in_validity(cx: &Cx, d: &Document, s: &State, n: NodeId, seen: &mut ValiditySeen) -> (Validity, Option<String>, String) {
    if d.is_form_associated(n) {
        let bits = s.node_extra.get(&n).and_then(|x| x.face.as_ref()).map_or(0, |f| f.flags);
        return (Validity::of_bits(bits), None, String::new());
    }
    let mut v = Validity { custom_error: s.node_extra.get(&n).is_some_and(|x| !x.custom_validity.is_empty()), ..Default::default() };
    if !will_validate(d, n) {
        return (Validity::default(), None, String::new());
    }
    let name = local(d, n);
    let value = control_value_in(d, s, n);
    let required = has_attr(d, n, "required");
    let mut pattern = None;
    match name.as_str() {
        "input" => {
            let t = input_type(d, n);
            if t == "radio" {
                v.value_missing = radio_missing(cx, d, s, n, seen);
            } else if required {
                v.value_missing = match t.as_str() {
                    "checkbox" => !checked_in(d, s, n),
                    "file" => s.node_extra.get(&n).and_then(|x| x.picked.as_ref()).is_none_or(|p| p.files.is_empty()),
                    _ => value_mode(&t) == Mode::Value && value.is_empty(),
                };
            }
            v.bad_input = bad_input(d, s, n);
            let dirty = s.node_extra.get(&n).is_some_and(|x| x.dirty_value);
            if !value.is_empty() {
                match t.as_str() {
                    "email" => {
                        let ok = |e: &str| {
                            e.split_once('@').is_some_and(|(a, b)| {
                                !a.is_empty() && !b.is_empty() && !b.starts_with('.') && !b.ends_with('.') && !e.contains(char::is_whitespace)
                            })
                        };
                        v.type_mismatch = if has_attr(d, n, "multiple") { value.split(',').any(|x| !ok(x)) } else { !ok(&value) };
                    }
                    "url" => v.type_mismatch = sillar_url::Url::parse(&value).is_err(),
                    _ => {}
                }
                if matches!(t.as_str(), "text" | "search" | "url" | "tel" | "email" | "password")
                    && let Some(p) = get_attr(d, n, "pattern")
                {
                    pattern = Some(p);
                }
                let len = value.encode_utf16().count() as i64;
                if dirty {
                    if let Some(max) = get_attr(d, n, "maxlength").and_then(|x| parse_int(&x)).filter(|x| *x >= 0) {
                        v.too_long = len > max;
                    }
                    if let Some(min) = get_attr(d, n, "minlength").and_then(|x| parse_int(&x)).filter(|x| *x >= 0) {
                        v.too_short = len < min;
                    }
                }
                if let Some(kind) = Kind::of(&t)
                    && let Some(x) = sillar_formvalue::number(kind, &value)
                {
                    let limits = limits(d, n, kind);
                    v.range_underflow = limits.underflow(x);
                    v.range_overflow = limits.overflow(x);
                    v.step_mismatch = limits.step_mismatch(x);
                }
            }
        }
        "textarea" => {
            if required && value.is_empty() {
                v.value_missing = true;
            }
            if s.node_extra.get(&n).is_some_and(|x| x.dirty_value) {
                let len = value.encode_utf16().count() as i64;
                if let Some(max) = get_attr(d, n, "maxlength").and_then(|x| parse_int(&x)).filter(|x| *x >= 0) {
                    v.too_long = len > max;
                }
                if let Some(min) = get_attr(d, n, "minlength").and_then(|x| parse_int(&x)).filter(|x| *x >= 0) {
                    v.too_short = len < min && len > 0;
                }
            }
        }
        "select" if required => {
            let opts = select_options(d, n);
            let sel: Vec<NodeId> = opts.iter().copied().filter(|&o| option_selected_in(d, s, o)).collect();
            let placeholder = !has_attr(d, n, "multiple")
                && display_size(d, n) == 1
                && opts.first().is_some_and(|&o| option_value(d, o).is_empty() && d.get(o).and_then(|x| x.parent()) == Some(n));
            v.value_missing = sel.is_empty() || (placeholder && sel.len() == 1 && Some(&sel[0]) == opts.first());
        }
        _ => {}
    }
    (v, pattern, value)
}

fn validity_of(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<Validity> {
    let (mut v, pattern, value) = built_in_validity(cx, &cx.doc(), &cx.s.borrow(), n, &mut ValiditySeen::default());
    if let Some(p) = pattern {
        let f = cx.misc(rt, "patternTest");
        let pv = rt.string(&p)?;
        let vv = rt.string(&value)?;
        let multiple = has_attr(&cx.doc(), n, "multiple");
        match rt.call_raw(f, Value::UNDEFINED, &[pv, vv, Value::boolean(multiple)]) {
            Ok(r) => v.pattern_mismatch = r == Value::FALSE,
            Err(e) if cx.is_term(e) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(v)
}

/// A un grupo de radios le falta uno si alguno es obligatorio y ninguno esta marcado; entonces lo
/// les falta a todos. Los grupos del arbol se miran de una vez.
fn radio_missing(cx: &Cx, d: &Document, s: &State, n: NodeId, seen: &mut ValiditySeen) -> bool {
    let Some(name) = get_attr(d, n, "name").filter(|s| !s.is_empty()) else { return has_attr(d, n, "required") && !checked_in(d, s, n) };
    let root = domcore::root_of(d, n);
    let groups = seen.radios.entry(root).or_insert_with(|| {
        let mut all: std::collections::HashMap<_, (bool, bool)> = Default::default();
        for x in std::iter::once(root).chain(d.descendants(root)).filter(|&x| html_is(d, x, "input") && input_type(d, x) == "radio") {
            if let Some(name) = get_attr(d, x, "name").filter(|s| !s.is_empty()) {
                let group = all.entry((form_owner(cx, d, x), name)).or_default();
                (group.0, group.1) = (group.0 || has_attr(d, x, "required"), group.1 || checked_in(d, s, x));
            }
        }
        all
    });
    groups.get(&(form_owner(cx, d, n), name)).is_some_and(|&(required, checked)| required && !checked)
}

/// Si el control `n` no cumple sus restricciones, sin ejecutar nada de la pagina.
fn control_invalid(cx: &Cx, d: &Document, s: &State, n: NodeId, seen: &mut ValiditySeen) -> bool {
    if let Some(&known) = seen.controls.get(&n) {
        return known;
    }
    let (v, pattern, value) = built_in_validity(cx, d, s, n, seen);
    // Un elemento personalizado conserva sus indicadores aunque no se valide.
    let bad = !v.valid() && will_validate(d, n)
        || pattern.is_some_and(|p| {
            *seen.patterns.entry((p, value, has_attr(d, n, "multiple"))).or_insert_with_key(|(p, value, multiple)| {
                let fails = |v: &str| sillar_js::pattern_matches(p, v) == Some(false);
                if *multiple { value.split(',').any(fails) } else { fails(value) }
            })
        });
    seen.controls.insert(n, bad);
    bad
}

/// `:invalid`. Solo se calcula cuando un selector lo pide; un `form` o un `fieldset` lo es si lo es
/// alguno de sus controles, que se miran todos los del arbol de una vez.
pub(crate) fn invalid(cx: &Cx, d: &Document, s: &State, n: NodeId, seen: &mut ValiditySeen) -> bool {
    if !matches!(local(d, n).as_str(), "form" | "fieldset") {
        return control_invalid(cx, d, s, n, seen);
    }
    let root = domcore::root_of(d, n);
    if !seen.groups.contains_key(&root) {
        let mut holding = std::collections::HashSet::new();
        for c in std::iter::once(root).chain(d.descendants(root)) {
            if is_submittable(d, c) && control_invalid(cx, d, s, c, seen) {
                holding.extend(form_owner(cx, d, c));
                holding.extend(d.ancestors(c).filter(|&a| html_is(d, a, "fieldset")));
            }
        }
        seen.groups.insert(root, holding);
    }
    seen.groups.get(&root).is_some_and(|g| g.contains(&n))
}

pub fn validation_message(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<String> {
    let v = validity_of(cx, rt, n)?;
    let custom = cx.s.borrow().node_extra.get(&n).map(|x| x.custom_validity.clone()).unwrap_or_default();
    if !custom.is_empty() {
        return Ok(custom);
    }
    // Los mismos textos que la burbuja del navegador, en el idioma de la interfaz.
    let d = cx.doc();
    let kind = if local(&d, n) == "input" { input_type(&d, n) } else { local(&d, n) };
    let len = || control_value_in(&d, &cx.s.borrow(), n).encode_utf16().count();
    let limit = |a: &str| get_attr(&d, n, a).and_then(|x| parse_int(&x)).map_or(0, |x| x.max(0) as usize);
    use sillar_strings as t;
    Ok(if v.bad_input {
        if kind == "number" { t::FORM_NUMBER.into() } else { t::FORM_BAD_DATE.into() }
    } else if v.value_missing {
        match kind.as_str() {
            "checkbox" => t::FORM_CHECKBOX.into(),
            "radio" => t::FORM_RADIO.into(),
            "select" => t::FORM_SELECT.into(),
            "file" => t::FORM_FILE.into(),
            _ => t::FORM_REQUIRED.into(),
        }
    } else if v.type_mismatch {
        match kind.as_str() {
            "email" => t::FORM_EMAIL.into(),
            "url" => t::FORM_URL.into(),
            _ => t::FORM_INVALID.into(),
        }
    } else if v.pattern_mismatch {
        t::FORM_PATTERN.into()
    } else if v.too_long {
        t::form_too_long(limit("maxlength"), len())
    } else if v.too_short {
        t::form_too_short(limit("minlength"), len())
    } else if v.range_underflow || v.range_overflow || v.step_mismatch {
        let value = control_value_in(&d, &cx.s.borrow(), n);
        let style = Style::of(t::lang().code());
        Kind::of(&kind).and_then(|k| sillar_formvalue::range_message(&limits(&d, n, k), sillar_formvalue::number(k, &value)?, &style)).unwrap_or_default()
    } else {
        String::new()
    })
}

/// Lo que el usuario dejo escrito no da un valor: una fecha u hora a medias, o un `number` que no lo es.
fn bad_input(d: &Document, s: &State, n: NodeId) -> bool {
    s.node_extra.get(&n).is_some_and(|x| x.bad_input) && matches!(Kind::of(&input_type(d, n)), Some(Kind::Number | Kind::Moment(_)))
}

/// `checkValidity` de un control; dispara `invalid` si no es valido: `Some(false)` si la pagina
/// lo cancela.
fn check_control(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<Option<bool>> {
    let v = validity_of(cx, rt, n)?;
    if v.valid() || !will_validate(&cx.doc(), n) {
        return Ok(None);
    }
    events::fire(cx, rt, Tgt::Node(n), "invalid", false, true, true).map(Some)
}
/// Con `report` (un envio o `reportValidity`), el primero cuyo `invalid` no se cancelo recibe el
/// foco y el aviso.
fn check_form(cx: &Cx, rt: &mut Runtime, f: NodeId, report: bool) -> Res<bool> {
    let controls = form_controls(cx, f);
    let mut ok = true;
    let mut first = None;
    for c in controls {
        if is_submittable(&cx.doc(), c)
            && let Some(shown) = check_control(cx, rt, c)?
        {
            ok = false;
            first = first.or(shown.then_some(c));
        }
    }
    if let Some(n) = first.filter(|_| report) {
        report_invalid(cx, rt, n)?;
    }
    Ok(ok)
}
fn report_invalid(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    let anchor = cx.s.borrow().node_extra.get(&n).and_then(|x| x.face.as_ref()).and_then(|f| f.anchor);
    if let Some(t) = sillar_webapi_core::focus::focus_node(cx, rt, anchor.unwrap_or(n))? {
        cx.with_host(|h, d| {
            h.scroll_into_view(d, t, "nearest", "nearest", sillar_webapi_core::ScrollBehavior::Auto);
            h.report_invalid(d, t);
        });
    }
    Ok(())
}
fn form_controls(cx: &Cx, f: NodeId) -> Vec<NodeId> {
    let d = cx.doc();
    let root = domcore::root_of(&d, f);
    d.descendants(root).filter(|&n| is_listed(&d, n) && form_owner(cx, &d, n) == Some(f)).collect()
}

/// Indicadores de estado para el estilo (`:checked`, `:invalid`, `:modal`...).
pub(crate) fn state_flags(cx: &Cx, d: &Document, s: &State, n: NodeId) -> u32 {
    let _ = cx;
    let Some(e) = d.element(n) else { return 0 };
    if e.namespace != Namespace::Html {
        return 0;
    }
    let mut f = 0;
    let x = s.node_extra.get(&n);
    if x.is_some_and(|x| x.popover_open) {
        f |= StateFlags::POPOVER_OPEN.0;
    }
    if d.is_form_associated(n) && x.and_then(|x| x.face.as_ref()).is_some_and(|x| x.flags != 0) && will_validate(d, n) {
        f |= StateFlags::INVALID.0;
    }
    f |= user_flag(d, s, n);
    match &*e.name.as_str() {
        "input" => {
            let t = input_type(d, n);
            if t == "checkbox" || t == "radio" {
                f |= StateFlags::CHECKED_DIRTY.0;
                if checked_in(d, s, n) {
                    f |= StateFlags::CHECKED.0;
                }
            }
            if x.is_some_and(|x| x.indeterminate) && t == "checkbox" {
                f |= StateFlags::INDETERMINATE.0;
            }
            if x.is_some_and(|x| x.dirty_value) {
                f |= StateFlags::VALUE_DIRTY.0;
            }
            if !control_value_in(d, s, n).is_empty() {
                f |= StateFlags::HAS_VALUE.0;
            }
            if let Some(kind) = Kind::of(&t) {
                let limits = limits(d, n, kind);
                if kind == Kind::Range || limits.min.is_some() || limits.max.is_some() {
                    let value = sillar_formvalue::number(kind, &control_value_in(d, s, n));
                    let out = kind != Kind::Range && value.is_some_and(|x| limits.underflow(x) || limits.overflow(x));
                    f |= if out { StateFlags::OUT_OF_RANGE.0 } else { StateFlags::IN_RANGE.0 };
                }
            }
        }
        "option" => {
            f |= StateFlags::CHECKED_DIRTY.0;
            if option_selected_in(d, s, n) {
                f |= StateFlags::CHECKED.0;
            }
        }
        "textarea" => {
            if x.is_some_and(|x| x.dirty_value) {
                f |= StateFlags::VALUE_DIRTY.0;
            }
        }
        "dialog" if x.is_some_and(|x| x.dialog_modal) && has_attr(d, n, "open") => {
            f |= StateFlags::MODAL.0;
        }
        _ => {}
    }
    f
}

/// Los pares de un envio como texto (el `formData` del evento `navigate`).
fn entry_texts(cx: &Cx, form: NodeId, submitter: Option<NodeId>) -> Vec<(String, String)> {
    entry_list(cx, form, submitter, "UTF-8").iter().map(|(k, v)| (k.clone(), entry_str(v).to_string())).collect()
}

/// "constructing the entry list".
/// Lista de entradas de un formulario; `charset` es el valor de un `_charset_` oculto.
pub(crate) fn entry_list(cx: &Cx, form: NodeId, submitter: Option<NodeId>, charset: &str) -> Vec<(String, Entry)> {
    let controls = form_controls(cx, form);
    let d = cx.doc();
    let s = cx.s.borrow();
    let mut out = Vec::new();
    for n in controls {
        if !is_submittable(&d, n) || is_disabled(&d, n) || d.ancestors(n).any(|a| html_is(&d, a, "datalist")) {
            continue;
        }
        let name_s = local(&d, n);
        let is_button = name_s == "button" || (name_s == "input" && matches!(input_type(&d, n).as_str(), "submit" | "image" | "reset" | "button"));
        if is_button && Some(n) != submitter {
            continue;
        }
        let t = if name_s == "input" { input_type(&d, n) } else { String::new() };
        if (t == "checkbox" || t == "radio") && !checked_in(&d, &s, n) {
            continue;
        }
        let name = get_attr(&d, n, "name").unwrap_or_default();
        if t == "image" {
            let p = if name.is_empty() { String::new() } else { format!("{name}.") };
            out.push((format!("{p}x"), Entry::Str("0".into())));
            out.push((format!("{p}y"), Entry::Str("0".into())));
            continue;
        }
        if d.is_form_associated(n) {
            let value = s.node_extra.get(&n).and_then(|x| x.face.as_ref()).map_or(&[][..], |f| &f.value);
            for (own, e) in value {
                let key = own.clone().unwrap_or_else(|| name.clone());
                if own.is_some() || !name.is_empty() {
                    out.push((key, e.clone()));
                }
            }
            continue;
        }
        if name.is_empty() {
            continue;
        }
        match name_s.as_str() {
            "select" => {
                for o in select_options(&d, n) {
                    if option_selected_in(&d, &s, o) && !option_disabled(&d, o) {
                        out.push((name.clone(), Entry::Str(option_value(&d, o))));
                    }
                }
            }
            "input" if t == "file" => match s.node_extra.get(&n).and_then(|x| x.picked.as_ref()) {
                Some(p) if !p.files.is_empty() => out.extend(p.files.iter().map(|f| (name.clone(), Entry::File(f.clone())))),
                _ => out.push((name.clone(), Entry::File(BlobData::no_file()))),
            },
            "input" if t == "hidden" && name.eq_ignore_ascii_case("_charset_") => out.push((name.clone(), Entry::Str(charset.into()))),
            "textarea" => out.push((name.clone(), Entry::Str(control_value_in(&d, &s, n).replace('\n', "\r\n")))),
            _ => out.push((name.clone(), Entry::Str(control_value_in(&d, &s, n)))),
        }
        if (name_s == "textarea" || matches!(t.as_str(), "text" | "search"))
            && let Some(dn) = get_attr(&d, n, "dirname").filter(|x| !x.is_empty())
        {
            out.push((dn, Entry::Str("ltr".into())));
        }
    }
    out
}

/// "construct the entry list": lo reunido de los controles, despues de que el evento `formdata` lo
/// haya podido cambiar. `None` si ya se esta construyendo la de ese formulario.
pub(crate) fn construct_entries(cx: &Cx, rt: &mut Runtime, form: NodeId, submitter: Option<NodeId>, charset: &str) -> Res<Option<Vec<(String, Entry)>>> {
    if cx.s.borrow().node_extra.get(&form).is_some_and(|x| x.flag & BUILDING_ENTRIES != 0) {
        return Ok(None);
    }
    cx.s.borrow_mut().node_extra.entry(form).or_default().flag |= BUILDING_ENTRIES;
    let out = fire_formdata(cx, rt, form, entry_list(cx, form, submitter, charset));
    if let Some(x) = cx.s.borrow_mut().node_extra.get_mut(&form) {
        x.flag &= !BUILDING_ENTRIES;
    }
    out.map(Some)
}

/// Marca de `node_extra.flag` mientras corre `formdata`.
const BUILDING_ENTRIES: u32 = 4;

fn fire_formdata(cx: &Cx, rt: &mut Runtime, form: NodeId, list: Vec<(String, Entry)>) -> Res<Vec<(String, Entry)>> {
    let fd = sillar_webapi_core::data::new_form_data(cx, rt, list)?;
    let keep = rt.root(fd);
    let out = (|| {
        let fw = cx.wrap(rt, form)?;
        let (ev, d) = events::new_trusted_event(cx, rt, "FormDataEvent", "formdata", true, false)?;
        cx.slot_set(rt, ev, "formData", keep.get(rt))?;
        events::dispatch(cx, rt, Tgt::Node(form), fw, ev, d)?;
        let v = keep.get(rt);
        let entries = sillar_webapi_core::data::form_data_entries(cx, rt, v).unwrap_or_default();
        Ok(entries
            .into_iter()
            .map(|(k, v)| match v {
                sillar_webapi_core::data::FdValue::Str(s) => (k, Entry::Str(s)),
                sillar_webapi_core::data::FdValue::File(b) => (k, Entry::File(b)),
            })
            .collect())
    })();
    drop(keep);
    out
}

/// El usuario envia el formulario sin pulsar su boton (Intro en un campo).
#[doc(hidden)] // interno de sillar-webapi
pub fn implicit_submission(cx: &Cx, rt: &mut Runtime, form: NodeId, submitter: Option<NodeId>) -> Res<()> {
    submit_form(cx, rt, form, submitter, false, false)
}

fn submit_form(cx: &Cx, rt: &mut Runtime, form: NodeId, submitter: Option<NodeId>, from_method: bool, aside: bool) -> Res<()> {
    {
        let x = cx.s.borrow().node_extra.get(&form).map_or(0, |x| x.flag);
        if x & 1 != 0 {
            return Ok(());
        }
    }
    // Como Chrome: sin `allow-forms` no pasa nada, ni validacion, ni `submit`, ni `javascript:`.
    if sandboxed(cx) {
        cx.console(ConsoleLevel::Warn, "form submission blocked: the frame is sandboxed without 'allow-forms'");
        return Ok(());
    }
    if !from_method {
        // Tambien con `novalidate`; `submit()` no.
        for c in form_controls(cx, form) {
            set_user_validity(cx, rt, c);
        }
        let novalidate = {
            let d = cx.doc();
            has_attr(&d, form, "novalidate") || submitter.is_some_and(|s| has_attr(&d, s, "formnovalidate"))
        };
        if !novalidate && !check_form(cx, rt, form, true)? {
            return Ok(());
        }
        let fw = cx.wrap(rt, form)?;
        let (ev, d) = events::new_trusted_event(cx, rt, "SubmitEvent", "submit", true, true)?;
        let sv_ = cx.wrap_opt(rt, submitter)?;
        cx.slot_set(rt, ev, "submitter", sv_)?;
        if !events::dispatch(cx, rt, Tgt::Node(form), fw, ev, d)? {
            return Ok(());
        }
    }
    let attr = |name: &str, button_attr: &str| -> Option<String> {
        let d = cx.doc();
        submitter.and_then(|s| get_attr(&d, s, button_attr)).or_else(|| get_attr(&d, form, name))
    };
    // "Pick an encoding for the form": la primera etiqueta valida de `accept-charset` o la del documento.
    let enc = match get_attr(&cx.doc(), form, "accept-charset") {
        Some(list) => list.split(|c: char| c.is_ascii_whitespace()).find_map(|l| Encoding::for_label(l.as_bytes())).unwrap_or(Encoding::Utf8),
        None => sillar_webapi_core::page::doc_encoding(cx),
    }
    .output_encoding();
    let Some(entries) = construct_entries(cx, rt, form, submitter, enc.name())? else { return Ok(()) };
    // `formdata` pudo quitar el formulario del documento.
    if !cx.doc().is_connected(form) {
        return Ok(());
    }
    let action = attr("action", "formaction").filter(|s| !s.is_empty());
    let url = match action {
        Some(a) => sillar_webapi_core::page::resolve(cx, &a),
        None => Some(sillar_webapi_core::page::doc_url(cx)),
    };
    let Some(mut url) = url else { return Ok(()) };
    let method = attr("method", "formmethod").unwrap_or_default().to_ascii_lowercase();
    let enctype = attr("enctype", "formenctype").unwrap_or_default().to_ascii_lowercase();
    let target = attr("target", "formtarget").unwrap_or_default();
    if method == "dialog" {
        let dialog = cx.doc().ancestors(form).find(|&a| html_is(&cx.doc(), a, "dialog"));
        if let Some(dl) = dialog {
            let rv = submitter.map(|s| get_attr(&cx.doc(), s, "value").unwrap_or_default());
            (areas().forms.close_dialog)(cx, rt, dl, rv, None)?;
        }
        return Ok(());
    }
    let pairs: Vec<(String, String)> = entries.iter().map(|(k, v)| (k.clone(), entry_str(v).to_string())).collect();
    let encoded = sillar_url::form_urlencoded::serialize_encoded(pairs.iter().map(|(a, b)| (a.as_str(), b.as_str())), &|s, sink| {
        sillar_html::encoding::encode_or_fail(enc, s, sink)
    });
    let scheme = url.scheme().to_string();
    let user_gesture = sillar_webapi_core::page::transient_activation(cx);
    let req = if method == "post" && (scheme == "http" || scheme == "https") {
        let (body, ct) = match enctype.as_str() {
            "multipart/form-data" => {
                let mut b = [0u8; 12];
                cx.host().random_bytes(&mut b);
                let boundary = format!("----SillarFormBoundary{}", b.iter().map(|x| format!("{:02x}", x)).collect::<String>());
                let Some(body) = multipart(&entries, &boundary, enc) else {
                    cx.console(ConsoleLevel::Warn, "form submission blocked: the files are too large");
                    return Ok(());
                };
                (body, format!("multipart/form-data; boundary={boundary}"))
            }
            "text/plain" => {
                let text: String = pairs.iter().map(|(k, v)| format!("{k}={v}\r\n")).collect();
                (sillar_html::encoding::encode(enc, &text).into_owned().into(), "text/plain".into())
            }
            _ => (encoded.into_bytes().into(), "application/x-www-form-urlencoded".into()),
        };
        let (body, files) = body.body();
        sillar_webapi_host::host::NavigationRequest {
            url: url.as_str().to_string(),
            method: "POST".into(),
            body: Some(body.to_vec()),
            files,
            content_type: Some(ct),
            target,
            user_gesture,
            replace: sillar_webapi_core::page::replaces_entry(cx),
            form: true,
            source: Some(form),
            aside,
        }
    } else {
        if scheme == "http" || scheme == "https" || scheme == "file" {
            // Con el `?` aunque no haya campos: la consulta queda vacia, no ausente.
            url.set_search(&format!("?{encoded}"));
        }
        sillar_webapi_host::host::NavigationRequest {
            url: url.as_str().to_string(),
            method: "GET".into(),
            body: None,
            files: Vec::new(),
            content_type: None,
            target,
            user_gesture,
            replace: sillar_webapi_core::page::replaces_entry(cx),
            form: true,
            source: Some(form),
            aside,
        }
    };
    // CSP `form-action` (sin respaldo de `default-src`): negada, no se envia.
    let doc = sillar_webapi_core::page::policy_url(cx);
    let mark = sillar_webapi_core::csp::mark(cx);
    let allowed = sillar_webapi_core::csp::check(cx, "form-action", url.as_str(), |p| p.allows(&["form-action"], &url, &doc));
    sillar_webapi_core::csp::locate(cx, rt, mark);
    if !allowed {
        return Ok(());
    }
    // Una accion `javascript:` no envia nada.
    if scheme == "javascript" {
        return (sillar_webapi_core::areas::areas().javascript_navigation)(cx, rt, url.as_str(), &req.target, None);
    }
    cx.host().form_submitted(form);
    if (req.target.is_empty() || req.target.eq_ignore_ascii_case("_self"))
        && let Ok(u) = sillar_url::Url::parse(&req.url)
        && !(sillar_webapi_core::areas::areas().navigation_form)(cx, rt, u, form, (req.method == "POST").then_some(&pairs[..]))?
    {
        return Ok(());
    }
    cx.host().navigate(req);
    Ok(())
}

/// Si el `sandbox` deja a este documento sin formularios: el suyo o el de un marco en blanco que
/// lo contiene.
fn sandboxed(cx: &Cx) -> bool {
    let Some((p, n)) = sillar_webapi_core::blank::up(cx) else { return cx.page.borrow().sandboxed_forms };
    let attr = sillar_webapi_core::blank::frame_sandbox(&p, n);
    attr.is_some_and(|s| !s.split_ascii_whitespace().any(|t| t.eq_ignore_ascii_case("allow-forms"))) || sandboxed(&p)
}

fn reset_form(cx: &Cx, rt: &mut Runtime, form: NodeId) -> Res<()> {
    if !events::fire(cx, rt, Tgt::Node(form), "reset", true, true, true)? {
        return Ok(());
    }
    let controls = form_controls(cx, form);
    for &c in &controls {
        if cx.doc().is_form_associated(c) {
            sillar_webapi_core::custom::face_reset(cx, rt, c);
        }
    }
    let mut s = cx.s.borrow_mut();
    let d = cx.doc();
    let reset = controls.clone();
    d.note_state_change();
    for c in controls {
        if let Some(x) = s.node_extra.get_mut(&c) {
            x.value = None;
            x.dirty_value = false;
            x.user_validity = false;
            (x.bad_input, x.value_set) = (false, true);
            x.checked = None;
            x.dirty_checked = false;
            x.custom_validity.clear();
            x.picked = None;
        }
        if html_is(&d, c, "select") {
            for o in select_options(&d, c) {
                if let Some(x) = s.node_extra.get_mut(&o) {
                    x.selected = None;
                    x.dirty_selected = false;
                }
            }
        }
    }
    drop(d);
    drop(s);
    // Lo que se pinta vuelve tambien a sus valores de partida.
    for c in reset {
        state_changed(cx, rt, c);
    }
    Ok(())
}

// ---- activacion ----

/// `element.click()`.
pub(crate) fn click_method(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = this_element(cx, rt, call)?;
    if is_disabled(&cx.doc(), n) {
        return UNDEF;
    }
    // Evita la recursion de click() desde su propio oyente.
    let busy = cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.flag & 2 != 0);
    if busy {
        return UNDEF;
    }
    cx.s.borrow_mut().node_extra.entry(n).or_default().flag |= 2;
    let r = synthetic_click(cx, rt, n, false);
    if let Some(x) = cx.s.borrow_mut().node_extra.get_mut(&n) {
        x.flag &= !2;
    }
    r?;
    UNDEF
}

/// Despacha `click` con la activacion del estandar (casillas que cambian antes
/// del despacho y se restauran si se cancela). Devuelve si no se cancelo.
pub(crate) fn synthetic_click(cx: &Cx, rt: &mut Runtime, n: NodeId, trusted: bool) -> Res<bool> {
    let w = cx.wrap(rt, n)?;
    let (ev, d) = events::new_event_by(cx, rt, "PointerEvent", "click", true, true, trusted)?;
    events::with_event(cx, d, |e| {
        e.composed = true;
        e.set_num("detail", if trusted { 1.0 } else { 0.0 });
        e.set_str("pointerType", Some("".into()));
        e.set_num("pointerId", -1.0);
    });
    let g = rt.global_object();
    cx.slot_set(rt, ev, "view", g)?;
    dispatch_click(cx, rt, n, w, ev, d)
}

/// Despacho de un `click` ya creado (sintetico o del integrador) con su activacion.
pub(crate) fn dispatch_click(cx: &Cx, rt: &mut Runtime, n: NodeId, w: Value, ev: Value, d: u64) -> Res<bool> {
    // Elemento con comportamiento de activacion: el objetivo o el antepasado mas cercano.
    let activation = {
        let doc = cx.doc();
        std::iter::once(n).chain(doc.ancestors(n)).find(|&a| has_activation(&doc, a))
    };
    let pre = match activation {
        Some(a) => legacy_pre_activation(cx, rt, a)?,
        None => None,
    };
    // Un clic con Ctrl o Mayus abre el enlace aparte, tambien el de un ancla.
    let aside = events::with_event(cx, d, |e| e.is_trusted() && ["ctrlKey", "shiftKey"].iter().any(|k| e.num(k) != 0.0));
    let by_user = events::with_event(cx, d, |e| e.is_trusted()) == Some(true);
    let ok = events::dispatch(cx, rt, Tgt::Node(n), w, ev, d)?;
    if let Some(a) = activation {
        if ok {
            // Un radio que ya estaba marcado no cambia: ni `input` ni `change`.
            if !(pre.is_some_and(|p| p.0) && input_type(&cx.doc(), a) == "radio") {
                if by_user && pre.is_some() {
                    set_user_validity(cx, rt, a);
                }
                activate(cx, rt, a, n, aside == Some(true), d)?;
            }
        } else if let Some(prev) = pre {
            restore_pre_activation(cx, rt, a, prev)?;
        }
    }
    Ok(ok)
}

/// El `href` de un `<a>` de SVG o, si no lo tiene, su `xlink:href`.
fn svg_href(d: &Document, n: NodeId) -> Option<&str> {
    let e = d.element(n).filter(|e| e.namespace == Namespace::Svg && e.name == *"a")?;
    let find = |plain: bool| e.attributes.iter().find(|a| a.name == *"href" && a.namespace.is_none() == plain);
    find(true).or_else(|| find(false)).map(|a| &*a.value)
}

fn has_activation(d: &Document, n: NodeId) -> bool {
    if svg_href(d, n).is_some() {
        return !sillar_webapi_core::elements::is_editable(d, n);
    }
    match tag(d, n).as_deref().unwrap_or_default() {
        // Un enlace en una zona editable no se sigue: ahi se escribe.
        "a" | "area" => has_attr(d, n, "href") && !sillar_webapi_core::elements::is_editable(d, n),
        "button" | "label" | "summary" => true,
        "input" => !matches!(
            input_type(d, n).as_str(),
            "hidden" | "text" | "search" | "tel" | "url" | "email" | "password" | "number" | "range" | "date" | "month" | "week" | "time" | "datetime-local"
        ),
        _ => false,
    }
}

/// Estado anterior: (checked, indeterminate, radio antes marcado del grupo).
type PreState = (bool, bool, Option<NodeId>);
fn legacy_pre_activation(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<Option<PreState>> {
    let (t, is_input) = {
        let d = cx.doc();
        (input_type(&d, n), html_is(&d, n, "input"))
    };
    if !is_input || is_disabled(&cx.doc(), n) {
        return Ok(None);
    }
    let old = checked(cx, &cx.doc(), n);
    let ind = cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.indeterminate);
    match t.as_str() {
        "checkbox" => {
            cx.s.borrow_mut().node_extra.entry(n).or_default().indeterminate = false;
            set_checked(cx, rt, n, !old)?;
            Ok(Some((old, ind, None)))
        }
        "radio" => {
            let prev = {
                let d = cx.doc();
                radio_group(cx, &d, n).into_iter().find(|&g| checked(cx, &d, g))
            };
            set_checked(cx, rt, n, true)?;
            Ok(Some((old, ind, prev)))
        }
        _ => Ok(None),
    }
}
fn restore_pre_activation(cx: &Cx, rt: &mut Runtime, n: NodeId, prev: PreState) -> Res<()> {
    let (old, ind, radio_prev) = prev;
    let t = input_type(&cx.doc(), n);
    if t == "checkbox" {
        cx.s.borrow_mut().node_extra.entry(n).or_default().indeterminate = ind;
        set_checked(cx, rt, n, old)?;
    } else if t == "radio" {
        match radio_prev {
            Some(p) if p != n => set_checked(cx, rt, p, true)?,
            _ => set_checked(cx, rt, n, old)?,
        }
    }
    Ok(())
}

fn activate(cx: &Cx, rt: &mut Runtime, a: NodeId, target: NodeId, aside: bool, from: u64) -> Res<()> {
    let svg = svg_href(&cx.doc(), a).map(str::to_string);
    let name = if svg.is_some() { "a".into() } else { local(&cx.doc(), a) };
    match name.as_str() {
        "a" | "area" => {
            let href = svg.or_else(|| get_attr(&cx.doc(), a, "href")).unwrap_or_default();
            // Aparte, un enlace `javascript:` no hace nada.
            if let Some(u) = sillar_webapi_core::page::resolve(cx, &href).filter(|u| !aside || u.scheme() != "javascript") {
                let tgt = if aside { "_blank".into() } else { get_attr(&cx.doc(), a, "target").unwrap_or_default() };
                sillar_webapi_core::window_api::navigate_from(cx, rt, u, false, &tgt, Some(a), aside)?;
            }
        }
        "button" => {
            if is_disabled(&cx.doc(), a) {
                return Ok(());
            }
            let t = (areas().forms.button_type)(&cx.doc(), a);
            let form = form_owner(cx, &cx.doc(), a);
            // Sin formulario que enviar o restablecer, su orden o su popover.
            match (t, form) {
                ("reset", Some(f)) => reset_form(cx, rt, f)?,
                ("submit", Some(f)) => submit_form(cx, rt, f, Some(a), false, aside)?,
                _ => (areas().forms.activate_command)(cx, rt, a)?,
            }
        }
        "input" => {
            if is_disabled(&cx.doc(), a) {
                return Ok(());
            }
            let t = input_type(&cx.doc(), a);
            let form = form_owner(cx, &cx.doc(), a);
            match t.as_str() {
                "checkbox" | "radio" => {
                    if cx.doc().is_connected(a) {
                        sillar_webapi_core::input::fire_input(cx, rt, a)?;
                        events::fire(cx, rt, Tgt::Node(a), "change", true, false, true)?;
                    }
                }
                "submit" | "image" => {
                    if let Some(f) = form {
                        submit_form(cx, rt, f, Some(a), false, aside)?;
                    }
                }
                "reset" => {
                    if let Some(f) = form {
                        reset_form(cx, rt, f)?;
                    }
                }
                "file" => (sillar_webapi_core::areas::areas().files_choose)(cx, rt, a)?,
                // Como la norma, enseñar el selector pide un gesto del usuario y lo gasta.
                "color" if sillar_webapi_core::page::transient_activation(cx) => {
                    sillar_webapi_core::page::consume_activation(cx);
                    if sillar_webapi_core::blank::up(cx).is_none() {
                        cx.with_host(|h, d| h.show_picker(d, a));
                    }
                }
                "button" => {
                    (areas().forms.invoke_popover)(cx, rt, a)?;
                }
                _ => {}
            }
        }
        "label" => {
            let ctrl = label_control(&cx.doc(), a);
            if let Some(c) = ctrl
                && !cx.page.borrow().labels_held
                && c != target
                && !domcore::is_inclusive_ancestor(&cx.doc(), c, target)
            {
                sillar_webapi_core::focus::focus_node(cx, rt, c)?;
                if !is_disabled(&cx.doc(), c) {
                    let (w, ev, d) = sillar_webapi_core::input::relayed_click(cx, rt, c, from)?;
                    dispatch_click(cx, rt, c, w, ev, d)?;
                }
            }
        }
        "summary" => {
            let details = domcore::parent(&cx.doc(), a).filter(|&p| html_is(&cx.doc(), p, "details"));
            if let Some(dt) = details
                && cx.doc().children(dt).find(|&c| html_is(&cx.doc(), c, "summary")) == Some(a)
            {
                toggle_details(cx, rt, dt)?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// Abre un `<details>` cerrado y cierra uno abierto, como al pulsar su `<summary>`.
pub fn toggle_details(cx: &Cx, rt: &mut Runtime, details: NodeId) -> Res<()> {
    if has_attr(&cx.doc(), details, "open") {
        domcore::remove_attribute(cx, rt, details, None, "open").map(drop)
    } else {
        domcore::set_attribute(cx, rt, details, None, None, "open", "")
    }
}

pub(crate) fn image_extras(c: Cls) -> Cls {
    let size = |which: u8| {
        move |cx: &Cx, rt: &mut Runtime, call: &CallInfo| {
            let n = this_element(cx, rt, call)?;
            let rect = cx.with_host(|h, d| h.client_rects(d, n)).first().copied();
            let attr = if which == 0 { "width" } else { "height" };
            let v = match rect {
                Some(r) if cx.doc().is_connected(n) => {
                    if which == 0 {
                        r.width
                    } else {
                        r.height
                    }
                }
                _ => match get_attr(&cx.doc(), n, attr).and_then(|s| parse_int(&s)).filter(|v| *v >= 0) {
                    Some(v) => v as f64,
                    None => cx.with_host(|h, d| h.image_state(d, n)).natural.map_or(0.0, |s| if which == 0 { s.0 as f64 } else { s.1 as f64 }),
                },
            };
            num(v.floor())
        }
    };
    let natural = |which: u8| {
        move |cx: &Cx, rt: &mut Runtime, call: &CallInfo| {
            let n = this_element(cx, rt, call)?;
            let s = cx.with_host(|h, d| h.image_state(d, n)).natural;
            num(s.map_or(0.0, |s| if which == 0 { s.0 as f64 } else { s.1 as f64 }))
        }
    };
    c.accessor("width", size(0), |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        let v = Some(to_u32(cx, rt, call.arg(0))?).filter(|&v| v <= i32::MAX as u32).unwrap_or(0);
        domcore::set_attribute(cx, rt, n, None, None, "width", &v.to_string())?;
        UNDEF
    })
    .accessor("height", size(1), |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        let v = Some(to_u32(cx, rt, call.arg(0))?).filter(|&v| v <= i32::MAX as u32).unwrap_or(0);
        domcore::set_attribute(cx, rt, n, None, None, "height", &v.to_string())?;
        UNDEF
    })
    .getter("naturalWidth", natural(0))
    .getter("naturalHeight", natural(1))
    .getter("complete", |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        boolean(!image_source(&cx.doc(), n) || cx.with_host(|h, d| h.image_state(d, n)).complete)
    })
    .getter("currentSrc", |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        sv(rt, &cx.with_host(|h, d| h.image_state(d, n)).current_src)
    })
    .getter("x", |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        num(cx.with_host(|h, d| h.client_rects(d, n)).first().map_or(0.0, |r| r.x))
    })
    .getter("y", |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        num(cx.with_host(|h, d| h.client_rects(d, n)).first().map_or(0.0, |r| r.y))
    })
    .method("decode", 0, sillar_webapi_core::eventloop::image_decode)
}

// ---- controles ----

fn this_control(cx: &Cx, rt: &mut Runtime, call: &CallInfo, names: &[&str]) -> Res<NodeId> {
    let n = this_element(cx, rt, call)?;
    if !names.contains(&local(&cx.doc(), n).as_str()) {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    Ok(n)
}

/// El control de `this`: el elemento, o el de su `ElementInternals`.
fn control_of<const INTERNALS: bool>(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<NodeId> {
    if INTERNALS { sillar_webapi_core::custom::face_el(cx, rt, call) } else { this_element(cx, rt, call) }
}

fn validity_obj<const INTERNALS: bool>(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = control_of::<INTERNALS>(cx, rt, call)?;
    let v = cx.slot_get(rt, call.this, "validity")?;
    if v.is_object() {
        return Ok(v);
    }
    let c = cx.c().get("ValidityState");
    let o = cx.new_obj(rt, c, ObjData::Validity(n))?;
    cx.slot_set(rt, o, "el", call.this)?;
    cx.slot_set(rt, call.this, "validity", o)?;
    Ok(o)
}

/// `select.showPicker()`: despliega la lista, con un gesto del usuario.
fn show_select_picker(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = this_control(cx, rt, call, &["select"])?;
    let fail = |cx: &Cx, rt: &mut Runtime, name: &str, why: &str| {
        Err(dom_err(cx, rt, name, &format!("Failed to execute 'showPicker' on 'HTMLSelectElement': showPicker() {why}.")))
    };
    if is_disabled(&cx.doc(), n) {
        return fail(cx, rt, "InvalidStateError", "cannot be used on immutable controls");
    }
    let foreign = {
        let page = cx.page.borrow();
        let own = page.origin().serialize();
        page.frame.ancestor_origins.last().is_some_and(|top| own == "null" || *top != own)
    };
    if foreign {
        return fail(cx, rt, "SecurityError", "called from cross-origin iframe");
    }
    if !sillar_webapi_core::page::transient_activation(cx) {
        return fail(cx, rt, "NotAllowedError", "requires user activation");
    }
    if sillar_webapi_core::blank::up(cx).is_none() {
        cx.with_host(|h, d| h.show_picker(d, n));
    }
    UNDEF
}

/// `willValidate`, `validity` y `validationMessage`.
pub fn validity_getters<const INTERNALS: bool>(c: Cls) -> Cls {
    c.getter("willValidate", |cx, rt, call| {
        let n = control_of::<INTERNALS>(cx, rt, call)?;
        boolean(will_validate(&cx.doc(), n))
    })
    .getter("validity", validity_obj::<INTERNALS>)
    .getter("validationMessage", |cx, rt, call| {
        let n = control_of::<INTERNALS>(cx, rt, call)?;
        // De un elemento personalizado se da lo que puso, aunque no se valide, como Chrome.
        if INTERNALS {
            let m = cx.s.borrow().node_extra.get(&n).and_then(|x| x.face.as_ref()).map(|f| f.message.clone()).unwrap_or_default();
            return sv(rt, &m);
        }
        if !will_validate(&cx.doc(), n) {
            return sv(rt, "");
        }
        let m = validation_message(cx, rt, n)?;
        sv(rt, &m)
    })
}

/// `checkValidity` y `reportValidity`.
pub fn validity_methods<const INTERNALS: bool>(c: Cls) -> Cls {
    c.method("checkValidity", 0, |cx, rt, call| {
        let n = control_of::<INTERNALS>(cx, rt, call)?;
        boolean(check_control(cx, rt, n)?.is_none())
    })
    .method("reportValidity", 0, |cx, rt, call| {
        let n = control_of::<INTERNALS>(cx, rt, call)?;
        let invalid = check_control(cx, rt, n)?;
        if invalid == Some(true) {
            report_invalid(cx, rt, n)?;
        }
        boolean(invalid.is_none())
    })
}

fn constraint_mixin(c: Cls) -> Cls {
    validity_methods::<false>(validity_getters::<false>(c))
        .method("setCustomValidity", 1, |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            need(cx, rt, call, 1, "setCustomValidity")?;
            let m = arg_str(cx, rt, call, 0)?;
            cx.s.borrow_mut().node_extra.entry(n).or_default().custom_validity = m.into();
            state_changed(cx, rt, n);
            UNDEF
        })
        .getter("form", |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let f = form_owner(cx, &cx.doc(), n);
            cx.wrap_opt(rt, f)
        })
        .getter("labels", |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = cx.slot_get(rt, call.this, "labels")?;
            if v.is_object() {
                return Ok(v);
            }
            let l = sillar_webapi_core::collections::live_list(cx, rt, n, sillar_webapi_core::collections::CollKind::Labels)?;
            cx.slot_set(rt, call.this, "labels", l)?;
            Ok(l)
        })
}

fn set_value(cx: &Cx, rt: &mut Runtime, n: NodeId, v: &str) -> Res<()> {
    let (name, t) = {
        let d = cx.doc();
        (local(&d, n), input_type(&d, n))
    };
    match name.as_str() {
        "input" => match value_mode(&t) {
            Mode::Value => {
                let s = sanitize(&t, v, &cx.doc(), n);
                let len = sillar_webapi_core::domcore::utf16_len(&s);
                let mut st = cx.s.borrow_mut();
                let x = st.node_extra.entry(n).or_default();
                x.value = Some(s);
                x.dirty_value = true;
                x.sel_start = len;
                x.sel_end = len;
                (x.bad_input, x.value_set) = (false, true);
            }
            Mode::Default | Mode::DefaultOn => domcore::set_attribute(cx, rt, n, None, None, "value", v)?,
            Mode::Filename => {
                if !v.is_empty() {
                    return Err(dom_err(
                        cx,
                        rt,
                        "InvalidStateError",
                        "This input element accepts a filename, which may only be programmatically set to the empty string.",
                    ));
                }
                if let Some(x) = cx.s.borrow_mut().node_extra.get_mut(&n) {
                    x.picked = None;
                }
            }
        },
        "textarea" => {
            let s = v.replace("\r\n", "\n").replace('\r', "\n");
            let len = sillar_webapi_core::domcore::utf16_len(&s);
            let mut st = cx.s.borrow_mut();
            let x = st.node_extra.entry(n).or_default();
            x.value = Some(s);
            x.dirty_value = true;
            x.sel_start = len;
            x.sel_end = len;
        }
        "select" => {
            let opts = select_options(&cx.doc(), n);
            let target = {
                let d = cx.doc();
                opts.iter().copied().find(|&o| option_value(&d, o) == v)
            };
            {
                let mut st = cx.s.borrow_mut();
                for &o in &opts {
                    st.node_extra.entry(o).or_default().selected = Some(false);
                }
            }
            if let Some(o) = target {
                select_option(cx, rt, o, true);
            }
        }
        "output" => domcore::string_replace_all(cx, rt, n, v)?,
        _ => {}
    }
    state_changed(cx, rt, n);
    Ok(())
}

pub use sillar_webapi_host::host::ControlState;

/// El integrador cambia el valor por una accion del usuario (ya validada).
/// Estado de un control tal como lo ven los scripts, para que el integrador lo pinte.
#[doc(hidden)] // interno de sillar-webapi
pub fn control_state(cx: &Cx, n: NodeId) -> Option<crate::ControlState> {
    let d = cx.doc();
    let name = local(&d, n);
    if !d.element(n).is_some_and(|e| e.namespace == sillar_dom::Namespace::Html) || !matches!(name.as_str(), "input" | "textarea" | "select") {
        return None;
    }
    let s = cx.s.borrow();
    let selected = if name == "select" { selected_options(&d, &s, n) } else { Vec::new() };
    let value = shown_value_in(&d, &s, n);
    drop(s);
    let selection =
        cx.s.borrow_mut().node_extra.get_mut(&n).and_then(|x| std::mem::take(&mut x.sel_script).then_some((x.sel_start, x.sel_end, x.sel_backward)));
    let s = cx.s.borrow();
    let flags = script_flags(&d, &s, n);
    let checked = name == "input" && checked_in(&d, &s, n);
    drop(s);
    let reset = take_value_set(cx, n);
    Some(crate::ControlState { value, checked, selected, selection, flags, reset, layer: None })
}

/// Si `:user-valid` o `:user-invalid` cuentan ya para `n`.
fn user_flag(d: &Document, s: &State, n: NodeId) -> u32 {
    let used = s.node_extra.get(&n).is_some_and(|x| x.user_validity) && will_validate(d, n);
    if used { StateFlags::USER_INTERACTED.0 } else { 0 }
}

/// Los estados de `n` que solo se saben aqui (ver [`ControlState::flags`]).
fn script_flags(d: &Document, s: &State, n: NodeId) -> u32 {
    let bad = bad_input(d, s, n);
    let Some(x) = s.node_extra.get(&n) else { return 0 };
    let mut f = user_flag(d, s, n);
    if x.indeterminate && html_is(d, n, "input") && input_type(d, n) == "checkbox" {
        f |= StateFlags::INDETERMINATE.0;
    }
    if (!x.custom_validity.is_empty() || bad) && will_validate(d, n) {
        f |= StateFlags::INVALID.0;
    }
    f
}

/// Si un script fijo el valor de `n` desde la ultima vez que se pregunto.
fn take_value_set(cx: &Cx, n: NodeId) -> bool {
    cx.s.borrow_mut().node_extra.get_mut(&n).is_some_and(|x| std::mem::take(&mut x.value_set))
}

/// Pasa al integrador el estado de los controles escritos desde la ultima consulta. Sin
/// prestamos ajenos a medias: si los hay, queda para la siguiente.
pub(crate) fn sync_controls(cx: &Cx) {
    if cx.s.try_borrow_mut().is_err() {
        return;
    }
    let pending = std::mem::take(&mut *cx.unsynced.borrow_mut());
    for n in pending {
        let reset = take_value_set(cx, n);
        let state = {
            let d = cx.doc();
            let Some(e) = d.element(n).filter(|e| e.namespace == sillar_dom::Namespace::Html) else { continue };
            let s = cx.s.borrow();
            match &*e.name.as_str() {
                name @ ("input" | "textarea" | "select" | "button") => ControlState {
                    value: if name == "button" { String::new() } else { shown_value_in(&d, &s, n) },
                    checked: name == "input" && checked_in(&d, &s, n),
                    selected: if name == "select" { selected_options(&d, &s, n) } else { Vec::new() },
                    // El cursor lo lleva la cola de cambios al acabar el script.
                    selection: None,
                    flags: script_flags(&d, &s, n),
                    reset,
                    layer: None,
                },
                // De uno personalizado de formulario solo se pinta si es valido.
                _ if d.is_form_associated(n) => ControlState {
                    value: String::new(),
                    checked: false,
                    selected: Vec::new(),
                    selection: None,
                    flags: state_flags(cx, &d, &s, n) & StateFlags::INVALID.0,
                    reset,
                    layer: None,
                },
                _ => continue,
            }
        };
        let d = cx.doc();
        cx.host.borrow_mut().control_synced(&d, n, &state);
    }
}

/// El usuario movio el cursor o la seleccion de un campo de texto: lo ven `selectionStart` y
/// compania, con sus eventos.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_selection_from_user(cx: &Cx, rt: &mut Runtime, n: NodeId, start: u32, end: u32, backward: bool) -> Res<()> {
    {
        let mut s = cx.s.borrow_mut();
        let x = s.node_extra.entry(n).or_default();
        let same = x.sel_set && (x.sel_start, x.sel_end, x.sel_backward) == (start, end, backward);
        (x.sel_start, x.sel_end, x.sel_backward, x.sel_set, x.sel_script) = (start, end, backward, true, false);
        if same {
            return Ok(());
        }
    }
    sillar_webapi_core::eventloop::queue_fire(cx, rt, Tgt::Node(n), "selectionchange", true, false)?;
    if start != end {
        sillar_webapi_core::eventloop::queue_fire(cx, rt, Tgt::Node(n), "select", true, false)?;
    }
    Ok(())
}

/// El navegador devuelve a un control lo que se dejo en el (vuelta atras o sesion restaurada):
/// el valor, la marca o las `<option>` elegidas. Como en Chrome, sin eventos.
#[doc(hidden)] // interno de sillar-webapi
pub fn restore_state(cx: &Cx, rt: &mut Runtime, n: NodeId, value: Option<&str>, checked: Option<bool>, selected: Option<&[NodeId]>) -> Res<()> {
    if let Some(v) = value {
        set_value(cx, rt, n, v)?;
    }
    if let Some(on) = checked {
        set_checked(cx, rt, n, on)?;
    }
    if let Some(picked) = selected {
        let options = select_options(&cx.doc(), n);
        {
            let mut s = cx.s.borrow_mut();
            for o in options {
                s.node_extra.entry(o).or_default().selected = Some(picked.contains(&o));
            }
        }
        state_changed(cx, rt, n);
    }
    Ok(())
}

#[doc(hidden)] // interno de sillar-webapi
pub fn set_value_from_user(cx: &Cx, rt: &mut Runtime, n: NodeId, v: &str) -> Res<()> {
    // Antes del primer cambio desde el ultimo `change`, lo que habia. Lo que un script ponga
    // despues no lo mueve (como Chrome).
    let first = commits(&cx.doc(), n) && cx.s.borrow().node_extra.get(&n).is_none_or(|x| x.before_edit.is_none());
    if first {
        let before = control_value(cx, &cx.doc(), n);
        cx.s.borrow_mut().node_extra.entry(n).or_default().before_edit = Some(before);
    }
    set_value(cx, rt, n, v)?;
    if let Some(x) = cx.s.borrow_mut().node_extra.get_mut(&n) {
        x.value_set = false;
    }
    Ok(())
}

/// El usuario eligio `picked` en un `<select>`: esas opciones y ninguna otra. Van por nodo: dos
/// pueden tener el mismo valor.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_selected_from_user(cx: &Cx, rt: &mut Runtime, select: NodeId, picked: &[NodeId]) {
    let picked: std::collections::HashSet<NodeId> = picked.iter().copied().collect();
    let changed: Vec<NodeId> = {
        let d = cx.doc();
        let mut s = cx.s.borrow_mut();
        let was: std::collections::HashSet<NodeId> = selected_options(&d, &s, select).into_iter().collect();
        let mut changed = Vec::new();
        for o in select_options(&d, select) {
            let on = picked.contains(&o);
            let e = s.node_extra.entry(o).or_default();
            e.selected = Some(on);
            e.dirty_selected |= on;
            if on != was.contains(&o) {
                changed.push(o);
            }
        }
        changed
    };
    if !changed.is_empty() {
        changed.iter().for_each(|&o| state_changed(cx, rt, o));
        state_changed(cx, rt, select);
    }
}

/// Un campo cuyo `change` llega al confirmar lo escrito, no con cada cambio.
fn commits(d: &Document, n: NodeId) -> bool {
    html_is(d, n, "textarea")
        || (html_is(d, n, "input") && matches!(input_type(d, n).as_str(), "text" | "search" | "url" | "tel" | "email" | "password" | "number"))
}

/// El usuario confirma lo escrito en `n` (deja el campo, pulsa Intro o lo rellena): `change` si
/// no es lo que habia antes de cambiarlo.
#[doc(hidden)] // interno de sillar-webapi
pub fn commit_value(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    let before = cx.s.borrow_mut().node_extra.get_mut(&n).and_then(|x| x.before_edit.take());
    // Como Chrome, haber escrito cuenta aunque se vuelva a lo que habia y no haya `change`.
    if before.is_some() {
        set_user_validity(cx, rt, n);
    }
    if before.is_some_and(|before| commits(&cx.doc(), n) && control_value(cx, &cx.doc(), n) != before) {
        events::fire(cx, rt, Tgt::Node(n), "change", true, false, true)?;
    }
    Ok(())
}

/// `search`, en un campo de busqueda: al pulsar Intro o al vaciarlo con Escape.
#[doc(hidden)] // interno de sillar-webapi
pub fn search(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    let searches = html_is(&cx.doc(), n, "input") && input_type(&cx.doc(), n) == "search";
    if searches {
        events::fire(cx, rt, Tgt::Node(n), "search", true, false, true)?;
    }
    Ok(())
}

/// El usuario dejo (o no) a medias un campo de fecha u hora.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_bad_input(cx: &Cx, rt: &mut Runtime, n: NodeId, bad: bool) {
    cx.s.borrow_mut().node_extra.entry(n).or_default().bad_input = bad;
    state_changed(cx, rt, n);
}

fn selection_mixin(c: Cls) -> Cls {
    fn applies(d: &Document, n: NodeId) -> bool {
        html_is(d, n, "textarea") || (html_is(d, n, "input") && matches!(input_type(d, n).as_str(), "text" | "search" | "url" | "tel" | "password"))
    }
    fn get_sel(cx: &Cx, rt: &mut Runtime, call: &CallInfo, which: u8) -> HostResult {
        let n = this_element(cx, rt, call)?;
        if !applies(&cx.doc(), n) {
            return Ok(Value::NULL);
        }
        let len = sillar_webapi_core::domcore::utf16_len(&control_value(cx, &cx.doc(), n));
        let s = cx.s.borrow();
        let x = s.node_extra.get(&n);
        let (a, b, back) = x.map_or((len, len, false), |x| {
            if x.dirty_value || x.sel_set || x.sel_start != 0 || x.sel_end != 0 {
                (x.sel_start.min(len), x.sel_end.min(len), x.sel_backward)
            } else {
                (len, len, false)
            }
        });
        drop(s);
        match which {
            0 => num(a as f64),
            1 => num(b as f64),
            _ => sv(rt, if back { "backward" } else { "forward" }),
        }
    }
    fn set_range(cx: &Cx, rt: &mut Runtime, n: NodeId, a: u32, b: u32, dir: Option<&str>) -> Res<()> {
        let len = sillar_webapi_core::domcore::utf16_len(&control_value(cx, &cx.doc(), n));
        let b = b.min(len);
        let a = a.min(b);
        {
            let mut s = cx.s.borrow_mut();
            let x = s.node_extra.entry(n).or_default();
            x.sel_start = a;
            x.sel_end = b;
            x.sel_backward = dir == Some("backward");
            (x.sel_set, x.sel_script) = (true, true);
        }
        state_changed(cx, rt, n);
        sillar_webapi_core::eventloop::queue_fire(cx, rt, Tgt::Node(n), "selectionchange", true, false)?;
        sillar_webapi_core::eventloop::queue_fire(cx, rt, Tgt::Node(n), "select", true, false)?;
        Ok(())
    }
    c.accessor(
        "selectionStart",
        |cx, rt, call| get_sel(cx, rt, call, 0),
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            if !applies(&cx.doc(), n) {
                return Err(dom_err(cx, rt, "InvalidStateError", "The input element's type does not support selection."));
            }
            let a = to_u32(cx, rt, call.arg(0))?;
            let b = cx.s.borrow().node_extra.get(&n).map_or(0, |x| x.sel_end).max(a);
            set_range(cx, rt, n, a, b, None)?;
            UNDEF
        },
    )
    .accessor(
        "selectionEnd",
        |cx, rt, call| get_sel(cx, rt, call, 1),
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            if !applies(&cx.doc(), n) {
                return Err(dom_err(cx, rt, "InvalidStateError", "The input element's type does not support selection."));
            }
            let b = to_u32(cx, rt, call.arg(0))?;
            let a = cx.s.borrow().node_extra.get(&n).map_or(0, |x| x.sel_start).min(b);
            set_range(cx, rt, n, a, b, None)?;
            UNDEF
        },
    )
    .accessor(
        "selectionDirection",
        |cx, rt, call| get_sel(cx, rt, call, 2),
        |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let dir = arg_str(cx, rt, call, 0)?;
            if applies(&cx.doc(), n) {
                cx.s.borrow_mut().node_extra.entry(n).or_default().sel_backward = dir == "backward";
            }
            UNDEF
        },
    )
    .method("select", 0, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        if applies(&cx.doc(), n) {
            // Como Chrome, `select()` da el foco al control (`execCommand('copy')` copia de ahi).
            sillar_webapi_core::focus::focus_node(cx, rt, n)?;
            let len = sillar_webapi_core::domcore::utf16_len(&control_value(cx, &cx.doc(), n));
            set_range(cx, rt, n, 0, len, None)?;
        }
        UNDEF
    })
    .method("setSelectionRange", 2, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        if !applies(&cx.doc(), n) {
            return Err(dom_err(cx, rt, "InvalidStateError", "The input element's type does not support selection."));
        }
        let a = to_u32(cx, rt, call.arg(0))?;
        let b = to_u32(cx, rt, call.arg(1))?;
        let dir = opt_str(cx, rt, call.arg(2))?;
        set_range(cx, rt, n, a, b, dir.as_deref())?;
        UNDEF
    })
    .method("setRangeText", 1, |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        if !applies(&cx.doc(), n) {
            return Err(dom_err(cx, rt, "InvalidStateError", "The input element's type does not support selection."));
        }
        let text = arg_str(cx, rt, call, 0)?;
        let v = control_value(cx, &cx.doc(), n);
        let units: Vec<u16> = v.encode_utf16().collect();
        let (mut a, mut b) = cx.s.borrow().node_extra.get(&n).map_or((0, 0), |x| (x.sel_start, x.sel_end));
        if call.args.len() >= 3 {
            a = to_u32(cx, rt, call.arg(1))?;
            b = to_u32(cx, rt, call.arg(2))?;
            if a > b {
                return Err(dom_err(cx, rt, "IndexSizeError", "The start offset is larger than the end offset."));
            }
        }
        let len = units.len() as u32;
        let (a, b) = (a.min(len), b.min(len));
        let mut out: Vec<u16> = units[..a as usize].to_vec();
        out.extend(text.encode_utf16());
        out.extend_from_slice(&units[b as usize..]);
        let new = String::from_utf16_lossy(&out);
        set_value(cx, rt, n, &new)?;
        let end = a + sillar_webapi_core::domcore::utf16_len(&text);
        let mode = opt_str(cx, rt, call.arg(3))?.unwrap_or_else(|| "preserve".into());
        let (s2, e2) = match mode.as_str() {
            "select" => (a, end),
            "start" => (a, a),
            "end" => (end, end),
            _ => (a, end),
        };
        let mut st = cx.s.borrow_mut();
        let x = st.node_extra.entry(n).or_default();
        x.sel_start = s2;
        x.sel_end = e2;
        (x.sel_set, x.sel_script) = (true, true);
        drop(st);
        state_changed(cx, rt, n);
        UNDEF
    })
}

fn value_as_number(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let n = this_control(cx, rt, call, &["input"])?;
    let t = input_type(&cx.doc(), n);
    let v = control_value(cx, &cx.doc(), n);
    num(numeric_value(&t, &v).unwrap_or(f64::NAN))
}
fn step(cx: &Cx, rt: &mut Runtime, call: &CallInfo, up: bool) -> HostResult {
    let n = this_control(cx, rt, call, &["input"])?;
    let t = input_type(&cx.doc(), n);
    let Some(kind) = Kind::of(&t) else {
        return Err(dom_err(cx, rt, "InvalidStateError", "This form element is not steppable."));
    };
    let limits = limits(&cx.doc(), n, kind);
    if limits.step.is_none() {
        return Err(dom_err(cx, rt, "InvalidStateError", "This form element does not have an allowed value step."));
    }
    let k = if call.arg(0).is_undefined() { 1 } else { to_i32(cx, rt, call.arg(0))? };
    let current = numeric_value(&t, &control_value(cx, &cx.doc(), n));
    if let Some(s) = limits.stepped(current, f64::from(k), up).and_then(|x| format_number(&t, x)) {
        set_value(cx, rt, n, &s)?;
    }
    UNDEF
}

/// Miembros propios de cada clase de control.
pub(crate) fn form_extras(name: &str, c: Cls) -> Cls {
    match name {
        "HTMLInputElement" => {
            let c = constraint_mixin(selection_mixin(c));
            c.accessor(
                "type",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let t = input_type(&cx.doc(), n);
                    sv(rt, &t)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::set_attribute(cx, rt, n, None, None, "type", &v)?;
                    UNDEF
                },
            )
            .accessor(
                "value",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let v = control_value(cx, &cx.doc(), n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let v = if call.arg(0).is_null() { String::new() } else { arg_str(cx, rt, call, 0)?.into() };
                    set_value(cx, rt, n, &v)?;
                    UNDEF
                },
            )
            .accessor(
                "checked",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    boolean(checked(cx, &cx.doc(), n))
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let v = to_bool(rt, call.arg(0));
                    set_checked(cx, rt, n, v)?;
                    UNDEF
                },
            )
            .accessor(
                "indeterminate",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    boolean(cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.indeterminate))
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let v = to_bool(rt, call.arg(0));
                    cx.s.borrow_mut().node_extra.entry(n).or_default().indeterminate = v;
                    state_changed(cx, rt, n);
                    UNDEF
                },
            )
            .accessor("valueAsNumber", value_as_number, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["input"])?;
                let x = to_num(cx, rt, call.arg(0))?;
                let t = input_type(&cx.doc(), n);
                if Kind::of(&t).is_none() {
                    return Err(dom_err(cx, rt, "InvalidStateError", "This input element does not support Number values."));
                }
                if x.is_infinite() {
                    return Err(cx.type_error(rt, "The value provided is infinite."));
                }
                let s = format_number(&t, x).unwrap_or_default();
                set_value(cx, rt, n, &s)?;
                UNDEF
            })
            .accessor(
                "valueAsDate",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let t = input_type(&cx.doc(), n);
                    if !matches!(t.as_str(), "date" | "time" | "month" | "week") {
                        return Ok(Value::NULL);
                    }
                    let v = control_value(cx, &cx.doc(), n);
                    // Un mes da el primero de sus dias.
                    let ms = if t == "month" {
                        sillar_formvalue::read_month(&v).map(|(y, m)| days_from_civil(i64::from(y), m, 1) as f64 * 86_400_000.0)
                    } else {
                        numeric_value(&t, &v)
                    };
                    match ms {
                        Some(ms) => {
                            let f = cx.misc(rt, "makeDate");
                            call_raw(cx, rt, f, &[Value::number(ms)])
                        }
                        None => Ok(Value::NULL),
                    }
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["input"])?;
                    let t = input_type(&cx.doc(), n);
                    if !matches!(t.as_str(), "date" | "time" | "month" | "week") {
                        return Err(dom_err(cx, rt, "InvalidStateError", "This input element does not support Date values."));
                    }
                    if call.arg(0).is_null() {
                        set_value(cx, rt, n, "")?;
                        return UNDEF;
                    }
                    let f = cx.misc(rt, "dateValue");
                    let ms = call_raw(cx, rt, f, &[call.arg(0)])?;
                    let Some(ms) = ms.as_number() else { return Err(cx.type_error(rt, "The provided value is not a Date.")) };
                    let x = if t == "month" && ms.is_finite() {
                        let (y, m, _) = civil_from_days((ms / 86_400_000.0).floor() as i64);
                        ((y - 1970) * 12 + i64::from(m) - 1) as f64
                    } else {
                        ms
                    };
                    let s = format_number(&t, x).unwrap_or_default();
                    set_value(cx, rt, n, &s)?;
                    UNDEF
                },
            )
            .method("stepUp", 0, |cx, rt, call| step(cx, rt, call, true))
            .method("stepDown", 0, |cx, rt, call| step(cx, rt, call, false))
            .getter("list", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["input"])?;
                let r = {
                    let d = cx.doc();
                    get_attr(&d, n, "list").and_then(|id| {
                        let root = domcore::root_of(&d, n);
                        d.descendants(root).find(|&x| d.element(x).is_some_and(|e| e.attr("id") == Some(id.as_str()))).filter(|&x| html_is(&d, x, "datalist"))
                    })
                };
                cx.wrap_opt(rt, r)
            })
            .accessor(
                "formAction",
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    form_action(cx, rt, n)
                },
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::set_attribute(cx, rt, n, None, None, "formaction", &v)?;
                    UNDEF
                },
            )
        }
        "HTMLButtonElement" => (areas().forms.button_members)(constraint_mixin(c)).accessor(
            "formAction",
            |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                form_action(cx, rt, n)
            },
            |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = arg_str(cx, rt, call, 0)?;
                domcore::set_attribute(cx, rt, n, None, None, "formaction", &v)?;
                UNDEF
            },
        ),
        "HTMLTextAreaElement" => constraint_mixin(selection_mixin(c))
            .getter("type", |_, rt, _| sv(rt, "textarea"))
            .accessor(
                "value",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["textarea"])?;
                    let v = control_value(cx, &cx.doc(), n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["textarea"])?;
                    let v = if call.arg(0).is_null() { String::new() } else { arg_str(cx, rt, call, 0)?.into() };
                    set_value(cx, rt, n, &v)?;
                    UNDEF
                },
            )
            .accessor(
                "defaultValue",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["textarea"])?;
                    let v = textarea_default(&cx.doc(), n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["textarea"])?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::string_replace_all(cx, rt, n, &v)?;
                    UNDEF
                },
            )
            .getter("textLength", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["textarea"])?;
                num(sillar_webapi_core::domcore::utf16_len(&control_value(cx, &cx.doc(), n)) as f64)
            }),
        "HTMLSelectElement" => constraint_mixin(c)
            .method("showPicker", 0, show_select_picker)
            .getter("type", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                sv(rt, if has_attr(&cx.doc(), n, "multiple") { "select-multiple" } else { "select-one" })
            })
            .getter("options", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                sillar_webapi_core::collections::cached_collection(cx, rt, n, "options", sillar_webapi_core::collections::CollKind::Options)
            })
            .getter("selectedOptions", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                sillar_webapi_core::collections::cached_collection(cx, rt, n, "selectedOptions", sillar_webapi_core::collections::CollKind::SelectedOptions)
            })
            .accessor(
                "length",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["select"])?;
                    let c = option_list(cx, rt, n)?;
                    num(sillar_webapi_core::collections::len_of(cx, rt, c) as f64)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["select"])?;
                    set_length(cx, rt, n, call.arg(0))
                },
            )
            .accessor(
                "selectedIndex",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["select"])?;
                    num(selected_index(cx, n) as f64)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["select"])?;
                    let i = to_i32(cx, rt, call.arg(0))?;
                    set_selected_index(cx, rt, n, i);
                    UNDEF
                },
            )
            .accessor(
                "value",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["select"])?;
                    let v = control_value(cx, &cx.doc(), n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["select"])?;
                    let v = arg_str(cx, rt, call, 0)?;
                    set_value(cx, rt, n, &v)?;
                    UNDEF
                },
            )
            .method("item", 1, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                let i = to_u32(cx, rt, call.arg(0))?;
                let o = select_options(&cx.doc(), n).get(i as usize).copied();
                cx.wrap_opt(rt, o)
            })
            .method("namedItem", 1, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                let name = arg_str(cx, rt, call, 0)?;
                let o = {
                    let d = cx.doc();
                    select_options(&d, n)
                        .into_iter()
                        .find(|&o| get_attr(&d, o, "id").as_deref() == Some(&*name) || get_attr(&d, o, "name").as_deref() == Some(&*name))
                };
                cx.wrap_opt(rt, o)
            })
            .method("add", 2, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                add_option(cx, rt, n, call)
            })
            .method("remove", 0, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["select"])?;
                if call.args.is_empty() {
                    domcore::remove(cx, rt, n, false)?;
                    return UNDEF;
                }
                let i = to_i32(cx, rt, call.arg(0))?;
                remove_index(cx, rt, n, i)
            })
            .indexed(
                |cx, rt, d, i| {
                    let Some(n) = node_of_data(cx, rt, d) else { return Ok(None) };
                    let c = option_list(cx, rt, n)?;
                    sillar_webapi_core::collections::item_of(cx, rt, c, i).map(|o| cx.wrap(rt, o)).transpose()
                },
                |cx, rt, d| node_of_data(cx, rt, d).and_then(|n| option_list(cx, rt, n).ok()).map_or(0, |c| sillar_webapi_core::collections::len_of(cx, rt, c)),
            )
            .indexed_setter(|cx, rt, d, i, v| match node_of_data(cx, rt, d) {
                Some(n) => set_option_at(cx, rt, n, i, v),
                None => Ok(false),
            }),
        "HTMLOptionElement" => c
            .getter("form", |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let f = form_owner(cx, &cx.doc(), n);
                cx.wrap_opt(rt, f)
            })
            .accessor(
                "selected",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    boolean(option_selected(cx, &cx.doc(), n))
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = to_bool(rt, call.arg(0));
                    select_option(cx, rt, n, v);
                    UNDEF
                },
            )
            .accessor(
                "value",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = option_value(&cx.doc(), n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::set_attribute(cx, rt, n, None, None, "value", &v)?;
                    UNDEF
                },
            )
            .accessor(
                "label",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = get_attr(&cx.doc(), n, "label").unwrap_or_else(|| option_text(&cx.doc(), n));
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::set_attribute(cx, rt, n, None, None, "label", &v)?;
                    UNDEF
                },
            )
            .accessor(
                "text",
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = option_text(&cx.doc(), n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_control(cx, rt, call, &["option"])?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::string_replace_all(cx, rt, n, &v)?;
                    UNDEF
                },
            )
            .getter("index", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["option"])?;
                let d = cx.doc();
                let i = option_select(&d, n).and_then(|s| select_options(&d, s).iter().position(|&o| o == n)).unwrap_or(0);
                num(i as f64)
            }),
        "HTMLFormElement" => c
            .named_properties_first()
            .getter("elements", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                sillar_webapi_core::collections::cached_collection(cx, rt, n, "elements", sillar_webapi_core::collections::CollKind::FormElements)
            })
            .getter("length", |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                let c = sillar_webapi_core::collections::cached_collection(cx, rt, n, "elements", sillar_webapi_core::collections::CollKind::FormElements)?;
                num(sillar_webapi_core::collections::len_of(cx, rt, c) as f64)
            })
            .accessor(
                "action",
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = get_attr(&cx.doc(), n, "action").filter(|s| !s.is_empty());
                    let out = match v {
                        Some(a) => sillar_webapi_core::page::resolve(cx, &a).map(|u| u.as_str().to_string()).unwrap_or(a),
                        None => sillar_webapi_core::page::doc_url(cx).as_str().to_string(),
                    };
                    sv(rt, &out)
                },
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = arg_str(cx, rt, call, 0)?;
                    domcore::set_attribute(cx, rt, n, None, None, "action", &v)?;
                    UNDEF
                },
            )
            .method("submit", 0, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                submit_form(cx, rt, n, None, true, false)?;
                UNDEF
            })
            .method("requestSubmit", 0, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                let sub = if call.arg(0).is_nullish() { None } else { cx.node_of(rt, call.arg(0)) };
                if let Some(s) = sub {
                    let ok = {
                        let d = cx.doc();
                        let is_submit = (html_is(&d, s, "button") && (areas().forms.button_type)(&d, s) == "submit")
                            || (html_is(&d, s, "input") && matches!(input_type(&d, s).as_str(), "submit" | "image"));
                        if !is_submit { None } else { Some(form_owner(cx, &d, s) == Some(n)) }
                    };
                    match ok {
                        None => return Err(cx.type_error(rt, "The specified element is not a submit button.")),
                        Some(false) => return Err(dom_err(cx, rt, "NotFoundError", "The specified element is not owned by this form element.")),
                        _ => {}
                    }
                } else if !call.arg(0).is_nullish() {
                    return Err(cx.type_error(rt, "The specified element is not a submit button."));
                }
                submit_form(cx, rt, n, sub, false, false)?;
                UNDEF
            })
            .method("reset", 0, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                reset_form(cx, rt, n)?;
                UNDEF
            })
            .method("checkValidity", 0, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                boolean(check_form(cx, rt, n, false)?)
            })
            .method("reportValidity", 0, |cx, rt, call| {
                let n = this_control(cx, rt, call, &["form"])?;
                boolean(check_form(cx, rt, n, true)?)
            })
            .indexed(
                |cx, rt, d, i| {
                    let Some(n) = node_of_data(cx, rt, d) else { return Ok(None) };
                    let c = element_list(cx, rt, n)?;
                    sillar_webapi_core::collections::item_of(cx, rt, c, i).map(|x| cx.wrap(rt, x)).transpose()
                },
                |cx, rt, d| {
                    node_of_data(cx, rt, d).and_then(|n| element_list(cx, rt, n).ok()).map_or(0, |c| sillar_webapi_core::collections::len_of(cx, rt, c))
                },
            )
            .named_getter(|cx, rt, d, name| match node_of_data(cx, rt, d) {
                Some(n) => sillar_webapi_core::collections::form_property(cx, rt, n, name),
                None => Ok(None),
            }),
        "HTMLFieldSetElement" => constraint_mixin(c).getter("type", |_, rt, _| sv(rt, "fieldset")).getter("elements", |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            sillar_webapi_core::collections::cached_collection(cx, rt, n, "elements", sillar_webapi_core::collections::CollKind::FieldsetElements)
        }),
        "HTMLOutputElement" => constraint_mixin(c)
            .getter("type", |_, rt, _| sv(rt, "output"))
            .accessor(
                "value",
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = cx.doc().text_content(n);
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = arg_str(cx, rt, call, 0)?;
                    if cx.s.borrow().node_extra.get(&n).and_then(|x| x.return_value.clone()).is_none() {
                        let cur = cx.doc().text_content(n);
                        cx.s.borrow_mut().node_extra.entry(n).or_default().return_value = Some(cur);
                    }
                    domcore::string_replace_all(cx, rt, n, &v)?;
                    UNDEF
                },
            )
            .accessor(
                "defaultValue",
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = cx.s.borrow().node_extra.get(&n).and_then(|x| x.return_value.clone());
                    let v = v.unwrap_or_else(|| cx.doc().text_content(n));
                    sv(rt, &v)
                },
                |cx, rt, call| {
                    let n = this_element(cx, rt, call)?;
                    let v = arg_str(cx, rt, call, 0)?;
                    let dirty = cx.s.borrow().node_extra.get(&n).and_then(|x| x.return_value.clone()).is_some();
                    if dirty {
                        cx.s.borrow_mut().node_extra.entry(n).or_default().return_value = Some(v.into());
                    } else {
                        domcore::string_replace_all(cx, rt, n, &v)?;
                    }
                    UNDEF
                },
            ),
        "HTMLObjectElement" => constraint_mixin(c).getter("contentDocument", |_, _, _| Ok(Value::NULL)),
        "HTMLLabelElement" => c
            .getter("control", |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let r = label_control(&cx.doc(), n);
                cx.wrap_opt(rt, r)
            })
            .getter("form", |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let r = form_owner(cx, &cx.doc(), n);
                cx.wrap_opt(rt, r)
            }),
        "HTMLLegendElement" => c.getter("form", |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let r = form_owner(cx, &cx.doc(), n);
            cx.wrap_opt(rt, r)
        }),
        "HTMLMeterElement" => meter_progress(c, true),
        "HTMLProgressElement" => meter_progress(c, false),
        "HTMLIFrameElement" | "HTMLFrameElement" => c
            .getter("contentDocument", |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                (sillar_webapi_core::areas::areas().content_document)(cx, rt, n)
            })
            .getter("contentWindow", |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                (sillar_webapi_core::areas::areas().content_window)(cx, rt, n)
            }),
        _ => c,
    }
}

/// `select.options` y `form.elements`, las colecciones guardadas en el nodo.
fn option_list(cx: &Cx, rt: &mut Runtime, sel: NodeId) -> Res<Value> {
    sillar_webapi_core::collections::cached_collection(cx, rt, sel, "options", sillar_webapi_core::collections::CollKind::Options)
}
fn element_list(cx: &Cx, rt: &mut Runtime, form: NodeId) -> Res<Value> {
    sillar_webapi_core::collections::cached_collection(cx, rt, form, "elements", sillar_webapi_core::collections::CollKind::FormElements)
}
fn form_action(cx: &Cx, rt: &mut Runtime, n: NodeId) -> HostResult {
    let v = get_attr(&cx.doc(), n, "formaction").filter(|s| !s.is_empty());
    let out = match v {
        Some(a) => sillar_webapi_core::page::resolve(cx, &a).map(|u| u.as_str().to_string()).unwrap_or(a),
        None => sillar_webapi_core::page::doc_url(cx).as_str().to_string(),
    };
    sv(rt, &out)
}
fn call_raw(cx: &Cx, rt: &mut Runtime, f: Value, args: &[Value]) -> HostResult {
    sillar_webapi_core::bind::call(cx, rt, f, Value::UNDEFINED, args)
}

fn meter_progress(c: Cls, meter: bool) -> Cls {
    fn attr_f(d: &Document, n: NodeId, a: &str) -> Option<f64> {
        get_attr(d, n, a).and_then(|s| parse_float(&s))
    }
    fn setter(a: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
        move |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let v = to_num(cx, rt, call.arg(0))?;
            if !v.is_finite() {
                return Err(cx.type_error(rt, "The provided double value is non-finite."));
            }
            let v = to_str(cx, rt, Value::number(v))?;
            domcore::set_attribute(cx, rt, n, None, None, a, &v)?;
            UNDEF
        }
    }
    let c = c.getter("labels", |cx, rt, call| {
        let n = this_element(cx, rt, call)?;
        sillar_webapi_core::collections::live_list(cx, rt, n, sillar_webapi_core::collections::CollKind::Labels)
    });
    if meter {
        let get = |which: u8| {
            move |cx: &Cx, rt: &mut Runtime, call: &CallInfo| {
                let n = this_element(cx, rt, call)?;
                let d = cx.doc();
                let min = attr_f(&d, n, "min").unwrap_or(0.0);
                let max = attr_f(&d, n, "max").unwrap_or(1.0).max(min);
                let value = attr_f(&d, n, "value").unwrap_or(0.0).clamp(min, max);
                let low = attr_f(&d, n, "low").unwrap_or(min).clamp(min, max);
                let high = attr_f(&d, n, "high").unwrap_or(max).clamp(low, max);
                let optimum = attr_f(&d, n, "optimum").unwrap_or((min + max) / 2.0).clamp(min, max);
                num(match which {
                    0 => value,
                    1 => min,
                    2 => max,
                    3 => low,
                    4 => high,
                    _ => optimum,
                })
            }
        };
        c.accessor("value", get(0), setter("value"))
            .accessor("min", get(1), setter("min"))
            .accessor("max", get(2), setter("max"))
            .accessor("low", get(3), setter("low"))
            .accessor("high", get(4), setter("high"))
            .accessor("optimum", get(5), setter("optimum"))
    } else {
        c.accessor(
            "value",
            |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let d = cx.doc();
                let max = attr_f(&d, n, "max").filter(|m| *m > 0.0).unwrap_or(1.0);
                num(attr_f(&d, n, "value").filter(|v| *v >= 0.0).unwrap_or(0.0).min(max))
            },
            setter("value"),
        )
        .accessor(
            "max",
            |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                num(attr_f(&cx.doc(), n, "max").filter(|m| *m > 0.0).unwrap_or(1.0))
            },
            |cx, rt, call| {
                let n = this_element(cx, rt, call)?;
                let v = to_num(cx, rt, call.arg(0))?;
                if !v.is_finite() {
                    return Err(cx.type_error(rt, "The provided double value is non-finite."));
                }
                if v > 0.0 {
                    let v = to_str(cx, rt, Value::number(v))?;
                    domcore::set_attribute(cx, rt, n, None, None, "max", &v)?;
                }
                UNDEF
            },
        )
        .getter("position", |cx, rt, call| {
            let n = this_element(cx, rt, call)?;
            let d = cx.doc();
            if !has_attr(&d, n, "value") {
                return num(-1.0);
            }
            let max = attr_f(&d, n, "max").filter(|m| *m > 0.0).unwrap_or(1.0);
            let v = attr_f(&d, n, "value").filter(|v| *v >= 0.0).unwrap_or(0.0).min(max);
            num(v / max)
        })
    }
}

/// `new Option(text, value, defaultSelected, selected)`.
fn option_ctor(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let text = opt_str(cx, rt, call.arg(0))?.unwrap_or_default();
    let value = opt_str(cx, rt, call.arg(1))?;
    let o = domcore::create_element(cx, rt, Namespace::Html, "option")?;
    if !text.is_empty() {
        let t = cx.doc_mut().create_text(text);
        domcore::append(cx, rt, t, o)?;
    }
    if let Some(v) = value {
        domcore::set_attribute(cx, rt, o, None, None, "value", &v)?;
    }
    if to_bool(rt, call.arg(2)) {
        domcore::set_attribute(cx, rt, o, None, None, "selected", "")?;
    }
    if to_bool(rt, call.arg(3)) {
        cx.s.borrow_mut().node_extra.entry(o).or_default().selected = Some(true);
    }
    cx.s.borrow_mut().pending_free.push(o);
    cx.wrap(rt, o)
}

/// `Image`, `Option` y `Audio`: constructores cuyo prototipo es el de la interfaz.
pub(crate) fn install_named_constructors(cx: &std::rc::Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let c1 = cx.clone();
    let img = rt.new_function("", 2, move |rt, call| {
        let n = domcore::create_element(&c1, rt, Namespace::Html, "img")?;
        for (i, a) in ["width", "height"].iter().enumerate() {
            if !call.arg(i).is_undefined() {
                let v = to_u32(&c1, rt, call.arg(i))?;
                domcore::set_attribute(&c1, rt, n, None, None, a, &v.to_string())?;
            }
        }
        c1.s.borrow_mut().pending_free.push(n);
        c1.wrap(rt, n)
    });
    let c2 = cx.clone();
    let opt = rt.new_function("", 4, move |rt, call| option_ctor(&c2, rt, call));
    let c3 = cx.clone();
    let audio = rt.new_function("", 1, move |rt, call| (sillar_webapi_core::areas::areas().media_audio_ctor)(&c3, rt, call));
    let f = rt.eval_internal(
        "(function (mkImage, mkOption, mkAudio) { 'use strict'; const apply = Reflect.apply, TE = TypeError;\
          const d = (name, mk, proto, len) => { const C = { [name]: function () { if (new.target === undefined) throw new TE(\"Failed to construct '\" + name + \"': Please use the 'new' operator.\"); return apply(mk, undefined, arguments); } }[name];\
            Object.defineProperty(C, 'prototype', { value: proto, writable: false }); Object.defineProperty(C, 'length', { value: len });\
            Object.defineProperty(globalThis, name, { value: C, writable: true, configurable: true }); };\
          d('Image', mkImage, HTMLImageElement.prototype, 0); d('Option', mkOption, HTMLOptionElement.prototype, 0);\
          d('Audio', mkAudio, HTMLAudioElement.prototype, 0); })",
        "sillar:ctors",
    )
    .map_err(|e| cx.jerr(e))?;
    rt.call_raw(f, Value::UNDEFINED, &[img, opt, audio])?;
    Ok(())
}
pub(crate) fn register(cx: &std::rc::Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    fn flag(which: u8) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
        move |cx, rt, call| {
            let Some(d) = cx.obj_data(rt, call.this) else { return Err(cx.type_error(rt, "Illegal invocation")) };
            let n = match cx.s.borrow().objs.get(d) {
                Some(ObjData::Validity(n)) => *n,
                _ => return Err(cx.type_error(rt, "Illegal invocation")),
            };
            let v = validity_of(cx, rt, n)?;
            boolean(match which {
                0 => v.value_missing,
                1 => v.type_mismatch,
                2 => v.pattern_mismatch,
                3 => v.too_long,
                4 => v.too_short,
                5 => v.range_underflow,
                6 => v.range_overflow,
                7 => v.step_mismatch,
                8 => v.bad_input,
                9 => v.custom_error,
                _ => v.valid(),
            })
        }
    }
    let mut c = Cls::new(cx, "ValidityState");
    for (i, n) in [
        "valueMissing",
        "typeMismatch",
        "patternMismatch",
        "tooLong",
        "tooShort",
        "rangeUnderflow",
        "rangeOverflow",
        "stepMismatch",
        "badInput",
        "customError",
        "valid",
    ]
    .iter()
    .enumerate()
    {
        c = c.getter(n, flag(i as u8));
    }
    c.obj(rt, reg);
    // `Image` y `Option` como constructores con nombre.
    Ok(())
}
