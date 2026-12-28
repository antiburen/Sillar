//! Datos: `Blob`, `File`, `FileReader`, `FormData`, `URL`, `URLSearchParams`,
//! `TextEncoder`, `TextDecoder`, los flujos que alimenta el anfitrion, `localStorage` y
//! `sessionStorage`.

use crate::bind::*;
use crate::cx::{Cx, Res};
use crate::exc::dom_err;
use crate::host::{StorageError, StorageKind};
use crate::obj::ObjData;
use sillar_js::{HostResult, Runtime, Value};
use sillar_url::{Url, UrlSearchParams};
use sillar_webapi_host::files::BlobBytes;
use std::sync::Arc;

// ---- Blob y File ----

#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub struct BlobData {
    pub bytes: BlobBytes,
    pub ty: String,
    /// `Some` para `File`: (nombre, ultima modificacion).
    pub file: Option<(String, f64)>,
    /// `webkitRelativePath`: solo en lo elegido con `webkitdirectory`.
    pub path: Option<Arc<str>>,
}

impl BlobData {
    /// Lo que envia un campo de archivo sin nada elegido.
    pub fn no_file() -> BlobData {
        BlobData { bytes: BlobBytes::default(), ty: "application/octet-stream".into(), file: Some((String::new(), 0.0)), path: None }
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn blob_of(cx: &Cx, rt: &Runtime, v: Value) -> Option<BlobData> {
    let cx = &*crate::blank::holder(cx, rt, v);
    let d = cx.obj_data(rt, v)?;
    match cx.s.borrow().objs.get(d) {
        Some(ObjData::Blob(b)) => Some((**b).clone()),
        _ => None,
    }
}
#[doc(hidden)] // interno de sillar-webapi
pub fn new_blob(cx: &Cx, rt: &mut Runtime, b: BlobData) -> HostResult {
    hold_blob(cx, rt, &b.bytes)?;
    let class = if b.file.is_some() { "File" } else { "Blob" };
    let c = cx.c().get(class);
    cx.new_obj(rt, c, ObjData::Blob(Box::new(b)))
}

/// En un worker cuentan en su fondo, los tenga quien los tenga (un `blob:` los sujeta sin el objeto).
#[doc(hidden)] // interno de sillar-webapi
pub fn hold_blob(cx: &Cx, rt: &mut Runtime, bytes: &BlobBytes) -> Res<()> {
    // Lo que esta en disco no ocupa memoria.
    let size = bytes.resident();
    match bytes {
        BlobBytes::Mem(m) => {
            let weak = Arc::downgrade(m);
            crate::worker::hold(cx, rt, Arc::as_ptr(m).cast::<u8>() as usize, size, move || weak.strong_count() > 0)
        }
        BlobBytes::Pieces(p) => {
            let weak = Arc::downgrade(p);
            crate::worker::hold(cx, rt, Arc::as_ptr(p).cast::<u8>() as usize, size, move || weak.strong_count() > 0)
        }
    }
}

/// Un `BufferSource` sin `[AllowShared]`: `TypeError` si `v` es un SharedArrayBuffer o una vista sobre
/// uno (en lugar de tratarlo como otra cosa: cadena, objeto o nada).
pub fn reject_shared(cx: &Cx, rt: &mut Runtime, v: Value, what: &str) -> Res<()> {
    if rt.is_shared_source(v) {
        return Err(cx.type_error(rt, &format!("{what}: The provided value must not be shared.")));
    }
    Ok(())
}

/// Promesa ya resuelta (o rechazada).
#[doc(hidden)] // interno de sillar-webapi
pub fn resolved(cx: &Cx, rt: &mut Runtime, r: Res<Value>) -> HostResult {
    let p = rt.create_promise();
    match r {
        Ok(v) => rt.fulfill_promise(p, v).map_err(|e| cx.jerr(e))?,
        Err(e) if cx.is_term(e) => return Err(e),
        Err(e) => rt.reject_promise_with(p, e).map_err(|e| cx.jerr(e))?,
    }
    Ok(p)
}
/// El error de un archivo elegido que ya no se puede leer.
pub fn not_readable(cx: &Cx, rt: &mut Runtime) -> Value {
    dom_err(
        cx,
        rt,
        "NotReadableError",
        "The requested file could not be read, typically due to permission problems that have occurred after a reference to a file was acquired.",
    )
}

/// Una promesa con lo que `make` saca de `bytes` cuando se hayan leido.
#[doc(hidden)] // interno de sillar-webapi
pub fn read_promise(cx: &Cx, rt: &mut Runtime, bytes: BlobBytes, make: impl FnOnce(&Cx, &mut Runtime, &[u8]) -> Res<Value> + 'static) -> HostResult {
    let p = rt.create_promise();
    let promise = rt.root(p);
    crate::files::read(
        cx,
        rt,
        bytes,
        Box::new(move |cx, rt, bytes| {
            let r = match bytes {
                Some(b) => make(cx, rt, &b),
                None => Err(not_readable(cx, rt)),
            };
            let p = promise.get(rt);
            match r {
                Ok(v) => rt.fulfill_promise(p, v).map_err(|e| cx.jerr(e)),
                Err(e) if cx.is_term(e) => Err(e),
                Err(e) => rt.reject_promise_with(p, e).map_err(|e| cx.jerr(e)),
            }
        }),
    )?;
    Ok(p)
}

/// Pone `bytes` en el flujo `s` y lo cierra, cuando se hayan leido.
#[doc(hidden)] // interno de sillar-webapi
pub fn fill_stream(cx: &Cx, rt: &mut Runtime, s: Value, bytes: BlobBytes) -> Res<()> {
    let stream = rt.root(s);
    crate::files::read(
        cx,
        rt,
        bytes,
        Box::new(move |cx, rt, bytes| {
            let s = stream.get(rt);
            match bytes {
                Some(b) if !b.is_empty() => {
                    if let Err(e) = uint8(cx, rt, &b).and_then(|chunk| stream_enqueue(cx, rt, s, chunk)) {
                        return stream_error(cx, rt, s, e);
                    }
                }
                Some(_) => {}
                None => {
                    let e = not_readable(cx, rt);
                    return stream_error(cx, rt, s, e);
                }
            }
            stream_close(cx, rt, s)
        }),
    )
}

/// `Uint8Array` con una copia de los bytes.
#[doc(hidden)] // interno de sillar-webapi
pub fn uint8(cx: &Cx, rt: &mut Runtime, bytes: &[u8]) -> HostResult {
    let b = rt.array_buffer(bytes).map_err(|e| cx.jerr(e))?;
    let f = cx.misc(rt, "u8");
    call(cx, rt, f, Value::UNDEFINED, &[b])
}
/// Texto UTF-8 (con sustitucion y sin BOM inicial).
#[doc(hidden)] // interno de sillar-webapi
pub fn utf8_decode(b: &[u8]) -> String {
    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(b);
    String::from_utf8_lossy(b).into_owned()
}

// ---- Flujos ----
// Los pone sillar-webapi-streams; aqui, los que alimenta el anfitrion (cuerpos).

/// Llama a un enganche del area, que se carga si aun no lo estaba. El cuerpo leido sin mirar
/// `body` (`fetch().text()`) no pasa por aqui.
#[doc(hidden)] // para los crates de las areas
pub fn stream_hook(cx: &Cx, rt: &mut Runtime, name: &str, args: &[Value]) -> HostResult {
    let mut f = cx.misc(rt, name);
    if f.is_undefined() {
        let load = cx.misc(rt, "loadStreams");
        call(cx, rt, load, Value::UNDEFINED, &[])?;
        f = cx.misc(rt, name);
    }
    call(cx, rt, f, Value::UNDEFINED, args)
}
/// Crea un `ReadableStream` de bytes alimentado desde Rust: devuelve el flujo.
#[doc(hidden)] // interno de sillar-webapi
pub fn host_stream(cx: &Cx, rt: &mut Runtime) -> HostResult {
    stream_hook(cx, rt, "hostStream", &[])
}
/// El cuerpo de ese flujo aun llega de la peticion `id`: lo que salga hacia quien lee y el que se
/// cancele se cuentan a la red (`net.rs` pone `netTaken` y `netCancelled`).
#[doc(hidden)] // interno de sillar-webapi
pub fn host_paced(cx: &Cx, rt: &mut Runtime, s: Value, id: Value) -> Res<()> {
    let (taken, cancelled) = (cx.misc(rt, "netTaken"), cx.misc(rt, "netCancelled"));
    stream_hook(cx, rt, "hostPaced", &[s, id, taken, cancelled]).map(|_| ())
}
/// Encola un trozo en el flujo; si la pagina ya lo cancelo, se pierde.
#[doc(hidden)] // interno de sillar-webapi
pub fn stream_enqueue(cx: &Cx, rt: &mut Runtime, s: Value, chunk: Value) -> Res<()> {
    stream_hook(cx, rt, "hostEnqueue", &[s, chunk]).map(|_| ())
}
#[doc(hidden)] // interno de sillar-webapi
pub fn stream_close(cx: &Cx, rt: &mut Runtime, s: Value) -> Res<()> {
    stream_hook(cx, rt, "hostClose", &[s]).map(|_| ())
}
#[doc(hidden)] // interno de sillar-webapi
pub fn stream_error(cx: &Cx, rt: &mut Runtime, s: Value, e: Value) -> Res<()> {
    stream_hook(cx, rt, "hostError", &[s, e]).map(|_| ())
}
/// Si el flujo tiene lector y si ya se leyo o cancelo.
#[doc(hidden)] // interno de sillar-webapi
pub fn stream_usage(cx: &Cx, rt: &mut Runtime, s: Value) -> Res<(bool, bool)> {
    let v = stream_hook(cx, rt, "streamState", &[s])?.as_number().unwrap_or(0.0) as u8;
    Ok((v & 1 != 0, v & 2 != 0))
}

// ---- URL y URLSearchParams ----

#[doc(hidden)] // interno de sillar-webapi
pub struct UrlData {
    pub url: Url,
}
#[doc(hidden)] // interno de sillar-webapi
pub struct ParamsData {
    pub list: UrlSearchParams,
    /// Dato del `URL` al que pertenece.
    pub owner: Option<u64>,
}

/// El trozo `which` de `u`, como lo dan los accesores de `URL` y `Location`.
pub fn url_part_value(u: &Url, which: &str) -> String {
    match which {
        "href" => u.as_str().to_string(),
        "origin" => u.origin().serialize(),
        "protocol" => u.protocol().to_string(),
        "username" => u.username().to_string(),
        "password" => u.password().to_string(),
        "host" => u.host_port(),
        "hostname" => u.hostname().to_string(),
        "port" => u.port_str(),
        "pathname" => u.pathname().to_string(),
        "search" => u.search().to_string(),
        _ => u.hash().to_string(),
    }
}

/// Registro de URL `blob:`.
#[doc(hidden)] // interno de sillar-webapi
pub fn resolve_blob_url(cx: &Cx, url: &str) -> Option<(String, Arc<[u8]>)> {
    let own = cx.page.borrow().blob_urls.get(url).cloned();
    // La pudo crear un documento en blanco de sus marcos, o quien los contiene.
    let (ty, bytes) = own.or_else(|| crate::blank::family(cx).iter().find_map(|w| w.page.borrow().blob_urls.get(url).cloned()))?;
    // Un archivo elegido se lee al usar su direccion.
    crate::files::read_now(cx, &bytes).map(|b| (ty, b))
}

// ---- FormData ----

#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub enum FdValue {
    Str(String),
    File(BlobData),
}
#[doc(hidden)] // interno de sillar-webapi
pub struct FormDataData {
    pub entries: Vec<(String, FdValue)>,
}
#[doc(hidden)] // interno de sillar-webapi
pub fn fd_of(cx: &Cx, rt: &Runtime, v: Value) -> Option<u64> {
    let d = cx.obj_data(rt, v)?;
    matches!(cx.s.borrow().objs.get(d), Some(ObjData::FormData(_))).then_some(d)
}
#[doc(hidden)] // interno de sillar-webapi
pub fn form_data_entries(cx: &Cx, rt: &Runtime, v: Value) -> Option<Vec<(String, FdValue)>> {
    let cx = &*crate::blank::holder(cx, rt, v);
    let d = fd_of(cx, rt, v)?;
    match cx.s.borrow().objs.get(d) {
        Some(ObjData::FormData(f)) => Some(f.entries.clone()),
        _ => None,
    }
}
/// Un `FormData` con la lista de entradas de un formulario, para `formdata`.
pub fn new_form_data(cx: &Cx, rt: &mut Runtime, list: Vec<(String, crate::forms::Entry)>) -> HostResult {
    let c = cx.c().get("FormData");
    cx.new_obj(rt, c, ObjData::FormData(Box::new(FormDataData { entries: fd_entries(list) })))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn fd_entries(list: Vec<(String, crate::forms::Entry)>) -> Vec<(String, FdValue)> {
    list.into_iter()
        .map(|(k, v)| match v {
            crate::forms::Entry::Str(s) => (k, FdValue::Str(s)),
            crate::forms::Entry::File(b) => (k, FdValue::File(b)),
        })
        .collect()
}

// ---- TextDecoder ----

#[doc(hidden)] // interno de sillar-webapi
pub struct CodecData {
    pub encoding: sillar_html::encoding::Encoding,
    pub fatal: bool,
    pub ignore_bom: bool,
    /// Decodificador entre llamadas con `stream`; sin el, la siguiente llamada empieza de cero.
    pub decoder: Option<sillar_html::encoding::Decoder>,
}

// ---- Storage ----

/// Otro documento cambio un area que este comparte (`session`: `sessionStorage`): el evento `storage`,
/// como tarea.
#[doc(hidden)] // interno de sillar-webapi
pub fn storage_changed(cx: &Cx, session: bool, key: Option<String>, old: Option<String>, new: Option<String>, url: String) {
    crate::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            // Sin acceso al area no hay evento.
            let kind = if session { StorageKind::Session } else { StorageKind::Local };
            let Ok(area) = storage(cx, rt, kind) else { return Ok(()) };
            let (ev, d) = crate::events::new_trusted_event(cx, rt, "StorageEvent", "storage", false, false)?;
            crate::events::with_event(cx, d, |e| {
                for (name, value) in [("key", key), ("oldValue", old), ("newValue", new), ("url", Some(url))] {
                    e.set_str(name, value.map(Into::into));
                }
            });
            cx.slot_set(rt, ev, "storageArea", area)?;
            let g = rt.global_object();
            crate::events::dispatch(cx, rt, crate::events::Tgt::Window, g, ev, d)?;
            Ok(())
        }),
    );
}

#[doc(hidden)] // interno de sillar-webapi
pub fn storage(cx: &Cx, rt: &mut Runtime, kind: StorageKind) -> HostResult {
    let key = if kind == StorageKind::Local { "localStorage" } else { "sessionStorage" };
    // Uno del disco (o lo que escribe) tiene origen opaco y puede guardar: lo decide quien lo atiende.
    let opaque = cx.page.borrow().origin().is_opaque() && !matches!(cx.page.borrow().url.scheme(), "file" | "about");
    if opaque {
        return Err(dom_err(cx, rt, "SecurityError", &format!("Failed to read the '{key}' property from 'Window': Access is denied for this document.")));
    }
    let g = rt.global_object();
    let v = cx.slot_get(rt, g, key)?;
    if v.is_object() {
        return Ok(v);
    }
    // Se comprueba el permiso antes de crear el objeto.
    if let Err(StorageError::Denied) = cx.host().storage_keys(kind) {
        return Err(dom_err(cx, rt, "SecurityError", &format!("Failed to read the '{key}' property from 'Window': Access is denied for this document.")));
    }
    let c = cx.c().get("Storage");
    let s = cx.new_obj(rt, c, ObjData::Storage(kind))?;
    cx.slot_set(rt, g, key, s)?;
    Ok(s)
}

// ---- FileReader ----

#[doc(hidden)] // interno de sillar-webapi
pub struct ReaderData {
    pub state: u8,
    pub generation: u32,
}

/// Lo que da una lectura de `FileReader` o `FileReaderSync`: texto (0), `ArrayBuffer` (1), URL
/// `data:` (2) o cadena binaria.
pub fn read_result(cx: &Cx, rt: &mut Runtime, ty: &str, bytes: &[u8], how: u8, enc: Option<&str>) -> HostResult {
    Ok(match how {
        0 => {
            let label = enc.unwrap_or("utf-8");
            // "Decode": la BOM manda sobre la etiqueta.
            let e = sillar_html::encoding::Encoding::for_label(label.as_bytes()).unwrap_or(sillar_html::encoding::Encoding::Utf8);
            rt.string(&sillar_html::encoding::decode_bytes(bytes, e).0)?
        }
        1 => rt.array_buffer(bytes).map_err(|e| cx.jerr(e))?,
        2 => {
            let ty = if ty.is_empty() { "application/octet-stream" } else { ty };
            rt.string(&format!("data:{ty};base64,{}", crate::window_api::base64_encode(bytes)))?
        }
        _ => {
            let u: Vec<u16> = bytes.iter().map(|&x| x as u16).collect();
            rt.string_utf16(&u)?
        }
    })
}

/// Iteradores de `URLSearchParams` y `FormData`, y ayudas de bytes.
pub(crate) fn install(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let f = rt
        .eval_internal(
            "(() => { 'use strict'; const d = (o, k, v) => Object.defineProperty(o, k, { value: v, writable: true, configurable: true, enumerable: typeof k === 'string' });\
             const apply = Reflect.apply, U8 = Uint8Array, gopd = Object.getOwnPropertyDescriptor, TA = Object.getPrototypeOf(Uint8Array).prototype;\
             const ownKeys = Reflect.ownKeys, code = String.prototype.charCodeAt, TE = TypeError;\
             const bytes = v => { const s = `${v}`; for (let i = 0; i < s.length; i++) if (apply(code, s, [i]) > 255) throw new TE('String contains non ISO-8859-1 code point.'); return s; };\
             const buf = gopd(TA, 'buffer').get, off = gopd(TA, 'byteOffset').get, len = gopd(TA, 'byteLength').get, set = TA.set;\
             for (const C of [URLSearchParams, FormData]) { const p = C.prototype, pairs = p.__pairs; delete p.__pairs;\
               const it = function* (k) { const a = apply(pairs, this, []); for (let i = 0; i < a.length; i++) yield k === 0 ? a[i][0] : k === 1 ? a[i][1] : a[i]; };\
               d(p, 'entries', function entries() { return apply(it, this, [2]); }); d(p, 'keys', function keys() { return apply(it, this, [0]); }); d(p, 'values', function values() { return apply(it, this, [1]); });\
               d(p, Symbol.iterator, p.entries); d(p, 'forEach', function forEach(cb, thisArg) { const a = apply(pairs, this, []); for (let i = 0; i < a.length; i++) apply(cb, thisArg, [a[i][1], a[i][0], this]); }); }\
             return { u8: b => new U8(b), copyBytesPrefix: (dst, src) => { const s = new U8(src); apply(set, new U8(apply(buf, dst, []), apply(off, dst, []), apply(len, dst, [])), [s]); },\
               hasIterator: o => typeof o[Symbol.iterator] === 'function', box: v => ({ __proto__: null, v }),\
               byteRecord: o => { const out = { __proto__: null }; let n = 0; const keys = ownKeys(o); for (let i = 0; i < keys.length; i++) { const k = keys[i], own = gopd(o, k);\
                 if (own !== undefined && own.enumerable) { const name = bytes(k); out[n++] = name; out[n++] = bytes(o[k]); } } out.length = n; return out; } }; })()",
            "sillar:data",
        )
        .map_err(|e| cx.jerr(e))?;
    for name in ["u8", "copyBytesPrefix", "hasIterator", "box", "byteRecord"] {
        let v = rt.get_property(f, name).map_err(|e| cx.jerr(e))?;
        cx.set_misc(rt, name, v);
    }
    (crate::areas::areas().streams_install)(&cx.self_rc(), rt)?;
    if !crate::worker::is_worker(cx) {
        (crate::areas::areas().datatransfer_install)(&cx.self_rc(), rt)?;
    }
    Ok(())
}
