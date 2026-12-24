//! `showOpenFilePicker`, `showSaveFilePicker`, `showDirectoryPicker`, los `FileSystem*Handle` y
//! `FileSystemWritableFileStream`, en las ventanas de contextos seguros.
//!
//! Las interfaces estan en `fsaccess.js` y se crean la primera vez que se toca uno de sus nombres.
//! De lo elegido el script solo tiene un numero de permiso y los nombres por debajo
//! ([`rsm_webapi_host::fsaccess`]); el navegador comprueba cada peticion y contesta por
//! [`answer`].
//!
//! Interno de rsm-webapi: la fachada lo engancha y lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use rsm_js::{CallInfo, Runtime, Value};
use rsm_webapi_core::bind::{call, get, to_str};
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::data::{BlobData, blob_of, new_blob, reject_shared, stream_hook};
use rsm_webapi_core::obj::ObjData;
use rsm_webapi_host::files::BlobBytes;
use rsm_webapi_host::fsaccess::{FsAnswer, FsCall, FsEntry, FsError};
use std::rc::Rc;

/// Donde se guarda lo que devuelve el guion.
const MISC: &str = "fsAccessApi";
/// Nombres que puede llevar una ruta.
const MAX_DEPTH: usize = 64;
/// Bytes que se mandan de una vez al escribir, como en el guion.
const CHUNK: u64 = 1 << 20;

const CLASSES: [&str; 4] = ["FileSystemHandle", "FileSystemFileHandle", "FileSystemDirectoryHandle", "FileSystemWritableFileStream"];
const FUNCTIONS: [&str; 3] = ["showOpenFilePicker", "showSaveFilePicker", "showDirectoryPicker"];

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> Res<Value>;

const NATIVES: [(&str, u32, Native); 18] = [
    ("gesture", 0, gesture as Native),
    ("streams", 0, streams),
    ("save", 2, save),
    ("grant", 1, grant),
    ("writer", 3, writer),
    ("data", 1, data),
    ("write", 5, write),
    ("truncate", 2, truncate),
    ("commit", 1, commit),
    ("discard", 1, discard),
    ("create", 4, create),
    ("remove", 4, remove),
    ("open", 4, open),
    ("file", 2, file),
    ("list", 2, list),
    ("child", 4, child),
    ("relate", 4, relate),
    ("blank", 0, blank),
];

/// Define los nombres donde hay selectores. No evalua nada hasta que se usan.
#[doc(hidden)]
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    if rsm_webapi_core::worker::is_worker(cx) || !rsm_webapi_core::page::secure_context(cx) || !cx.host().file_system() {
        return Ok(());
    }
    let global = rt.global_object();
    for (name, function) in CLASSES.iter().map(|n| (*n, false)).chain(FUNCTIONS.iter().map(|n| (*n, true))) {
        let c = cx.clone();
        rt.define_lazy_property(global, name, function, move |rt, _| {
            let api = load(&c, rt)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// Evalua el guion (una vez) y devuelve su objeto.
fn load(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<Value> {
    let done = cx.misc(rt, MISC);
    if !done.is_undefined() {
        return Ok(done);
    }
    let init = rt.eval_internal(include_str!("fsaccess.js"), "rsm:fsaccess").map_err(|e| cx.jerr(e))?;
    let n = rt.object();
    let keep = rt.root(n);
    for (name, arity, f) in NATIVES {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        rt.define_property(n, name, v, false).map_err(|e| cx.jerr(e))?;
    }
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let api = call(cx, rt, init, Value::UNDEFINED, &[n, originals])?;
    for name in CLASSES {
        let class = get(cx, rt, api, name)?;
        rt.shape_interface(class).map_err(|e| cx.jerr(e))?;
    }
    cx.set_misc(rt, MISC, api);
    drop(keep);
    Ok(api)
}

/// Gasta la pulsacion del usuario, si la hay.
fn gesture(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    let active = rsm_webapi_core::page::transient_activation(cx);
    if active {
        rsm_webapi_core::page::consume_activation(cx);
    }
    Ok(Value::boolean(active))
}

/// Manda la peticion y devuelve su numero; cero si no sale.
fn send(cx: &Cx, request: FsCall) -> Res<Value> {
    // El documento en blanco de un marco no tiene canal con el navegador.
    let id = if rsm_webapi_core::blank::is_blank_frame(cx) { None } else { cx.host().fs_call(request) };
    Ok(Value::number(f64::from(id.unwrap_or(0))))
}

fn number(v: Value) -> u64 {
    v.as_number().filter(|n| *n >= 0.0 && *n <= 9_007_199_254_740_991.0).map_or(0, |n| n as u64)
}

/// Los nombres de la lista `v`, que hizo el guion.
fn path(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Vec<String>> {
    let len = number(get(cx, rt, v, "length")?).min(MAX_DEPTH as u64 + 1);
    let mut out = Vec::new();
    for i in 0..len {
        let item = get(cx, rt, v, &i.to_string())?;
        out.push(to_str(cx, rt, item)?.as_str().to_string());
    }
    Ok(out)
}

fn open(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let request = if rt.to_boolean(call.arg(0)) {
        FsCall::OpenDirectory { write: rt.to_boolean(call.arg(3)) }
    } else {
        let accept = to_str(cx, rt, call.arg(2))?.as_str().to_string();
        FsCall::OpenFile { multiple: rt.to_boolean(call.arg(1)), accept }
    };
    send(cx, request)
}

fn file(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let path = path(cx, rt, call.arg(1))?;
    send(cx, FsCall::File { root: number(call.arg(0)), path })
}

fn list(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let path = path(cx, rt, call.arg(1))?;
    send(cx, FsCall::List { root: number(call.arg(0)), path })
}

fn child(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let parent = path(cx, rt, call.arg(1))?;
    let name = to_str(cx, rt, call.arg(2))?.as_str().to_string();
    send(cx, FsCall::Child { root: number(call.arg(0)), path: parent, name, directory: rt.to_boolean(call.arg(3)) })
}

fn relate(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let base = path(cx, rt, call.arg(1))?;
    let other_path = path(cx, rt, call.arg(3))?;
    send(cx, FsCall::Relate { root: number(call.arg(0)), path: base, other: number(call.arg(2)), other_path })
}

fn streams(cx: &Rc<Cx>, rt: &mut Runtime, _: &CallInfo) -> Res<Value> {
    stream_hook(cx, rt, "hostWritable", &[])
}

fn save(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let suggested = to_str(cx, rt, call.arg(0))?.as_str().to_string();
    let accept = to_str(cx, rt, call.arg(1))?.as_str().to_string();
    send(cx, FsCall::OpenSave { suggested, accept })
}

fn grant(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    send(cx, FsCall::Grant { root: number(call.arg(0)) })
}

fn writer(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let path = path(cx, rt, call.arg(1))?;
    send(cx, FsCall::Writer { root: number(call.arg(0)), path, keep: rt.to_boolean(call.arg(2)) })
}

/// Lo que se puede escribir de un valor, como `[blob, bytes]`; `null` si es un objeto de otra cosa
/// (las ordenes de `write`).
fn data(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let v = call.arg(0);
    let (blob, len) = if let Some(b) = blob_of(cx, rt, v) {
        (v, b.bytes.len())
    } else {
        let bytes = if let Some(b) = rt.buffer_bytes(v) {
            b.to_vec()
        } else if v.is_object() || v.is_nullish() {
            reject_shared(cx, rt, v, "Failed to execute 'write' on 'FileSystemWritableFileStream'")?;
            return Ok(Value::NULL);
        } else {
            to_str(cx, rt, v)?.as_bytes().to_vec()
        };
        let len = bytes.len() as u64;
        let data = BlobData { bytes: bytes.into(), ty: String::new(), file: None, path: None };
        (new_blob(cx, rt, data)?, len)
    };
    let keep = rt.root(blob);
    let array = rt.array(&[keep.get(rt), Value::number(len as f64)]).map_err(|e| cx.jerr(e))?;
    Ok(array)
}

/// Lee el trozo del `Blob` que empieza en el byte dado y lo manda a escribir; llama a la funcion
/// con el numero de la peticion (cero si no sale).
fn write(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let (writer, offset, from) = (number(call.arg(0)), number(call.arg(1)), number(call.arg(3)));
    let Some(blob) = blob_of(cx, rt, call.arg(2)) else { return Ok(Value::UNDEFINED) };
    let then = rt.root(call.arg(4));
    let part = blob.bytes.slice(from, from.saturating_add(CHUNK));
    rsm_webapi_core::files::read(
        cx,
        rt,
        part,
        Box::new(move |cx, rt, bytes| {
            let id = match bytes {
                Some(bytes) => send(cx, FsCall::Write { writer, offset, data: bytes.to_vec() })?,
                None => Value::number(0.0),
            };
            let then = then.get(rt);
            rsm_webapi_core::bind::call(cx, rt, then, Value::UNDEFINED, &[id])?;
            Ok(())
        }),
    )?;
    Ok(Value::UNDEFINED)
}

fn truncate(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    send(cx, FsCall::Truncate { writer: number(call.arg(0)), size: number(call.arg(1)) })
}

fn commit(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    send(cx, FsCall::Commit { writer: number(call.arg(0)) })
}

fn discard(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    send(cx, FsCall::Discard { writer: number(call.arg(0)) })
}

fn create(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let parent = path(cx, rt, call.arg(1))?;
    let name = to_str(cx, rt, call.arg(2))?.as_str().to_string();
    send(cx, FsCall::Create { root: number(call.arg(0)), path: parent, name, directory: rt.to_boolean(call.arg(3)) })
}

fn remove(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let parent = path(cx, rt, call.arg(1))?;
    let name = to_str(cx, rt, call.arg(2))?.as_str().to_string();
    send(cx, FsCall::Remove { root: number(call.arg(0)), path: parent, name, recursive: rt.to_boolean(call.arg(3)) })
}

/// Un objeto del anfitrion sin datos, al que el guion pone el prototipo de su interfaz: al no ser
/// un objeto corriente, no se puede clonar.
fn blank(cx: &Rc<Cx>, rt: &mut Runtime, _: &CallInfo) -> Res<Value> {
    let class = cx.c().get("EventTarget");
    cx.new_obj(rt, class, ObjData::Plain)
}

/// Respuesta del navegador a la peticion `request`, que se atiende en una tarea.
#[doc(hidden)]
pub fn answer(cx: &Cx, request: u32, answer: FsAnswer) {
    rsm_webapi_core::eventloop::queue_task(cx, Box::new(move |cx, rt| deliver(cx, rt, request, answer)));
}

fn entries(cx: &Cx, rt: &mut Runtime, list: Vec<FsEntry>) -> Res<Value> {
    let array = rt.array(&[]).map_err(|e| cx.jerr(e))?;
    let keep = rt.root(array);
    for (i, e) in (0u32..).zip(list) {
        let name = rt.string(&e.name).map_err(|err| cx.jerr(err))?;
        let one = rt.array(&[Value::number(e.id as f64), name, Value::boolean(e.directory)]).map_err(|err| cx.jerr(err))?;
        let array = keep.get(rt);
        rt.define_property(array, &i.to_string(), one, true).map_err(|err| cx.jerr(err))?;
    }
    Ok(keep.get(rt))
}

fn names(cx: &Cx, rt: &mut Runtime, list: &[String]) -> Res<Value> {
    let array = rt.array(&[]).map_err(|e| cx.jerr(e))?;
    let keep = rt.root(array);
    for (i, n) in (0u32..).zip(list) {
        let value = rt.string(n).map_err(|e| cx.jerr(e))?;
        let array = keep.get(rt);
        rt.define_property(array, &i.to_string(), value, true).map_err(|e| cx.jerr(e))?;
    }
    Ok(keep.get(rt))
}

fn error_name(e: FsError) -> &'static str {
    match e {
        FsError::Abort => "AbortError",
        FsError::NotFound => "NotFoundError",
        FsError::TypeMismatch => "TypeMismatchError",
        FsError::NotAllowed => "NotAllowedError",
        FsError::NotReadable => "NotReadableError",
        FsError::Security => "SecurityError",
        FsError::Name => "TypeError",
        FsError::Busy => "Busy",
        FsError::Quota => "QuotaExceededError",
        FsError::NoModification => "NoModificationAllowedError",
        FsError::InvalidModification => "InvalidModificationError",
        FsError::InvalidState => "InvalidStateError",
    }
}

fn deliver(cx: &Cx, rt: &mut Runtime, request: u32, answer: FsAnswer) -> Res<()> {
    let api = cx.misc(rt, MISC);
    // Sin interfaces creadas no hay peticiones que atender.
    if api.is_undefined() {
        return Ok(());
    }
    let (kind, value, more) = match answer {
        FsAnswer::Picked(list) => ("entries", entries(cx, rt, list)?, false),
        FsAnswer::Entries { entries: list, more } => ("entries", entries(cx, rt, list)?, more),
        FsAnswer::File(f) => {
            let data = BlobData { bytes: BlobBytes::file(f.id, f.size), ty: f.mime, file: Some((f.name, f.modified)), path: None };
            ("file", rsm_webapi_core::data::new_blob(cx, rt, data)?, false)
        }
        FsAnswer::Found => ("found", Value::UNDEFINED, false),
        FsAnswer::Writer { writer, .. } => ("writer", Value::number(writer as f64), false),
        FsAnswer::Relation(path) => ("relation", path.map_or(Ok(Value::NULL), |p| names(cx, rt, &p))?, false),
        FsAnswer::Failed(why) => ("failed", rt.string(error_name(why)).map_err(|e| cx.jerr(e))?, false),
    };
    let value = rt.root(value);
    let kind = rt.string(kind).map_err(|e| cx.jerr(e))?;
    let kind = rt.root(kind);
    let f = get(cx, rt, api, "answer")?;
    let args = [Value::number(f64::from(request)), kind.get(rt), value.get(rt), Value::boolean(more)];
    call(cx, rt, f, Value::UNDEFINED, &args)?;
    Ok(())
}
