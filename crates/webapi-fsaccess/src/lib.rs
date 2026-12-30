//! `showOpenFilePicker`, `showSaveFilePicker`, `showDirectoryPicker` (ventanas), el sistema de
//! archivos del origen (`navigator.storage.getDirectory`, tambien en workers), los
//! `FileSystem*Handle`, `FileSystemWritableFileStream` y `FileSystemSyncAccessHandle` (solo en
//! workers dedicados), en contextos seguros.
//!
//! Las interfaces estan en `fsaccess.js` y se crean la primera vez que se toca uno de sus nombres.
//! De lo elegido el script solo tiene un numero de permiso y los nombres por debajo
//! ([`sillar_webapi_host::fsaccess`]); el navegador comprueba cada peticion y contesta por
//! [`answer`]. Un worker espera la respuesta en su hilo y la atiende en una tarea.
//!
//! Interno de sillar-webapi: la fachada lo engancha y lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod access;
mod cache;
mod held;

use held::Open;
/// Si en este contexto hay manejadores sincronos (lo apunta `install`).
const SYNC: &str = "fsAccessSync";
use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::{call, get, to_str};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::data::{BlobData, blob_of, new_blob, reject_shared, stream_hook};
use sillar_webapi_core::eventloop::queue_task;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_core::worker;
use sillar_webapi_host::files::BlobBytes;
use sillar_webapi_host::fsaccess::{FsAnswer, FsCall, FsEntry, FsError};
use std::rc::Rc;

/// Donde se guarda lo que devuelve el guion.
const MISC: &str = "fsAccessApi";
/// Nombres que puede llevar una ruta.
const MAX_DEPTH: usize = 64;
/// Bytes que se mandan de una vez al escribir, como en el guion.
const CHUNK: u64 = 1 << 20;

const CLASSES: [&str; 5] = ["FileSystemHandle", "FileSystemFileHandle", "FileSystemDirectoryHandle", "FileSystemWritableFileStream", "FileSystemObserver"];
/// Solo en un worker dedicado.
const SYNC_CLASS: &str = "FileSystemSyncAccessHandle";
const FUNCTIONS: [&str; 3] = ["showOpenFilePicker", "showSaveFilePicker", "showDirectoryPicker"];

type Native = fn(&Rc<Cx>, &mut Runtime, &CallInfo) -> Res<Value>;

const NATIVES: [(&str, u32, Native); 24] = [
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
    ("survey", 2, survey),
    ("child", 4, child),
    ("relate", 4, relate),
    ("blank", 0, blank),
    ("moveFile", 4, move_file),
    ("accessOpen", 2, access::open),
    ("later", 2, later),
    ("busy", 1, busy),
    ("hidden", 0, hidden),
];

/// Define los nombres donde hay selectores o sistema de archivos del origen. No evalua nada hasta
/// que se usan.
#[doc(hidden)]
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let (pickers, private) = {
        let mut host = cx.host();
        (host.file_system(), host.private_files())
    };
    if !(pickers || private) || !sillar_webapi_core::page::secure_context(cx) {
        return Ok(());
    }
    let global = rt.global_object();
    // Solo el global de un worker dedicado lo tiene (y aun no ha corrido nada de la pagina).
    let dedicated = !pickers && rt.has_property(global, "DedicatedWorkerGlobalScope").map_err(|e| cx.jerr(e))?;
    if dedicated {
        cx.set_misc(rt, SYNC, Value::boolean(true));
    }
    let sync = dedicated.then_some((SYNC_CLASS, false));
    let functions = FUNCTIONS.iter().filter(|_| pickers).map(|n| (*n, true));
    for (name, function) in CLASSES.iter().map(|n| (*n, false)).chain(sync).chain(functions) {
        let c = cx.clone();
        rt.define_lazy_property(global, name, function, move |rt, _| {
            let api = load(&c, rt)?;
            get(&c, rt, api, name)
        })
        .map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// `navigator.storage.getDirectory()`: la promesa de la raiz del origen.
#[doc(hidden)]
pub fn directory(cx: &Rc<Cx>, rt: &mut Runtime, opaque: bool) -> Res<Value> {
    let api = load(cx, rt)?;
    let function = get(cx, rt, api, "getDirectory")?;
    call(cx, rt, function, Value::UNDEFINED, &[Value::boolean(opaque)])
}

/// Lo que un mensaje lleva del manejador `v`: `1` si es carpeta, el origen y sus nombres,
/// separados por `\`, que no cabe en ninguno. `None`: no es un manejador, o es de lo que eligio el
/// usuario, que no viaja.
#[doc(hidden)]
pub fn export(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Option<Vec<u8>>> {
    let api = cx.misc(rt, MISC);
    if api.is_undefined() {
        return Ok(None);
    }
    let function = get(cx, rt, api, "describe")?;
    let out = call(cx, rt, function, Value::UNDEFINED, &[v])?;
    if out.is_undefined() {
        return Ok(None);
    }
    let _keep = rt.root(out);
    let mut names = path(cx, rt, out)?;
    let directory = !names.is_empty() && names.remove(0) == "true";
    let mut out = format!("{}\\{}", u8::from(directory), cx.page.borrow().origin().serialize());
    for name in names {
        out.push('\\');
        out.push_str(&name);
    }
    Ok(Some(out.into_bytes()))
}

/// El manejador del sistema de archivos del origen que llega en un mensaje (ver [`export`]).
#[doc(hidden)]
pub fn import(cx: &Rc<Cx>, rt: &mut Runtime, bytes: &[u8]) -> Res<Value> {
    let mut parts = std::str::from_utf8(bytes).unwrap_or_default().split('\\');
    let (directory, origin) = (parts.next() == Some("1"), parts.next());
    let names: Vec<String> = parts.map(str::to_string).collect();
    // A otro origen no llega: nombraria lo suyo.
    if origin != Some(cx.page.borrow().origin().serialize().as_str()) || names.len() > MAX_DEPTH || !cx.host().private_files() {
        return Err(sillar_webapi_core::exc::dom_err(cx, rt, "DataCloneError", "The object could not be cloned."));
    }
    let api = load(cx, rt)?;
    let array = self::names(cx, rt, &names)?;
    let _keep = rt.root(array);
    let function = get(cx, rt, api, "restore")?;
    call(cx, rt, function, Value::UNDEFINED, &[Value::boolean(directory), array])
}

/// Evalua el guion (una vez) y devuelve su objeto.
fn load(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<Value> {
    let done = cx.misc(rt, MISC);
    if !done.is_undefined() {
        return Ok(done);
    }
    let init = rt.eval_internal(include_str!("fsaccess.js"), "sillar:fsaccess").map_err(|e| cx.jerr(e))?;
    let n = rt.object();
    let keep = rt.root(n);
    for (name, arity, f) in NATIVES {
        let c = cx.clone();
        let v = rt.new_function(name, arity, move |rt, call| f(&c, rt, call));
        rt.define_property(n, name, v, false).map_err(|e| cx.jerr(e))?;
    }
    let sync = !cx.misc(rt, SYNC).is_undefined();
    if let Some(services) = worker::thread_services(cx) {
        // Lo que un worker deja abierto se suelta cuando su hilo acaba.
        access::define(cx, rt, keep.get(rt), Open::new(services))?;
    }
    let originals = cx.misc(rt, "originals");
    let originals = call(cx, rt, originals, Value::UNDEFINED, &[])?;
    let api = call(cx, rt, init, Value::UNDEFINED, &[keep.get(rt), originals, Value::boolean(sync)])?;
    for name in CLASSES.iter().chain(sync.then_some(&SYNC_CLASS)) {
        let class = get(cx, rt, api, name)?;
        rt.shape_interface(class).map_err(|e| cx.jerr(e))?;
    }
    cx.set_misc(rt, MISC, api);
    drop(keep);
    Ok(api)
}

/// Llama a `fn` dentro de `ms`, en un temporizador del navegador: la pagina no puede quitarlo.
fn later(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let ms = sillar_webapi_core::bind::to_num(cx, rt, call.arg(0))?;
    let callback = rt.root(call.arg(1));
    let none = rt.array(&[]).map_err(|e| cx.jerr(e))?;
    let none = rt.root(none);
    let now = cx.now();
    cx.page.borrow_mut().ev.add_timer(now, now + ms, None, 0, callback, none);
    Ok(Value::UNDEFINED)
}

/// Si quedan peticiones sin contestar.
fn busy(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    cx.fs_pending.set(rt.to_boolean(call.arg(0)));
    Ok(Value::UNDEFINED)
}

/// La pagina esta oculta (en un worker, nunca).
fn hidden(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    Ok(Value::boolean(cx.page.borrow().hidden))
}

/// Gasta la pulsacion del usuario, si la hay.
fn gesture(cx: &Rc<Cx>, _: &mut Runtime, _: &CallInfo) -> Res<Value> {
    let active = sillar_webapi_core::page::transient_activation(cx);
    if active {
        sillar_webapi_core::page::consume_activation(cx);
    }
    Ok(Value::boolean(active))
}

/// Manda la peticion y devuelve su numero; cero si no sale.
fn send(cx: &Cx, request: FsCall) -> Res<Value> {
    let id = if worker::is_worker(cx) {
        // El worker espera la respuesta en su hilo y la atiende en una tarea, como las de la
        // ventana.
        access::wait(cx, request).map(|a| {
            let id = held::number();
            answer(cx, id, a);
            id
        })
    } else {
        cx.host().fs_call(request)
    };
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

fn survey(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let path = path(cx, rt, call.arg(1))?;
    send(cx, FsCall::Survey { root: number(call.arg(0)), path })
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
    let (keep, exclusive) = (rt.to_boolean(call.arg(2)), rt.to_boolean(call.arg(3)));
    send(cx, FsCall::Writer { root: number(call.arg(0)), path, keep, exclusive })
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
    sillar_webapi_core::files::read(
        cx,
        rt,
        part,
        Box::new(move |cx, rt, bytes| {
            let id = match bytes {
                Some(bytes) => send(cx, FsCall::Write { writer, offset, data: bytes.to_vec() })?,
                None => Value::number(-1.0),
            };
            let then = then.get(rt);
            sillar_webapi_core::bind::call(cx, rt, then, Value::UNDEFINED, &[id])?;
            Ok(())
        }),
    )?;
    Ok(Value::UNDEFINED)
}

fn move_file(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let from = path(cx, rt, call.arg(1))?;
    let to = path(cx, rt, call.arg(2))?;
    let name = to_str(cx, rt, call.arg(3))?.as_str().to_string();
    send(cx, FsCall::Move { root: number(call.arg(0)), path: from, to, name })
}

fn truncate(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    send(cx, FsCall::Truncate { writer: number(call.arg(0)), size: number(call.arg(1)) })
}

fn commit(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let writer = number(call.arg(0));
    held::released(writer);
    send(cx, FsCall::Commit { writer })
}

fn discard(cx: &Rc<Cx>, _: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let writer = number(call.arg(0));
    held::released(writer);
    send(cx, FsCall::Discard { writer })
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
/// Un objeto del anfitrion sin nada propio; con `true`, de un `FileSystemHandle`, que se puede
/// clonar.
fn blank(cx: &Rc<Cx>, rt: &mut Runtime, call: &CallInfo) -> Res<Value> {
    let class = cx.c().get("EventTarget");
    let data = if rt.to_boolean(call.arg(0)) { ObjData::FileSystemHandle } else { ObjData::Plain };
    cx.new_obj(rt, class, data)
}

/// Respuesta del navegador a la peticion `request`, que se atiende en una tarea.
#[doc(hidden)]
pub fn answer(cx: &Cx, request: u32, answer: FsAnswer) {
    let more = matches!(answer, FsAnswer::Entries { more: true, .. });
    // Lo que pidio por esta ventana el documento en blanco de un marco es suyo.
    let Some(child) = sillar_webapi_core::blank::forwarded_files(cx, request, !more) else {
        return queue_task(cx, Box::new(move |cx, rt| deliver(cx, rt, request, answer)));
    };
    if sillar_webapi_core::blank::is_retired(&child.cx) {
        // Sin documento que lo cierre, un escritor dejaria el archivo tomado.
        if let FsAnswer::Writer { writer, .. } = answer {
            let _ = cx.host().fs_call(FsCall::Discard { writer });
        }
        return;
    }
    queue_task(cx, Box::new(move |_, rt| sillar_webapi_core::blank::in_realm(rt, child.realm, |rt| deliver(&child.cx, rt, request, answer))));
}

fn entries(cx: &Cx, rt: &mut Runtime, list: Vec<FsEntry>) -> Res<Value> {
    let array = rt.array(&[]).map_err(|e| cx.jerr(e))?;
    let keep = rt.root(array);
    for (i, e) in (0u32..).zip(list) {
        let name = rt.string(&e.name).map_err(|err| cx.jerr(err))?;
        let [id, size, modified] = [e.id, e.size, e.modified].map(|n| Value::number(n as f64));
        let one = rt.array(&[id, name, Value::boolean(e.directory), size, modified]).map_err(|err| cx.jerr(err))?;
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
    // Un manejador que no se da tampoco deja apuntado su modo.
    let asked = held::answered(u64::from(request));
    let (kind, value, more) = match answer {
        FsAnswer::Picked(list) => ("entries", entries(cx, rt, list)?, false),
        FsAnswer::Entries { entries: list, more } => ("entries", entries(cx, rt, list)?, more),
        FsAnswer::File(f) => {
            let data = BlobData { bytes: BlobBytes::file(f.id, f.size), ty: f.mime, file: Some((f.name, f.modified)), path: None };
            ("file", new_blob(cx, rt, data)?, false)
        }
        FsAnswer::Found => ("found", Value::UNDEFINED, false),
        FsAnswer::Writer { writer, .. } => {
            held::opened(writer, false);
            ("writer", Value::number(writer as f64), false)
        }
        FsAnswer::Access { handle, size } => {
            held::opened(handle, true);
            held::access(asked, handle, size);
            ("access", Value::number(handle as f64), false)
        }
        // De un manejador sincrono, que las espera en su sitio.
        FsAnswer::Size(_) | FsAnswer::Data(_) => return Ok(()),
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
