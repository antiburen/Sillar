//! Consultas puras de formularios (propietario de un control, `select` y `option`, etiquetas,
//! deshabilitado, filas de una tabla) y el cuerpo `multipart`. El comportamiento (valores,
//! validez, envio, activacion) esta en `sillar-webapi-forms`, al que el nucleo llama por `areas`.

use crate::cx::{Cx, State};
use crate::data::BlobData;
use crate::domcore::{self, get_attr, has_attr};
use crate::elements::parse_int;
use sillar_dom::{Document, Namespace, NodeId};
use sillar_html::encoding::Encoding;
use sillar_js::Runtime;
use sillar_webapi_host::files::{BlobBytes, Piece};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub fn html_is(d: &Document, n: NodeId, name: &str) -> bool {
    d.element(n).is_some_and(|e| e.is_html(name))
}
pub fn local(d: &Document, n: NodeId) -> String {
    d.element(n).filter(|e| e.namespace == Namespace::Html).map(|e| String::from(&*e.name.as_str())).unwrap_or_default()
}

/// Como [`local`] sin copiar el nombre: lo que cada `click` pregunta por cada antepasado.
pub fn tag(d: &Document, n: NodeId) -> Option<Rc<str>> {
    d.element(n).filter(|e| e.namespace == Namespace::Html).map(|e| e.name.as_str())
}

pub fn is_listed(d: &Document, n: NodeId) -> bool {
    matches!(local(d, n).as_str(), "button" | "fieldset" | "input" | "object" | "output" | "select" | "textarea") || d.is_form_associated(n)
}
/// [`is_listed`] para `form.elements` y `fieldset.elements`: uno personalizado de formulario no
/// esta hasta que su mejora acaba.
pub(crate) fn is_collected(d: &Document, n: NodeId) -> bool {
    is_listed(d, n) && (!d.is_form_associated(n) || d.custom_state(n) == sillar_dom::CustomState::Custom)
}
pub fn is_labelable(d: &Document, n: NodeId) -> bool {
    match local(d, n).as_str() {
        "button" | "meter" | "output" | "progress" | "select" | "textarea" => true,
        "input" => input_type(d, n) != "hidden",
        _ => d.is_form_associated(n),
    }
}

/// Formulario propietario de un control.
pub fn form_owner(_cx: &Cx, d: &Document, n: NodeId) -> Option<NodeId> {
    let e = d.element(n)?;
    if !(is_listed(d, n) || e.is_html("img") || e.is_html("label") || e.is_html("legend") || e.is_html("option")) {
        return None;
    }
    if e.is_html("option") {
        let sel = d.ancestors(n).find(|&a| html_is(d, a, "select") || html_is(d, a, "datalist"))?;
        return form_owner(_cx, d, sel);
    }
    if e.is_html("legend") {
        let p = d.get(n)?.parent().filter(|&p| html_is(d, p, "fieldset"))?;
        return form_owner(_cx, d, p);
    }
    if e.is_html("label") {
        let c = label_control(d, n)?;
        return form_owner(_cx, d, c);
    }
    // El atributo `form` solo vale en lo conectado; suelto, manda el antepasado.
    if is_listed(d, n)
        && let Some(id) = e.attr("form")
        && d.is_connected(n)
    {
        if id.is_empty() {
            return None;
        }
        let root = domcore::root_of(d, n);
        // Por el indice de `id`: recorrer el arbol por cada control seria cuadratico.
        let named = |&x: &NodeId| d.element(x).is_some_and(|y| y.attr("id") == Some(id));
        return Some(root).filter(named).or_else(|| d.element_by_id_in(root, id)).filter(|&f| html_is(d, f, "form"));
    }
    if let Some(f) = d.ancestors(n).find(|&a| html_is(d, a, "form")) {
        return Some(f);
    }
    d.parser_form_owner(n).filter(|&f| domcore::root_of(d, f) == domcore::root_of(d, n))
}

/// `alpha` o `colorspace` cambiaron en el campo de color `n`: un valor puesto por un script o por
/// el usuario se vuelve a escribir; si nadie lo toco, sale otra vez del atributo `value`.
pub(crate) fn color_rewritten(cx: &Cx, n: NodeId) {
    let (alpha, colorspace) = {
        let d = cx.doc();
        if input_type(&d, n) != "color" {
            return;
        }
        (has_attr(&d, n, "alpha"), get_attr(&d, n, "colorspace"))
    };
    if let Some(x) = cx.s.borrow_mut().node_extra.get_mut(&n) {
        x.value = x.value.take().filter(|_| x.dirty_value).map(|v| sillar_css::Color::well(&v, alpha, colorspace.as_deref()));
    }
    cx.with_host(|h, d| h.attribute_changed(d, n, "", None));
}

pub fn input_type(d: &Document, n: NodeId) -> String {
    let t = get_attr(d, n, "type").unwrap_or_default().to_ascii_lowercase();
    const KNOWN: &[&str] = &[
        "hidden",
        "text",
        "search",
        "tel",
        "url",
        "email",
        "password",
        "date",
        "month",
        "week",
        "time",
        "datetime-local",
        "number",
        "range",
        "color",
        "checkbox",
        "radio",
        "file",
        "submit",
        "image",
        "reset",
        "button",
    ];
    if KNOWN.contains(&t.as_str()) { t } else { "text".into() }
}

pub fn checked(cx: &Cx, d: &Document, n: NodeId) -> bool {
    let s = cx.s.borrow();
    checked_in(d, &s, n)
}
pub fn checked_in(d: &Document, s: &State, n: NodeId) -> bool {
    match s.node_extra.get(&n).and_then(|x| x.checked) {
        Some(c) => c,
        None => has_attr(d, n, "checked"),
    }
}

pub fn state_changed(cx: &Cx, _rt: &mut Runtime, n: NodeId) {
    // El estilo depende de :checked y compania: se avisa como cambio de atributo vacio.
    // Sin `with_host`, que pondria al dia lo pendiente: escribir solo lo apunta.
    cx.host.borrow_mut().attribute_changed(&cx.doc(), n, "", None);
    cx.doc().note_state_change();
    cx.unsynced.borrow_mut().insert(n);
}

/// El usuario confirmo un cambio en `n` o intento enviar su formulario: desde ahora cuentan
/// `:user-valid` y `:user-invalid`, hasta que se restablezca.
#[doc(hidden)] // interno de sillar-webapi
pub fn set_user_validity(cx: &Cx, rt: &mut Runtime, n: NodeId) {
    if !matches!(local(&cx.doc(), n).as_str(), "input" | "textarea" | "select") {
        return;
    }
    let was = std::mem::replace(&mut cx.s.borrow_mut().node_extra.entry(n).or_default().user_validity, true);
    if !was {
        state_changed(cx, rt, n);
    }
}

/// Por que un control no es valido (`ValidityState`).
#[derive(Default, Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Validity {
    pub value_missing: bool,
    pub type_mismatch: bool,
    pub pattern_mismatch: bool,
    pub too_long: bool,
    pub too_short: bool,
    pub range_underflow: bool,
    pub range_overflow: bool,
    pub step_mismatch: bool,
    pub bad_input: bool,
    pub custom_error: bool,
}
impl Validity {
    /// Lo que un elemento personalizado puso con `setValidity`, se valide o no.
    pub fn of_bits(bits: u16) -> Self {
        let b = |i: u16| bits & (1 << i) != 0;
        Self {
            value_missing: b(0),
            type_mismatch: b(1),
            pattern_mismatch: b(2),
            too_long: b(3),
            too_short: b(4),
            range_underflow: b(5),
            range_overflow: b(6),
            step_mismatch: b(7),
            bad_input: b(8),
            custom_error: b(9),
        }
    }
    pub fn valid(&self) -> bool {
        !(self.value_missing
            || self.type_mismatch
            || self.pattern_mismatch
            || self.too_long
            || self.too_short
            || self.range_underflow
            || self.range_overflow
            || self.step_mismatch
            || self.bad_input
            || self.custom_error)
    }
}

/// Lo ya averiguado de la validez durante una consulta de selectores, para no repetirlo.
#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct ValiditySeen {
    /// Si cada control mirado no es valido.
    pub controls: HashMap<NodeId, bool>,
    /// Por arbol: de cada grupo de radios (formulario y nombre), si alguno es obligatorio y si
    /// alguno esta marcado.
    pub radios: HashMap<NodeId, HashMap<(Option<NodeId>, String), (bool, bool)>>,
    /// Por arbol: los `form` y `fieldset` con algun control no valido.
    pub groups: HashMap<NodeId, HashSet<NodeId>>,
    /// Lo que dio cada `pattern` con cada valor, con `multiple` o sin el.
    pub patterns: HashMap<(String, String, bool), bool>,
}

// ---- select y option ----

/// Tras entrar o salir `node` de `parent`, o cambiar su atributo `selected`: si es una opcion (o
/// un grupo) de un `<select>`, la eleccion de este pudo cambiar y quien la pinta debe saberlo.
pub fn options_changed(cx: &Cx, rt: &mut Runtime, parent: NodeId, node: NodeId) {
    let select = {
        let d = cx.doc();
        let option = html_is(&d, node, "option") || html_is(&d, node, "optgroup");
        match option {
            true if html_is(&d, parent, "select") => Some(parent),
            true if html_is(&d, parent, "optgroup") => d.get(parent).and_then(|x| x.parent()).filter(|&g| html_is(&d, g, "select")),
            _ => None,
        }
    };
    if let Some(select) = select {
        state_changed(cx, rt, select);
    }
}

pub fn select_options(d: &Document, sel: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    for c in d.children(sel) {
        if html_is(d, c, "option") {
            out.push(c);
        } else if html_is(d, c, "optgroup") {
            out.extend(d.children(c).filter(|&o| html_is(d, o, "option")));
        }
    }
    out
}
pub fn option_select(d: &Document, o: NodeId) -> Option<NodeId> {
    let p = d.get(o)?.parent()?;
    if html_is(d, p, "select") {
        return Some(p);
    }
    if html_is(d, p, "optgroup") {
        return d.get(p)?.parent().filter(|&g| html_is(d, g, "select"));
    }
    None
}
pub fn display_size(d: &Document, sel: NodeId) -> u32 {
    get_attr(d, sel, "size").and_then(|s| parse_int(&s)).filter(|&v| v > 0).map_or(if has_attr(d, sel, "multiple") { 4 } else { 1 }, |v| v as u32)
}
pub fn explicit_selected(d: &Document, s: &State, o: NodeId) -> bool {
    match s.node_extra.get(&o).and_then(|x| x.selected) {
        Some(v) => v,
        None => has_attr(d, o, "selected"),
    }
}
pub fn option_disabled(d: &Document, o: NodeId) -> bool {
    has_attr(d, o, "disabled") || d.get(o).and_then(|x| x.parent()).is_some_and(|p| html_is(d, p, "optgroup") && has_attr(d, p, "disabled"))
}
pub fn option_selected_in(d: &Document, s: &State, o: NodeId) -> bool {
    let Some(sel) = option_select(d, o) else { return explicit_selected(d, s, o) };
    if has_attr(d, sel, "multiple") {
        return explicit_selected(d, s, o);
    }
    let opts = select_options(d, sel);
    // Una sola seleccionada: la ultima marcada, o la primera no deshabilitada.
    let chosen = opts
        .iter()
        .rev()
        .find(|&&x| explicit_selected(d, s, x))
        .copied()
        .or_else(|| if display_size(d, sel) == 1 { opts.iter().find(|&&x| !option_disabled(d, x)).copied() } else { None });
    chosen == Some(o)
}
pub fn option_selected(cx: &Cx, d: &Document, o: NodeId) -> bool {
    let s = cx.s.borrow();
    option_selected_in(d, &s, o)
}
// ---- tablas ----

pub fn table_rows(d: &Document, t: NodeId) -> Vec<NodeId> {
    let mut head = Vec::new();
    let mut mid = Vec::new();
    let mut foot = Vec::new();
    let rows = |s: NodeId| -> Vec<NodeId> { d.children(s).filter(|&r| html_is(d, r, "tr")).collect() };
    if !html_is(d, t, "table") {
        return rows(t);
    }
    for c in d.children(t) {
        match local(d, c).as_str() {
            "thead" => head.extend(rows(c)),
            "tfoot" => foot.extend(rows(c)),
            "tbody" => mid.extend(rows(c)),
            "tr" => mid.push(c),
            _ => {}
        }
    }
    head.extend(mid);
    head.extend(foot);
    head
}

// ---- etiquetas ----

pub fn label_control(d: &Document, l: NodeId) -> Option<NodeId> {
    match get_attr(d, l, "for") {
        Some(id) => {
            let root = domcore::root_of(d, l);
            std::iter::once(root)
                .chain(d.descendants(root))
                .find(|&x| d.element(x).is_some_and(|e| e.attr("id") == Some(id.as_str())))
                .filter(|&x| is_labelable(d, x))
        }
        None => d.descendants(l).find(|&x| is_labelable(d, x)),
    }
}
pub fn labels_of(_cx: &Cx, d: &Document, ctrl: NodeId) -> Vec<NodeId> {
    if !is_labelable(d, ctrl) {
        return Vec::new();
    }
    let root = domcore::root_of(d, ctrl);
    d.descendants(root).filter(|&l| html_is(d, l, "label") && label_control(d, l) == Some(ctrl)).collect()
}

// ---- deshabilitado y validez ----

#[doc(hidden)] // interno de sillar-webapi
pub fn is_disabled(d: &Document, n: NodeId) -> bool {
    let tag = tag(d, n);
    let name = tag.as_deref().unwrap_or_default();
    let face = d.is_form_associated(n);
    if (face || matches!(name, "button" | "input" | "select" | "textarea" | "fieldset" | "optgroup")) && has_attr(d, n, "disabled") {
        return true;
    }
    if name == "option" {
        return option_disabled(d, n);
    }
    if !(face || matches!(name, "button" | "input" | "select" | "textarea" | "fieldset")) {
        return false;
    }
    // Un fieldset deshabilitado deshabilita lo que contiene, salvo su primera leyenda.
    let mut child = n;
    for a in d.ancestors(n) {
        if html_is(d, a, "fieldset") && has_attr(d, a, "disabled") {
            let first_legend = d.children(a).find(|&c| html_is(d, c, "legend"));
            if first_legend != Some(child) {
                return true;
            }
        }
        child = a;
    }
    false
}

/// Un control desactivado, donde se quedan los sucesos de raton.
pub(crate) fn stops_mouse(d: &Document, n: NodeId) -> bool {
    matches!(tag(d, n).as_deref(), Some("button" | "input" | "select" | "textarea")) && is_disabled(d, n)
}

// ---- envio ----

/// Valor de una entrada del conjunto de datos de un formulario.
#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub enum Entry {
    Str(String),
    /// Un `Blob` o `File`, con el nombre con el que se envia.
    File(BlobData),
}

/// Lo que va de una entrada donde solo cabe texto (`urlencoded`, `text/plain`): de un archivo, su
/// nombre.
pub fn entry_str(e: &Entry) -> &str {
    match e {
        Entry::Str(s) => s,
        Entry::File(b) => b.file.as_ref().map_or("", |f| f.0.as_str()),
    }
}

/// Cuerpo `multipart/form-data`, con nombres, nombres de archivo y valores en `enc` (`&#NNNN;` lo
/// que no cabe) y los bytes de cada archivo tal cual. `None` si pasaria de lo que puede ocupar un
/// `Blob`: la lista puede repetir uno grande tantas veces como se quiera.
#[doc(hidden)] // interno de sillar-webapi
pub fn multipart(entries: &[(String, Entry)], boundary: &str, enc: Encoding) -> Option<BlobBytes> {
    let crlf = |s: &str| s.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "\r\n");
    let esc = |s: &str| s.replace('\n', "%0A").replace('\r', "%0D").replace('"', "%22");
    // Los archivos elegidos quedan como rangos; `held` cuenta lo que ya esta en memoria.
    let (mut pieces, mut out, mut held) = (Vec::new(), Vec::new(), 0usize);
    for (k, v) in entries {
        out.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        out.extend_from_slice(b"Content-Disposition: form-data; name=\"");
        out.extend_from_slice(&sillar_html::encoding::encode(enc, &esc(&crlf(k))));
        match v {
            Entry::Str(s) => {
                out.extend_from_slice(b"\"\r\n\r\n");
                out.extend_from_slice(&sillar_html::encoding::encode(enc, &crlf(s)));
            }
            Entry::File(b) => {
                out.extend_from_slice(b"\"; filename=\"");
                // De una carpeta elegida, con su ruta dentro de ella, como Chrome.
                out.extend_from_slice(&sillar_html::encoding::encode(enc, &esc(b.path.as_deref().unwrap_or(entry_str(v)))));
                let ty = if b.ty.is_empty() || b.ty.contains(['\r', '\n']) { "application/octet-stream" } else { &b.ty };
                out.extend_from_slice(format!("\"\r\nContent-Type: {ty}\r\n\r\n").as_bytes());
                for piece in b.bytes.pieces() {
                    match piece {
                        Piece::Mem(m) if held + out.len() + m.len() <= crate::limits::MAX_BLOB_BYTES => out.extend_from_slice(&m),
                        Piece::Mem(_) => return None,
                        file => {
                            held += out.len();
                            pieces.push(Piece::Mem(std::mem::take(&mut out).into()));
                            pieces.push(file);
                        }
                    }
                }
            }
        }
        out.extend_from_slice(b"\r\n");
        if held + out.len() > crate::limits::MAX_BLOB_BYTES {
            return None;
        }
    }
    out.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    if pieces.is_empty() {
        return Some(out.into());
    }
    pieces.push(Piece::Mem(out.into()));
    Some(BlobBytes::from_pieces(pieces))
}

/// Partes y bytes de cabeceras de cada una que admite [`parse_multipart`]; la frontera, como mucho
/// de este largo (RFC 2046 dice 70).
const MAX_PARTS: usize = 1 << 16;
const MAX_PART_HEADERS: usize = 1 << 14;
const MAX_BOUNDARY: usize = 200;

/// Las entradas de un cuerpo `multipart/form-data` (RFC 7578; lo inverso de [`multipart`]): `None`
/// si no lo es. Un archivo sin `Content-Type` es `text/plain` y su fecha, `now`.
#[doc(hidden)] // interno de sillar-webapi
pub fn parse_multipart(body: &[u8], boundary: &str, now: f64) -> Option<Vec<(String, Entry)>> {
    if boundary.is_empty() || boundary.len() > MAX_BOUNDARY {
        return None;
    }
    let find = |from: usize, what: &[u8]| body.get(from..)?.windows(what.len()).position(|w| w == what).map(|i| from + i);
    let close = format!("\r\n--{boundary}").into_bytes();
    // Lo que haya antes de la primera frontera no cuenta.
    let mut at = match body.starts_with(&close[2..]) {
        true => close.len() - 2,
        false => find(0, &close)? + close.len(),
    };
    let mut out = Vec::new();
    let padding = |b: &[u8]| b.iter().take_while(|&&b| b == b' ' || b == b'\t').count();
    while !body.get(at..)?.starts_with(b"--") {
        at += padding(&body[at..]);
        if !body[at..].starts_with(b"\r\n") || out.len() >= MAX_PARTS {
            return None;
        }
        // Se busca desde ese salto: una parte sin cabeceras lo tiene ya en el par final.
        let head_end = body[at..body.len().min(at + MAX_PART_HEADERS)].windows(4).position(|w| w == b"\r\n\r\n")? + at;
        let head = String::from_utf8_lossy(body.get(at + 2..head_end.max(at + 2))?);
        let (mut disposition, mut ty) = (None, None);
        for (name, value) in head.split("\r\n").filter_map(|l| l.split_once(':')) {
            match name.to_ascii_lowercase().as_str() {
                "content-disposition" => disposition = Some(form_data_disposition(value)?),
                "content-type" => ty = Some(value.trim().to_string()),
                _ => {}
            }
        }
        let (name, filename) = disposition?;
        let start = head_end + 4;
        let end = find(start, &close)?;
        let content = &body[start..end];
        out.push((
            name,
            match filename {
                None => Entry::Str(String::from_utf8_lossy(content).into_owned()),
                Some(file) => {
                    let ty = ty.map_or_else(
                        || "text/plain".into(),
                        |t| if t.bytes().all(|b| (0x20..0x7f).contains(&b)) { t.to_ascii_lowercase() } else { String::new() },
                    );
                    Entry::File(BlobData { bytes: content.to_vec().into(), ty, file: Some((file, now)), path: None })
                }
            },
        ));
        at = end + close.len();
    }
    // Tras la frontera final, nada o un salto de linea y lo que sea.
    let tail = &body[at + 2..];
    let tail = &tail[padding(tail)..];
    (tail.is_empty() || tail.starts_with(b"\r\n")).then_some(out)
}

/// El `name` y el `filename` de un `Content-Disposition: form-data`, deshechos los tres escapes que
/// pone quien lo escribe.
fn form_data_disposition(value: &str) -> Option<(String, Option<String>)> {
    let mut rest = value.trim().strip_prefix("form-data")?;
    let (mut name, mut filename) = (None, None);
    while let Some(next) = rest.trim_start().strip_prefix(';') {
        let (key, after) = next.split_once('=')?;
        let (raw, tail) = match after.trim_start().strip_prefix('"') {
            Some(quoted) => quoted.split_once('"')?,
            None => after.split_at(after.find(';').unwrap_or(after.len())),
        };
        let text = raw.replace("%0A", "\n").replace("%0D", "\r").replace("%22", "\"");
        match key.trim().to_ascii_lowercase().as_str() {
            "name" => name = Some(text),
            "filename" => filename = Some(text),
            _ => {}
        }
        rest = tail;
    }
    Some((name?, filename))
}

// ---- img ----

/// Un `<img>`, o un `<image>` de SVG, declara alguna imagen.
pub fn image_source(d: &sillar_dom::Document, n: NodeId) -> bool {
    if let Some(e) = d.element(n).filter(|e| e.namespace == sillar_dom::Namespace::Svg) {
        return e.attributes.iter().any(|a| a.name == *"href" && !a.value.is_empty());
    }
    get_attr(d, n, "src").is_some_and(|s| !s.is_empty()) || has_attr(d, n, "srcset")
}

pub fn node_of_data(cx: &Cx, _rt: &Runtime, d: u64) -> Option<NodeId> {
    let (tag, _, idx) = crate::cx::unpack(d);
    if tag != crate::cx::TAG_NODE {
        return None;
    }
    let s = cx.s.borrow();
    let w = s.wraps.get(idx as usize)?;
    if w.data == d { w.node } else { None }
}
