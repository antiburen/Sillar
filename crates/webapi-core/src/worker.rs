//! Lo de los workers que usan el nucleo y varias areas: el estado de cada contexto, lo que viaja
//! entre hilos (clonado estructurado, puertos y mensajes), sus limites y los `AudioWorklet`. El
//! objeto `Worker` y el global de un worker estan en `sillar-webapi-scripts`.
//!
//! - Mensajes: se serializan a una lista de [`Item`]s que no depende del runtime y se
//!   reconstruyen en el otro hilo. Los `ArrayBuffer` transferidos se mueven sin copiarse.
//! - Limites por pagina: [`MAX_WORKERS`] vivos, [`WORKER_HEAP_BYTES`] de heap cada uno y
//!   [`WORKERS_TOTAL_HEAP_BYTES`] entre todos, contados segun se usan (ver [`Pool`]); colas de
//!   mensajes acotadas en bytes.

use crate::bind::*;
use crate::cx::{Cx, Res, UNDEF};
use crate::exc::dom_err;
use crate::host::{ConsoleLevel, Destination, FetchRequest, Priority, RequestId, ResponseHead, ThreadServices};
use crate::obj::ObjData;
use sillar_js::{HostResult, InterruptHandle, Rooted, Runtime, Value};
pub use sillar_shmem::pool::{Pool, also_in_pool, drop_held, hold_outside, set_thread_pool, sweep_held, thread_pool};
use sillar_sys::wait;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[doc(hidden)] // interno de sillar-webapi
pub mod codec;
pub use codec::{codec_to_worker, codec_up};
mod service;
pub(crate) use service::note_uncaught;
pub use service::{expect_ports, sw_export};
#[doc(hidden)] // interno de sillar-webapi
pub mod worklet;
pub use worklet::is_worklet;
pub use worklet::{Payload, start_worklet, stop_worklet, worklet_send, worklet_up, worklet_waker};

/// Workers vivos por pagina como maximo.
pub const MAX_WORKERS: usize = 64;
/// Heap de JavaScript de cada worker. Los programas de Emscripten sin WebAssembly reservan de
/// entrada una memoria de 32 MiB (`INITIAL_MEMORY`) ademas de su codigo, y sus `ArrayBuffer` cuentan
/// aqui: quien baja y remezcla video en un worker pasa de 64 MiB. Solo ocupa lo que usa.
pub const WORKER_HEAP_BYTES: usize = 256 << 20;
/// Memoria de todos los workers de una pagina juntos, contada segun la usan: el monton de cada uno
/// (con sus `ArrayBuffer`) y lo que tienen fuera de el (`SharedArrayBuffer`, lienzos, `ImageBitmap`
/// y `Blob`). La memoria de WebAssembly no: tiene su tope, el del proceso.
pub const WORKERS_TOTAL_HEAP_BYTES: usize = 768 << 20;
/// Lo que tiene que quedar del total para arrancar otro.
#[doc(hidden)] // interno de sillar-webapi
pub const WORKER_START_BYTES: usize = 8 << 20;
/// Pila reservada para el hilo de cada worker (solo ocupa memoria la que se usa).
pub const WORKER_STACK_BYTES: usize = 32 << 20;
/// La que pueden gastar las recursiones de sus scripts que pasan por codigo nativo.
pub const WORKER_SCRIPT_STACK_BYTES: usize = 16 << 20;
/// Bytes maximos de un mensaje.
pub const MAX_MESSAGE_BYTES: usize = 128 << 20;
/// Bytes de mensajes de un worker sin leer por la ventana a partir de los que el worker espera.
pub const MAX_QUEUED_BYTES: usize = 64 << 20;
/// Y mensajes.
pub const MAX_QUEUED_MESSAGES: usize = 1 << 16;
/// Con tantos mensajes en cola hacia un worker ya no se le mandan mas instantes de un elemento.
const MAX_QUEUED_TIMES: usize = 1024;

// ---- clonado estructurado entre hilos ----

/// Pieza de un mensaje serializado: primitivos, bytes y objetos del anfitrion.
#[doc(hidden)] // interno de sillar-webapi
pub enum Item {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Vec<u16>),
    Bytes(Vec<u8>),
    Host(HostItem),
}

/// Objeto del anfitrion dentro de un mensaje.
#[doc(hidden)] // interno de sillar-webapi
pub enum HostItem {
    FileSystemHandle(Vec<u8>),
    Blob {
        /// Los mismos bytes, sin copiarlos, mientras el mensaje no salga del proceso.
        bytes: sillar_webapi_host::files::BlobBytes,
        ty: String,
        file: Option<(String, f64)>,
    },
    /// `MessagePort` transferido: su identificador y el de su otro extremo.
    /// `pending`: mensajes que ya habian llegado al puerto y aun no se entregaron.
    Port {
        id: u64,
        peer: u64,
        pending: Vec<Vec<Item>>,
    },
    /// Un `FileList`: de cada archivo, sus bytes, tipo, nombre y fecha.
    FileList(Vec<(sillar_webapi_host::files::BlobBytes, String, Option<(String, f64)>)>),
    ImageData {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Bitmap {
        image: Option<crate::canvas_api::Bitmap>,
        clean: bool,
    },
    /// `OffscreenCanvas` transferido: su lienzo y, si dibuja un `<canvas>`, el enlace.
    Offscreen {
        backend: Option<Box<dyn crate::canvas_api::CanvasBackend>>,
        width: u32,
        height: u32,
        clean: bool,
        placeholder: Option<Arc<crate::canvas::Placeholder>>,
    },
    CryptoKey(Arc<sillar_crypto::Key>),
    /// `DOMRect`, `DOMPoint` o `DOMMatrix`, o sus versiones de solo lectura (ver
    /// [`crate::geometry::Kind`]), con sus numeros.
    Geometry {
        kind: crate::geometry::Kind,
        values: Vec<f64>,
    },
    /// `SharedArrayBuffer`: la misma memoria, que solo viaja dentro del grupo de agentes (la ventana
    /// y sus workers dedicados, en este proceso); fuera de el, `DataCloneError`.
    SharedBuffer(Arc<sillar_shmem::SharedMemory>),
    /// `WebAssembly.Module` o `WebAssembly.Memory` compartida (el area de WebAssembly lo entiende).
    Wasm(WasmShared),
    /// `MediaSourceHandle` transferido: su numero, con el worker de su `MediaSource` en la mitad
    /// alta. Solo vale entre ese worker y su ventana.
    MediaHandle(u64),
    /// Un dato de WebCodecs (`VideoFrame`, `AudioData`, un trozo): no sale del proceso.
    Codec(std::sync::Arc<dyn std::any::Any + Send + Sync>),
}

/// Objeto de WebAssembly que viaja en un mensaje dentro del grupo de agentes.
#[doc(hidden)] // interno de sillar-webapi
pub struct WasmShared {
    /// Solo puede llegar a un realm con `crossOriginIsolated`: una `Memory` compartida. Un `Module`
    /// (no lleva memoria) va a cualquier realm del grupo.
    pub isolated_only: bool,
    pub object: Arc<dyn std::any::Any + Send + Sync>,
}

/// Enganches del area de WebAssembly para el clonado estructurado: sacar un objeto suyo (`Ok(None)`
/// si `v` no lo es; error si no se puede clonar) y reconstruirlo en este realm. Los pone el area al
/// registrarse, una sola vez; despues no cambian.
#[derive(Clone, Copy)]
#[doc(hidden)] // interno de sillar-webapi
pub struct WasmClone {
    pub export: fn(&Cx, &mut Runtime, Value) -> Res<Option<WasmShared>>,
    pub import: fn(&Cx, &mut Runtime, WasmShared) -> Res<Value>,
}

static WASM_CLONE: std::sync::OnceLock<WasmClone> = std::sync::OnceLock::new();

/// Pone los enganches de WebAssembly (la primera vez; las siguientes no cambian nada).
#[doc(hidden)] // interno de sillar-webapi
pub fn set_wasm_clone(h: WasmClone) {
    let _ = WASM_CLONE.set(h);
}

/// Saca un `WebAssembly.Module` o `Memory` compartida; `None` si `v` no es ninguno.
pub(crate) fn wasm_export(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Option<WasmShared>> {
    match WASM_CLONE.get() {
        Some(h) => (h.export)(cx, rt, v),
        None => Ok(None),
    }
}

/// Lo reconstruye en este realm; `DataCloneError` si necesita aislamiento y este realm no lo tiene.
pub(crate) fn wasm_import(cx: &Cx, rt: &mut Runtime, w: WasmShared) -> Res<Value> {
    let refused = w.isolated_only && !cx.page.borrow().cross_origin_isolated;
    match WASM_CLONE.get() {
        Some(h) if !refused => (h.import)(cx, rt, w),
        _ => Err(dom_err(cx, rt, "DataCloneError", "The WebAssembly object could not be deserialized here.")),
    }
}

/// Como Chrome: sin aislamiento un `SharedArrayBuffer` no sale del hilo ni se clona.
pub(crate) fn not_isolated(cx: &Cx, rt: &mut Runtime) -> Value {
    dom_err(cx, rt, "DataCloneError", "SharedArrayBuffer transfer requires self.crossOriginIsolated.")
}

/// `SharedArrayBuffer` sobre una memoria que llega en un mensaje: solo en un realm aislado (el grupo
/// de agentes de quien la envio).
pub(crate) fn shared_buffer_import(cx: &Cx, rt: &mut Runtime, m: Arc<sillar_shmem::SharedMemory>) -> Res<Value> {
    if !cx.page.borrow().cross_origin_isolated {
        return Err(dom_err(cx, rt, "DataCloneError", "#<SharedArrayBuffer> could not be deserialized here."));
    }
    Ok(rt.shared_array_buffer(m, false))
}

impl Item {
    pub(crate) fn size(&self) -> usize {
        16 + match self {
            Item::Str(s) => s.len() * 2,
            Item::Bytes(b) => b.len(),
            Item::Host(HostItem::FileList(files)) => files.iter().map(|(b, ty, file)| b.resident() + ty.len() + file.as_ref().map_or(0, |f| f.0.len())).sum(),
            Item::Host(HostItem::Blob { bytes, ty, file }) => bytes.resident() + ty.len() + file.as_ref().map_or(0, |f| f.0.len()),
            Item::Host(HostItem::ImageData { rgba, .. }) => rgba.len(),
            Item::Host(HostItem::Port { pending, .. }) => pending.iter().map(|m| message_size(m)).sum(),
            Item::Host(HostItem::MediaHandle(_)) => 8,
            Item::Host(HostItem::Geometry { values, .. }) => values.len() * 8,
            Item::Host(HostItem::FileSystemHandle(b)) => b.len(),
            _ => 0,
        }
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn message_size(items: &[Item]) -> usize {
    items.iter().map(Item::size).sum()
}

/// Lo que del serializador va en JS, con las primitivas capturadas antes que la pagina: la lista de
/// transferencia de un mensaje y los objetos que solo se hacen con un constructor. El recorrido y
/// el montaje estan en [`crate::structured`].
const SER_JS: &str = r#"(function () {
'use strict';
const apply = Reflect.apply, from = Array.from, ArrayC = Array, defProp = Object.defineProperty;
const MapC = Map, mapSet = Map.prototype.set, mapHas = Map.prototype.has;
const strIncludes = String.prototype.includes, TypeErrorC = TypeError, BigIntC = BigInt;
const DomError = DOMException, QuotaError = QuotaExceededError;
function push(a, v) { defProp(a, a.length, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }); }
let kindOf = null, fail = null, classOf = null;
// La lista de transferencia, comprobada: [sus objetos, los que son flujos].
function check(transfer, streams, pre) {
  const no = msg => fail(pre + msg);
  const tset = new MapC(), tl = [], flows = [];
  const list = apply(from, ArrayC, [transfer]);
  for (let i = 0; i < list.length; i++) {
    const t = list[i];
    if (t === null || (typeof t !== 'object' && typeof t !== 'function')) {
      const inOptions = apply(strIncludes, pre, ["'structuredClone'"]) ? "Failed to read the 'transfer' property from 'StructuredSerializeOptions': " : '';
      throw new TypeErrorC(pre + inOptions + "Failed to convert value to 'object'.");
    }
    const tt = typeof t === 'object' ? classOf(t) : '';
    if (tt === 'SharedArrayBuffer') throw no('SharedArrayBuffer at index ' + i + ' is not transferable.');
    const k = tt === '' ? -1 : tt === 'ArrayBuffer' ? 0 : kindOf(t);
    if (k !== 0 && k !== 2 && k !== 4 && k !== 5) throw no('Value at index ' + i + ' does not have a transferable type.');
    if (apply(mapHas, tset, [t])) throw no('Value at index ' + i + ' is a duplicate of an earlier value.');
    // De los objetos sin datos del anfitrion solo se transfieren los `ArrayBuffer` y los flujos.
    const s = k === 0 && tt !== 'ArrayBuffer' && streams !== undefined ? streams.kind(t) : 0;
    if (s < 0) throw no('A locked stream cannot be transferred.');
    if (k === 0 && tt !== 'ArrayBuffer' && s === 0) throw no('Value at index ' + i + ' does not have a transferable type.');
    if (s > 0) push(flows, t);
    apply(mapSet, tset, [t, true]);
    push(tl, t);
  }
  return [tl, flows];
}
const make = {
  __proto__: null,
  bigint: s => BigIntC(s),
  exception: (name, message) => new DomError(message, name),
  quota: (message, q, r) => new QuotaError(message, { __proto__: null, quota: q === null ? undefined : q, requested: r === null ? undefined : r }),
  stream: (load, kind, a, b) => {
    const ports = [];
    push(ports, a);
    if (kind === 3) push(ports, b);
    return load().streamTransfer.import(kind, ports);
  },
};
return { check, make, hooks: (k, f, c) => { kindOf = k; fail = f; classOf = c; } };
})()"#;

/// Para los clonados: la clase interna de un objeto (`Runtime::builtin_class`).
pub(crate) fn class_hook(rt: &mut Runtime) -> Value {
    rt.new_function("", 1, |rt, call| rt.builtin_class(call.arg(0)).map_or(Ok(Value::UNDEFINED), |c| rt.string(c).map_err(|e| e.value)))
}

/// La ventana duena de `v` si es un objeto del anfitrion de otra del mismo runtime: solo lo
/// entienden sus tablas.
fn other_owner(cx: &Cx, rt: &Runtime, v: Value) -> Option<std::rc::Rc<Cx>> {
    rt.host_data(v)?;
    crate::blank::owner_of(cx, rt, v).map(|o| o.0)
}

/// Clase de un objeto para el serializador: 0 si es un objeto JS normal, -1 si no se puede
/// clonar, 1 serializable, 2 solo transferible (`MessagePort`), 4 y 5 los que ademas se
/// transfieren (`ImageBitmap`; `OffscreenCanvas` y `MediaSourceHandle`). Un `DOMException` (6) se
/// mira antes, en el enlace.
pub(crate) fn kind_of(cx: &Cx, rt: &Runtime, v: Value) -> i32 {
    let other = other_owner(cx, rt, v);
    let cx = other.as_deref().unwrap_or(cx);
    if cx.node_of(rt, v).is_some() {
        return -1;
    }
    let Some(d) = cx.obj_data(rt, v) else {
        return if rt.host_data(v).is_some() { -1 } else { 0 };
    };
    if crate::geometry::is_rect(cx, rt, v) {
        return 1;
    }
    let kind = match cx.s.borrow().objs.get(d) {
        Some(ObjData::FileSystemHandle | ObjData::Blob(_) | ObjData::FileList(_) | ObjData::ImageData(..)) => 1,
        Some(ObjData::Port(_)) => 2,
        Some(ObjData::Bitmap(_)) => 4,
        Some(ObjData::Offscreen(_)) => 5,
        _ => -1,
    };
    // `CryptoKey` (area de WebCrypto): serializable.
    if kind == -1 && (crate::areas::areas().crypto_key_of)(cx, rt, v).is_some() {
        return 1;
    }
    // `MediaSourceHandle` (area multimedia): solo se transfiere.
    if kind == -1 && (crate::areas::areas().media_handle_is)(cx, rt, v) {
        return 5;
    }
    match (crate::areas::areas().codec_kind)(cx, rt, v) {
        k if kind == -1 && k != 0 => k,
        _ => kind,
    }
}

/// Serializa `v` con su lista de transferencia. Los `ArrayBuffer` transferidos quedan separados.
#[doc(hidden)] // interno de sillar-webapi
pub fn serialize(cx: &Cx, rt: &mut Runtime, v: Value, transfer: Value) -> Res<Vec<Item>> {
    crate::structured::write(cx, rt, v, transfer)
}

/// Copia de un objeto serializable del anfitrion, de esta ventana o de otra del runtime, en el
/// realm activo; `None` si `v` no es ninguno. Es lo que hace un mensaje con ellos, sin mensaje.
pub(crate) fn copy_host(cx: &Cx, rt: &mut Runtime, v: Value) -> Res<Option<Value>> {
    let other = other_owner(cx, rt, v);
    let from = other.as_deref().unwrap_or(cx);
    if !matches!(kind_of(from, rt, v), 1 | 4) && !crate::geometry::is_geometry(from, rt, v)? {
        return Ok(None);
    }
    let item = host_item(from, rt, v, false)?;
    build_host(cx, rt, item).map(Some)
}

/// Saca de `v` lo que viaja de el. `cx` es la ventana que llama; el objeto puede ser de otra.
pub(crate) fn host_item(cx: &Cx, rt: &mut Runtime, v: Value, transferred: bool) -> Res<HostItem> {
    let other = other_owner(cx, rt, v);
    let cx = other.as_deref().unwrap_or(cx);
    if let Some(b) = crate::data::blob_of(cx, rt, v) {
        return Ok(HostItem::Blob { bytes: b.bytes, ty: b.ty, file: b.file });
    }
    if let Some(files) = crate::files::list_of(cx, rt, v) {
        return Ok(HostItem::FileList(files.iter().map(|b| (b.bytes.clone(), b.ty.clone(), b.file.clone())).collect()));
    }
    if let Some((kind, values)) = crate::geometry::read(cx, rt, v)? {
        return Ok(HostItem::Geometry { kind, values });
    }
    if let Some((width, height, rgba)) = crate::canvas::image_data_of(cx, rt, v)? {
        return Ok(HostItem::ImageData { width, height, rgba });
    }
    if let Some(d) = cx.obj_data(rt, v) {
        // HTML: uno contaminado no se serializa ni se transfiere, y sigue como estaba.
        if matches!(cx.s.borrow().objs.get(d), Some(ObjData::Bitmap(b)) if !b.clean && b.image.is_some()) {
            return Err(dom_err(cx, rt, "DataCloneError", "Non-origin-clean ImageBitmap cannot be cloned."));
        }
        let bm = match cx.s.borrow_mut().objs.get_mut(d) {
            Some(ObjData::Bitmap(b)) => Some((if transferred { b.image.take() } else { b.image.clone() }, b.clean)),
            _ => None,
        };
        if let Some((image, clean)) = bm {
            if image.is_none() {
                return Err(dom_err(cx, rt, "DataCloneError", "An ImageBitmap is detached and could not be cloned."));
            }
            return Ok(HostItem::Bitmap { image, clean });
        }
        if matches!(cx.s.borrow().objs.get(d), Some(ObjData::Offscreen(_))) {
            let (backend, width, height, clean, placeholder) = crate::canvas::take_offscreen(cx, rt, v)?;
            return Ok(HostItem::Offscreen { backend, width, height, clean, placeholder });
        }
    }
    if let Some(d) = port_data(cx, rt, v) {
        return transfer_port(cx, rt, v, d);
    }
    if let Some(k) = (crate::areas::areas().crypto_key_of)(cx, rt, v) {
        return Ok(HostItem::CryptoKey(k));
    }
    if (crate::areas::areas().media_handle_is)(cx, rt, v) {
        return (crate::areas::areas().media_handle_export)(cx, rt, v).map(HostItem::MediaHandle);
    }
    if let Some(data) = (crate::areas::areas().codec_export)(cx, rt, v, transferred)? {
        return Ok(HostItem::Codec(data));
    }
    if let Some(handle) = (crate::areas::areas().fs_export)(cx, rt, v)? {
        return Ok(HostItem::FileSystemHandle(handle));
    }
    Err(dom_err(cx, rt, "DataCloneError", "The object could not be cloned."))
}

fn port_data(cx: &Cx, rt: &Runtime, v: Value) -> Option<u64> {
    let d = cx.obj_data(rt, v)?;
    matches!(cx.s.borrow().objs.get(d), Some(ObjData::Port(_))).then_some(d)
}

#[doc(hidden)] // interno de sillar-webapi
pub fn new_port_id(cx: &Cx) -> u64 {
    let ctx = child(cx).map_or(0, |c| c.id) as u64;
    // La cuenta es de la ventana de arriba: sus documentos en blanco no repiten identificadores.
    let top = crate::blank::family(cx).swap_remove(0);
    let n = top.wk.next_port.get() + 1;
    top.wk.next_port.set(n);
    (ctx << 32) | (n & 0xFFFF_FFFF)
}

/// Saca un puerto de este hilo: queda cerrado aqui y su otro extremo pasa a hablar con el
/// identificador nuevo, donde quiera que acabe.
fn transfer_port(cx: &Cx, rt: &mut Runtime, v: Value, d: u64) -> Res<HostItem> {
    let (closed, remote, id) = match cx.s.borrow().objs.get(d) {
        Some(ObjData::Port(p)) => (p.closed, p.remote, p.id),
        _ => (true, None, 0),
    };
    if closed {
        return Err(dom_err(cx, rt, "DataCloneError", "A MessagePort could not be cloned because it was closed or already transferred."));
    }
    let id = if id == 0 { new_port_id(cx) } else { id };
    let peer = match remote {
        Some(p) => p,
        None => {
            let pv = cx.slot_get(rt, v, "peer")?;
            let Some(pd) = port_data(cx, rt, pv) else { return Err(dom_err(cx, rt, "DataCloneError", "The MessagePort is not entangled.")) };
            let pid = match cx.s.borrow().objs.get(pd) {
                Some(ObjData::Port(p)) if p.id != 0 => p.id,
                _ => 0,
            };
            let pid = if pid == 0 { new_port_id(cx) } else { pid };
            if let Some(ObjData::Port(p)) = cx.s.borrow_mut().objs.get_mut(pd) {
                p.id = pid;
                p.remote = Some(id);
            }
            let r = rt.root(pv);
            cx.wk.ports.borrow_mut().insert(pid, r);
            pid
        }
    };
    let queued = match cx.s.borrow_mut().objs.get_mut(d) {
        Some(ObjData::Port(p)) => {
            p.closed = true;
            p.id = id;
            std::mem::take(&mut p.queue)
        }
        _ => Vec::new(),
    };
    // Lo que ya habia llegado viaja con el puerto.
    let mut pending = Vec::with_capacity(queued.len());
    for (data, ports) in queued {
        let v = data.get(rt);
        // Los puertos que llevaba cada mensaje viajan transferidos con el.
        let held: Vec<Value> = ports.iter().map(|r| r.get(rt)).collect();
        let transfer = if held.is_empty() { Value::UNDEFINED } else { rt.array(&held)? };
        let keep = rt.root(transfer);
        let items = serialize(cx, rt, v, transfer);
        drop(keep);
        pending.push(items?);
    }
    let r = cx.wk.ports.borrow_mut().remove(&id);
    drop(r);
    cx.wk.transit.borrow_mut().insert(id, Vec::new());
    Ok(HostItem::Port { id, peer, pending })
}

/// Reconstruye un mensaje en este runtime; devuelve tambien los puertos que llegaron.
#[doc(hidden)] // interno de sillar-webapi
pub fn deserialize_ports(cx: &Cx, rt: &mut Runtime, mut items: Vec<Item>) -> Res<(Value, Vec<Value>)> {
    // Primero los objetos del navegador, con su posicion: los puertos transferidos se adoptan
    // aunque el resto del mensaje falle.
    let (mut ports, mut made, mut err) = (Vec::new(), Vec::new(), None);
    // El puerto que sigue a la etiqueta 31 es de un flujo transferido: no sale en `event.ports`.
    let mut internal = false;
    for (i, it) in items.iter_mut().enumerate() {
        let hidden = std::mem::replace(&mut internal, matches!(it, Item::Num(t) if *t == 31.0));
        if !matches!(it, Item::Host(_)) {
            continue;
        }
        let Item::Host(item) = std::mem::replace(it, Item::Undef) else { continue };
        let v = (|| -> Res<Value> {
            match item {
                HostItem::Port { id, peer, pending } => {
                    let mut queue = Vec::with_capacity(pending.len());
                    let held = take_held(cx, id);
                    for items in pending.into_iter().chain(held) {
                        let (v, held) = deserialize_ports(cx, rt, items)?;
                        queue.push((rt.root(v), held.iter().map(|p| rt.root(*p)).collect()));
                    }
                    let c = cx.c().get("MessagePort");
                    let pd = crate::eventloop::PortData { started: false, closed: false, queue, remote: Some(peer), id };
                    let o = cx.new_obj(rt, c, ObjData::Port(Box::new(pd)))?;
                    let r = rt.root(o);
                    cx.wk.ports.borrow_mut().insert(id, r);
                    if !hidden {
                        ports.push(o);
                    }
                    Ok(o)
                }
                item => build_host(cx, rt, item),
            }
        })();
        match v {
            Ok(v) => made.push((i, rt.root(v))),
            Err(e) => {
                err.get_or_insert_with(|| rt.root(e));
            }
        }
    }
    if let Some(e) = err {
        return Err(e.get(rt));
    }
    Ok((crate::structured::read(cx, rt, items, made)?, ports))
}

/// El objeto de un [`HostItem`] que no es un puerto, en el realm activo, que es el de `cx`.
fn build_host(cx: &Cx, rt: &mut Runtime, item: HostItem) -> Res<Value> {
    match item {
        HostItem::Blob { bytes, ty, file } => crate::data::new_blob(cx, rt, crate::data::BlobData { bytes, ty, file, path: None }),
        HostItem::FileList(files) => {
            let files = files.into_iter().map(|(bytes, ty, file)| crate::data::BlobData { bytes, ty, file, path: None }).collect();
            crate::files::new_list(cx, rt, files)
        }
        HostItem::ImageData { width, height, rgba } => crate::canvas::image_data_from(cx, rt, width, height, &rgba),
        HostItem::Bitmap { image, clean } => crate::canvas::bitmap_from(cx, rt, image, clean),
        HostItem::CryptoKey(k) => (crate::areas::areas().crypto_wrap_key)(cx, rt, k),
        HostItem::Geometry { kind, values } => crate::geometry::build(cx, rt, kind, &values),
        HostItem::FileSystemHandle(b) => (crate::areas::areas().fs_import)(&cx.self_rc(), rt, &b),
        HostItem::SharedBuffer(m) => shared_buffer_import(cx, rt, m),
        HostItem::Wasm(w) => wasm_import(cx, rt, w),
        HostItem::MediaHandle(h) => (crate::areas::areas().media_handle_import)(cx, rt, h),
        HostItem::Codec(data) => (crate::areas::areas().codec_import)(cx, rt, data),
        HostItem::Offscreen { backend, width, height, clean, placeholder } => {
            crate::canvas::adopt_offscreen(cx, rt, backend, width, height, clean, placeholder)
        }
        // Un puerto lo adopta `deserialize_ports`, que lo entrega aparte.
        HostItem::Port { .. } => Err(dom_err(cx, rt, "DataCloneError", "The object could not be cloned.")),
    }
}

/// Puertos de un mensaje, tambien los que van en mensajes pendientes de otros puertos.
#[doc(hidden)] // interno de sillar-webapi
pub fn port_ids(items: &[Item]) -> Vec<(u64, u64)> {
    fn add(items: &[Item], out: &mut Vec<(u64, u64)>) {
        for i in items {
            if let Item::Host(HostItem::Port { id, peer, pending }) = i {
                out.push((*id, *peer));
                for m in pending {
                    add(m, out);
                }
            }
        }
    }
    let mut out = Vec::new();
    add(items, &mut out);
    out
}

/// `postMessage` de un puerto cuyo otro extremo esta en otro hilo.
pub(crate) fn port_send(cx: &Cx, rt: &mut Runtime, target: u64, data: Value, transfer: Value) -> HostResult {
    let items = serialize(cx, rt, data, transfer)?;
    let size = message_size(&items);
    match child(cx) {
        Some(c) if c.worklet => worklet::port_up(cx, rt, &c, target, items, size),
        Some(c) => {
            wait_room(cx, &c, size)?;
            c.shared.up_bytes.fetch_add(size, Ordering::SeqCst);
            c.shared.up_count.fetch_add(1, Ordering::SeqCst);
            c.send(Up::Port(target, items, size));
        }
        None => route_port(cx, 0, target, items),
    }
    UNDEF
}

/// Lleva un mensaje de puerto a quien tenga ahora el puerto `target` (en la ventana).
#[doc(hidden)] // interno de sillar-webapi
pub fn route_port(cx: &Cx, from: u32, target: u64, items: Vec<Item>) {
    // Un puerto transferido entre una ventana y el documento en blanco de un marco suyo (en
    // cualquier sentido) esta en las tablas del otro.
    if !cx.wk.ports.borrow().contains_key(&target)
        && let Some(other) = crate::blank::family(cx).into_iter().find(|w| w.wk.ports.borrow().contains_key(&target))
    {
        return queue_port_incoming(&other, target, items);
    }
    if cx.wk.outside.borrow().contains(&target) {
        match export(cx, from, items, crate::limits::MAX_WINDOW_MESSAGE) {
            Ok((data, ports)) => cx.host().port_message(target, data, ports),
            Err(why) => cx.console(ConsoleLevel::Warn, &format!("A message to another window was dropped: {why}")),
        }
        return;
    }
    {
        let mut slot = cx.wk.parent.borrow_mut();
        let here = cx.wk.ports.borrow().contains_key(&target);
        match slot.as_mut() {
            // Sin workers, los puertos son todos de esta ventana.
            None if !here => return hold_in_transit(cx, target, items),
            None => {}
            Some(p) => {
                let Some(dest) = p.owners.get(&target).copied().or(here.then_some(0)) else { return hold_in_transit(cx, target, items) };
                for (id, peer) in port_ids(&items) {
                    p.owners.insert(id, dest);
                    p.owners.entry(peer).or_insert(from);
                }
                if dest != 0 {
                    if let Some(h) = p.workers.get(&dest).filter(|h| !h.shared.closing.load(Ordering::SeqCst)) {
                        let _ = h.down.send(Down::Port(target, items));
                    }
                    return;
                }
            }
        }
    }
    queue_port_incoming(cx, target, items);
}

/// Mensaje para un puerto que aun viaja dentro de otro (`postMessage` a la propia ventana): se
/// entregara con el. Si el puerto no viene hacia aqui, se descarta.
fn hold_in_transit(cx: &Cx, target: u64, items: Vec<Item>) {
    let holds = |w: &Cx| w.wk.transit.borrow().contains_key(&target);
    let other = (!holds(cx)).then(|| crate::blank::family(cx).into_iter().find(|w| holds(w))).flatten();
    let cx = other.as_deref().unwrap_or(cx);
    if let Some(held) = cx.wk.transit.borrow_mut().get_mut(&target).filter(|h| h.len() < MAX_HELD_MESSAGES) {
        held.push(items);
    }
}

/// Lo que se guardo para el puerto `id` mientras viajaba, en esta ventana o en la que lo mando.
fn take_held(cx: &Cx, id: u64) -> Vec<Vec<Item>> {
    let own = cx.wk.transit.borrow_mut().remove(&id);
    own.or_else(|| crate::blank::family(cx).into_iter().find_map(|w| w.wk.transit.borrow_mut().remove(&id))).unwrap_or_default()
}

const MAX_HELD_MESSAGES: usize = 4096;

/// Encola la entrega de un mensaje a un puerto de este hilo.
fn queue_port_incoming(cx: &Cx, target: u64, items: Vec<Item>) {
    let cell = RefCell::new(Some(items));
    crate::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let items = cell.borrow_mut().take().unwrap_or_default();
            port_incoming(cx, rt, target, items)
        }),
    );
}

/// Prepara un mensaje que sale hacia otra ventana (`from`: el worker que lo manda, o 0): los
/// puertos que lleva dejan de estar aqui.
#[doc(hidden)] // para sillar-webapi-frames
pub fn export(cx: &Cx, from: u32, mut items: Vec<Item>, max: usize) -> Result<crate::message::Encoded, &'static str> {
    crate::message::materialize(cx, &mut items)?;
    let (data, ports) = crate::message::encode(&items, max)?;
    moved_out(cx, from, &ports);
    Ok((data, ports))
}

/// Los puertos `ports`, que tenia `from`, se van de esta ventana.
#[doc(hidden)] // interno de sillar-webapi
pub fn moved_out(cx: &Cx, from: u32, ports: &[(u64, u64)]) {
    let mut outside = cx.wk.outside.borrow_mut();
    let mut slot = cx.wk.parent.borrow_mut();
    for &(id, peer) in ports {
        outside.insert(id);
        // Si el otro extremo tampoco esta aqui, esta ventana ya no pinta nada en el canal.
        let gone = outside.remove(&peer);
        if let Some(p) = slot.as_mut() {
            p.owners.remove(&id);
            if !gone {
                p.owners.entry(peer).or_insert(from);
            }
        }
    }
}

/// Lee un mensaje de otra ventana y anota que sus puertos llegan aqui.
#[doc(hidden)] // interno de sillar-webapi
pub fn import(cx: &Cx, data: &[u8], ports: &[(u64, u64)]) -> Option<Vec<Item>> {
    let items = crate::message::decode(data, ports)?;
    let mut outside = cx.wk.outside.borrow_mut();
    let mut slot = cx.wk.parent.borrow_mut();
    for &(id, peer) in ports {
        outside.insert(peer);
        if let Some(p) = slot.as_mut() {
            p.owners.insert(id, 0);
        }
    }
    Some(items)
}

/// Mensaje de otra ventana para el puerto `target`, que esta aqui o en un worker de esta.
#[doc(hidden)] // interno de sillar-webapi
pub fn port_from_window(cx: &Cx, target: u64, data: &[u8], ports: &[(u64, u64)]) {
    let Some(items) = import(cx, data, ports) else { return };
    route_port(cx, 0, target, items);
}

/// Se cerro un puerto de este hilo cuyo otro extremo es `peer`.
pub(crate) fn port_closed(cx: &Cx, peer: u64) {
    if cx.wk.outside.borrow_mut().remove(&peer) {
        cx.host().port_close(peer);
    }
}

/// Llega un mensaje para un puerto de este hilo.
#[doc(hidden)] // interno de sillar-webapi
pub fn port_incoming(cx: &Cx, rt: &mut Runtime, target: u64, items: Vec<Item>) -> Res<()> {
    let Some(port) = cx.wk.ports.borrow().get(&target).map(|r| r.get(rt)) else {
        // Aun puede venir dentro de un mensaje sin leer.
        hold_in_transit(cx, target, items);
        return Ok(());
    };
    let (v, ports) = match deserialize_ports(cx, rt, items) {
        Ok(x) => x,
        Err(e) if cx.is_term(e) => return Err(e),
        Err(_) => {
            crate::events::fire_at(cx, rt, port, "messageerror", false, false)?;
            return Ok(());
        }
    };
    let Some(d) = port_data(cx, rt, port) else { return Ok(()) };
    let msg = rt.root(v);
    let held: Vec<Rooted> = ports.iter().map(|p| rt.root(*p)).collect();
    let started = match cx.s.borrow_mut().objs.get_mut(d) {
        Some(ObjData::Port(p)) if !p.closed => {
            if !p.started {
                p.queue.push((msg, held));
                return Ok(());
            }
            true
        }
        _ => false,
    };
    if started {
        let v = msg.get(rt);
        crate::eventloop::deliver_message_ports(cx, rt, port, v, "", Value::NULL, &ports)?;
    }
    Ok(())
}

// ---- mensajes entre hilos ----

/// Peticion de red de un worker, sin nada atado a su runtime.
#[doc(hidden)] // interno de sillar-webapi
pub struct NetRequest {
    pub url: String,
    pub method: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub mode: String,
    pub credentials: String,
    pub cache: String,
    pub redirect: String,
    pub referrer: sillar_webapi_host::host::Referrer,
    pub integrity: String,
    pub keepalive: bool,
    pub destination: Destination,
    pub csp_src: Vec<Vec<String>>,
    pub paced: bool,
    pub priority: Priority,
    pub progress: bool,
    pub files: Vec<sillar_webapi_host::host::FileSpan>,
    pub opaque_origin: bool,
}
impl From<FetchRequest> for NetRequest {
    fn from(r: FetchRequest) -> Self {
        NetRequest {
            url: r.url,
            method: r.method,
            headers: r.headers,
            body: r.body.map(|b| b.to_vec()),
            files: r.files,
            opaque_origin: r.opaque_origin,
            mode: r.mode,
            credentials: r.credentials,
            cache: r.cache,
            redirect: r.redirect,
            referrer: r.referrer,
            integrity: r.integrity,
            keepalive: r.keepalive,
            destination: r.destination,
            csp_src: r.csp_src,
            paced: r.paced,
            priority: r.priority,
            progress: r.progress,
        }
    }
}
impl From<NetRequest> for FetchRequest {
    fn from(r: NetRequest) -> Self {
        FetchRequest {
            url: r.url,
            method: r.method,
            headers: r.headers,
            body: r.body.map(Arc::from),
            files: r.files,
            opaque_origin: r.opaque_origin,
            mode: r.mode,
            credentials: r.credentials,
            cache: r.cache,
            redirect: r.redirect,
            referrer: r.referrer,
            integrity: r.integrity,
            keepalive: r.keepalive,
            destination: r.destination,
            csp_src: r.csp_src,
            paced: r.paced,
            priority: r.priority,
            progress: r.progress,
        }
    }
}

/// Del worker a la ventana.
#[doc(hidden)] // interno de sillar-webapi
pub enum Up {
    /// Puertos que salen de este hilo dentro de un mensaje de service worker.
    Exported(Vec<(u64, u64)>),
    Fetch(u64, Box<NetRequest>),
    Abort(u64),
    /// Lo que el worker consumio del cuerpo de una de sus peticiones.
    NetRead(u64, usize),
    /// Conexiones WebSocket: la ventana las abre y reparte lo que llega.
    WsOpen(u64, crate::host::WsOpen),
    WsSend(u64, crate::host::WsData),
    WsClose(u64, Option<u16>, String),
    WsAbort(u64),
    Console(ConsoleLevel, String, String, u32),
    /// Ver [`Host::refused_import`].
    RefusedImport(String, Option<String>),
    Message(Vec<Item>, usize),
    /// Mensaje para el puerto con ese identificador.
    Port(u64, Vec<Item>, usize),
    /// Excepcion sin capturar en el worker: (mensaje, fuente, linea, columna).
    Error(String, String, u32, u32),
    /// No se pudo obtener o ejecutar el script principal.
    LoadError(String),
    /// Mensajes de IndexedDB para el navegador.
    Idb(Vec<u8>),
    /// Llamadas de Cache Storage: la ventana las reenvia contandolas con las suyas.
    Cache(Vec<u8>),
    /// Mensajes de los service workers para el navegador.
    Sw(Vec<u8>),
    /// `BroadcastChannel` y Web Locks.
    Coord(crate::host::CoordOp),
    /// De un `VideoDecoder` del worker (su numero), con los bytes que cuentan en la cola.
    Codec(u32, Box<sillar_webapi_host::codecs::CodecOp>, usize),
    /// Del `MediaSource` del worker a su elemento, con los bytes que cuentan en la cola.
    Media(Box<MediaUp>, usize),
    /// De un `AudioWorklet` a su contexto.
    Audio(Payload),
    /// Mensaje de puerto de un `AudioWorklet`, con lo que ocupa en el fondo hasta que se lee.
    WorkletPort(u64, Vec<Item>, usize, sillar_shmem::pool::Charge),
    Exited,
}

/// Lo que un `MediaSource` de un worker manda al elemento de la ventana (por su numero de
/// `MediaSourceHandle`).
#[doc(hidden)] // interno de sillar-webapi
pub enum MediaUp {
    Request(u64, crate::host::MseRequest),
    /// `setLiveSeekableRange` y `clearLiveSeekableRange`.
    Live(u64, Option<(f64, f64)>),
}

/// Lo que la ventana manda al `MediaSource` de un worker.
#[doc(hidden)] // interno de sillar-webapi
pub enum MediaDown {
    Attach(u64),
    Detach(u64),
    /// La ventana perdio el handle sin adjuntarlo.
    Drop(u64),
    /// Instante del elemento (para la expulsion por cuota).
    Time(u64, f64),
}

/// De la ventana al worker.
#[doc(hidden)] // interno de sillar-webapi
pub enum Down {
    Message(Vec<Item>),
    Port(u64, Vec<Item>),
    /// Puertos que llegan en un mensaje de service worker: lo que se les mande antes de que el
    /// mensaje se lea aqui se guarda.
    Expect(Vec<u64>),
    Head(u64, ResponseHead),
    /// Bytes enviados del cuerpo de una peticion con `progress`.
    Upload(u64, u64),
    /// Tiempos de Resource Timing de una respuesta y fin de su cuerpo.
    Timing(u64, crate::host::ResourceTiming),
    Body(u64, crate::host::BodyTiming),
    Data(u64, Vec<u8>),
    Done(u64, bool),
    /// Respuestas de IndexedDB.
    Idb(Vec<u8>),
    Cache(Vec<u8>),
    /// Corriente de los service workers.
    Sw(Vec<u8>),
    /// Otro documento se conecta a este `SharedWorker`: su puerto y el par.
    Connect(u64, u64),
    Coord(crate::host::CoordEvent),
    /// Para un `VideoDecoder` del worker.
    Codec(u32, sillar_webapi_host::codecs::CodecEvent),
    Ws(u64, crate::host::WsNotice),
    /// Una espera de `Atomics.waitAsync` del worker tiene respuesta.
    Wake,
    Media(MediaDown),
    /// La zona horaria del usuario es otra: sus cambios de hora y su nombre.
    TimeZone(Vec<(i64, i32)>, String),
    /// Del contexto de audio a su `AudioWorklet`, con lo serializado que lo acompana.
    Audio(Payload, Vec<Item>),
    Terminate,
}

/// Manda `m` a la ventana. Los bytes que lleva cuentan en la misma cola que sus mensajes: si la
/// ventana no lee, el worker espera. Un anadido mayor que toda la cola pasa cuando esta vacia.
#[doc(hidden)] // interno de sillar-webapi
pub fn media_up(cx: &Cx, m: MediaUp, bytes: usize) {
    let Some(c) = child(cx) else { return };
    let size = bytes.min(MAX_QUEUED_BYTES);
    if wait_room(cx, &c, size).is_err() {
        return;
    }
    c.shared.up_bytes.fetch_add(size, Ordering::SeqCst);
    c.shared.up_count.fetch_add(1, Ordering::SeqCst);
    c.send(Up::Media(Box::new(m), size));
}

/// Manda `m` al worker dueno del `MediaSourceHandle` `handle`. `false` si ya no esta.
#[doc(hidden)] // interno de sillar-webapi
pub fn media_down(cx: &Cx, handle: u64, m: MediaDown) -> bool {
    let worker = (handle >> 32) as u32;
    let parent = cx.wk.parent.borrow();
    let live = parent.as_ref().and_then(|p| p.workers.get(&worker)).filter(|h| !h.shared.closing.load(Ordering::SeqCst));
    live.is_some_and(|h| {
        // Un worker que no lee no acumula instantes: basta con los ultimos que ya tiene en cola.
        if matches!(m, MediaDown::Time(..)) && h.shared.media_times.fetch_add(1, Ordering::SeqCst) >= MAX_QUEUED_TIMES {
            h.shared.media_times.fetch_sub(1, Ordering::SeqCst);
            return true;
        }
        h.down.send(Down::Media(m)).is_ok()
    })
}

/// Numero de este worker (0 en la ventana).
#[doc(hidden)] // interno de sillar-webapi
pub fn own_worker_id(cx: &Cx) -> u32 {
    cx.wk.child.borrow().as_ref().map_or(0, |c| c.id)
}

/// Estado de un worker compartido entre su hilo y la ventana.
#[doc(hidden)] // interno de sillar-webapi
pub struct Shared {
    pub closing: AtomicBool,
    pub interrupt: Mutex<Option<InterruptHandle>>,
    /// Bytes de mensajes en cola hacia la ventana.
    pub up_bytes: AtomicUsize,
    pub up_count: AtomicUsize,
    /// Instantes de medios en cola hacia el worker (ver [`media_down`]).
    pub media_times: AtomicUsize,
    /// El hilo esta arrancando, ejecutando o esperando un temporizador cercano.
    pub busy: AtomicBool,
    /// Ya se aviso de mensajes descartados (`AudioWorklet`).
    dropped: AtomicBool,
    /// Vueltas del bucle de un `AudioWorklet`: quieto el sonido, no da ninguna.
    pub turns: AtomicUsize,
}
impl Shared {
    pub fn starting() -> Shared {
        Shared {
            closing: AtomicBool::new(false),
            interrupt: Mutex::new(None),
            up_bytes: AtomicUsize::new(0),
            up_count: AtomicUsize::new(0),
            media_times: AtomicUsize::new(0),
            busy: AtomicBool::new(true),
            dropped: AtomicBool::new(false),
            turns: AtomicUsize::new(0),
        }
    }

    #[doc(hidden)] // interno de sillar-webapi
    pub fn terminate(&self) {
        self.closing.store(true, Ordering::SeqCst);
        if let Ok(g) = self.interrupt.lock()
            && let Some(h) = g.as_ref()
        {
            h.interrupt();
        }
    }
}

/// Presupuesto de workers y lienzos de una pagina. Los documentos de sus marcos que viven en
/// el mismo proceso lo comparten (el integrador da el mismo a todos); lo liberan los propios
/// hilos al acabar.
#[derive(Clone, Default)]
pub struct PageBudget {
    workers: Arc<Budget>,
    pub(crate) canvas: Arc<AtomicUsize>,
}

impl PageBudget {
    /// Lo que usan ahora sus workers, en bytes.
    pub fn worker_bytes(&self) -> usize {
        self.workers.pool.used()
    }
    /// Algun documento lo sigue usando ademas de quien pregunta.
    pub fn shared(&self) -> bool {
        Arc::strong_count(&self.workers) > 1
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub struct Budget {
    pub live: AtomicUsize,
    pub pool: Arc<Pool>,
}
impl Default for Budget {
    fn default() -> Budget {
        Budget { live: AtomicUsize::new(0), pool: Arc::new(Pool::new(WORKERS_TOTAL_HEAP_BYTES)) }
    }
}

/// En un worker, cuenta en su fondo `len` bytes de fuera del monton; antes de fallar recoge lo que sobra.
pub(crate) fn hold(cx: &Cx, rt: &mut Runtime, at: usize, len: usize, alive: impl Fn() -> bool + Clone + 'static) -> Res<()> {
    if thread_pool().is_some() {
        if !hold_outside(at, len, alive.clone()) {
            rt.collect_garbage();
            cx.collect(rt);
            if !hold_outside(at, len, alive) {
                return Err(cx.range_error(rt, "Out of memory"));
            }
        }
        rt.external_pressure(len);
    }
    Ok(())
}

/// Lo que la ventana sabe de un worker.
#[doc(hidden)] // interno de sillar-webapi
pub struct Handle {
    pub down: wait::Sender<Down>,
    pub shared: Arc<Shared>,
    /// El objeto `Worker`, enraizado desde que se crea y mientras escucha eventos. Sin oyentes
    /// ni referencias se recoge y el worker sigue en marcha, como en Chrome: solo lo terminan
    /// `terminate()`, `close()`, un fallo al cargarlo o irse su documento.
    pub obj: Option<Rooted>,
    /// El objeto sin enraizar y su dato, para comprobar que sigue siendo el mismo.
    pub val: Value,
    pub data: u64,
}

/// Lado de la ventana: los workers que creo.
#[doc(hidden)] // interno de sillar-webapi
pub struct Parent {
    pub tx: Sender<(u32, Up)>,
    pub rx: Receiver<(u32, Up)>,
    pub budget: Arc<Budget>,
    /// Mensajes de los workers sin atender.
    pub pending: Arc<AtomicUsize>,
    pub services: Arc<dyn ThreadServices>,
    pub workers: HashMap<u32, Handle>,
    /// Peticion de la ventana -> (worker, peticion del worker, destino).
    pub routes: HashMap<RequestId, (u32, u64, Destination)>,
    /// Conexion WebSocket de la ventana -> (worker, conexion del worker).
    pub ws_routes: HashMap<crate::host::WsId, (u32, u64)>,
    /// Puerto -> donde esta ahora (0 es la ventana).
    pub owners: HashMap<u64, u32>,
    /// Los `VideoDecoder` abiertos de los workers.
    codecs: codec::Relayed,
    /// Workers que hablaron con IndexedDB (al terminar, el navegador cierra lo suyo).
    pub idb_users: HashSet<u32>,
    /// Workers que usaron `BroadcastChannel` o Web Locks (lo mismo).
    /// El hilo del service worker de esta pagina (si es la oculta de uno).
    pub service: Option<u32>,
    /// El del `SharedWorker`, lo mismo.
    pub shared_thread: Option<u32>,
}
impl Drop for Parent {
    fn drop(&mut self) {
        for h in self.workers.values() {
            h.shared.terminate();
            let _ = h.down.send(Down::Terminate);
        }
    }
}

/// Lado del worker: su enlace con la ventana.
#[doc(hidden)] // interno de sillar-webapi
pub struct Child {
    pub id: u32,
    /// Es el hilo de un service worker.
    pub service: bool,
    /// Es el de un `SharedWorker`.
    pub shared_worker: bool,
    /// Es el de un `AudioWorklet`.
    pub worklet: bool,
    pub up: Sender<(u32, Up)>,
    pub down: wait::Receiver<Down>,
    pub shared: Arc<Shared>,
    /// El del documento que lo creo (ver [`Workers::on_screen`]).
    pub on_screen: Arc<AtomicBool>,
    pub pending: Arc<AtomicUsize>,
    pub services: Arc<dyn ThreadServices>,
    pub next_req: Cell<u64>,
    /// Lo recibido mientras se esperaba otra cosa (`importScripts`).
    pub deferred: RefCell<VecDeque<Down>>,
    pub module: bool,
    pub name: String,
    /// `close()` ya se llamo.
    pub closing: Cell<bool>,
    /// Ya corrio el script principal: los mensajes pueden entregarse.
    pub started: Cell<bool>,
    /// El script principal de un service worker tiro una excepcion sin capturar.
    pub failed: Cell<bool>,
    /// Presupuesto de lienzos de la pagina.
    pub canvas_budget: Arc<AtomicUsize>,
    /// Ver [`Init::video`].
    pub video: Option<bool>,
    /// CSP de la respuesta del ultimo [`fetch_sync`] (la del script principal rige el worker).
    pub csp: RefCell<Vec<crate::csp::Policy>>,
    /// Si aquella respuesta fue opaca (otro origen sin CORS).
    pub opaque: std::cell::Cell<bool>,
    /// El origen del worker es opaco (`data:`, o lo creo uno que lo es).
    pub opaque_origin: bool,
    /// El referente de lo que pide el worker (ver [`Child::script_from`]).
    pub referrer: RefCell<ScriptReferrer>,
}

/// De donde sale lo que pide un worker: la URL de su script y la `Referrer-Policy` de la
/// respuesta con que llego, no las del documento que lo creo.
#[doc(hidden)] // interno de sillar-webapi
pub struct ScriptReferrer {
    /// La URL con que se pidio el script principal.
    pub asked: String,
    /// Vacia: ninguno (`blob:` y `data:`, como en Chrome).
    source: String,
    policy: String,
}

impl ScriptReferrer {
    pub fn new(url: &str) -> ScriptReferrer {
        let source = if url.starts_with("http:") || url.starts_with("https:") { url.split('#').next().unwrap_or(url) } else { "" };
        ScriptReferrer { asked: url.to_string(), source: source.to_string(), policy: String::new() }
    }
}
impl Drop for Child {
    fn drop(&mut self) {
        // El hilo acaba: ya no le queda nada.
        self.shared.busy.store(false, Ordering::SeqCst);
    }
}

impl Child {
    /// La respuesta del script principal: su URL, tras las redirecciones, y su politica.
    pub fn script_from(&self, head: &ResponseHead) {
        let mut own = self.referrer.borrow_mut();
        if !own.source.is_empty() && !head.url.is_empty() {
            own.source = head.url.split('#').next().unwrap_or("").to_string();
        }
        let policies = head.headers.iter().filter(|h| h.0.eq_ignore_ascii_case("referrer-policy")).map(|h| h.1.as_str());
        own.policy = policies.collect::<Vec<_>>().join(",");
    }

    /// Pone el referente del worker a una peticion que no dice otro. El navegador sigue sin
    /// admitir ninguno de otro origen que el del documento.
    #[doc(hidden)] // interno de sillar-webapi
    pub fn refer(&self, referrer: &mut sillar_webapi_host::host::Referrer) {
        let own = self.referrer.borrow();
        if referrer.source.is_none() {
            referrer.source = Some(own.source.clone());
        }
        if referrer.policy.is_empty() {
            referrer.policy.clone_from(&own.policy);
        }
    }

    #[doc(hidden)] // interno de sillar-webapi
    pub fn send(&self, mut m: Up) {
        // Lo que sale a la red desde un origen opaco lo dice, venga de este worker o de uno suyo.
        if self.opaque_origin {
            match &mut m {
                Up::Fetch(_, r) => r.opaque_origin = true,
                Up::WsOpen(_, r) => r.opaque_origin = true,
                _ => {}
            }
        }
        self.pending.fetch_add(1, Ordering::SeqCst);
        if self.up.send((self.id, m)).is_err() {
            self.pending.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        self.services.wake();
    }
    #[doc(hidden)] // interno de sillar-webapi
    pub fn next_id(&self) -> u64 {
        let id = self.next_req.get() + 1;
        self.next_req.set(id);
        id
    }
    #[doc(hidden)] // interno de sillar-webapi
    pub fn closing(&self) -> bool {
        self.closing.get() || self.shared.closing.load(Ordering::SeqCst)
    }
}

/// Estado de los workers en un contexto (ventana o worker).
#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Workers {
    pub parent: RefCell<Option<Parent>>,
    pub child: RefCell<Option<Rc<Child>>>,
    /// El presupuesto de CPU por tarea de la pagina (0: sin fijar).
    task_limit: Cell<Duration>,
    /// Cambios de hora de la zona del usuario, para los runtimes de los workers.
    pub time_zone: RefCell<Vec<(i64, i32)>>,
    /// Y su nombre IANA.
    pub zone: RefCell<String>,
    /// Puertos de este hilo cuyo otro extremo esta (o estuvo) en otro, por identificador.
    pub ports: RefCell<HashMap<u64, Rooted>>,
    next_port: Cell<u64>,
    /// El ultimo numero de hilo dado (el de la ventana de verdad vale para toda la familia).
    pub next_worker: Cell<u32>,
    /// Puertos que van dentro de un mensaje sin entregar, con lo que les llega mientras tanto.
    pub transit: RefCell<HashMap<u64, Vec<Vec<Item>>>>,
    /// Presupuesto que comparte con los demas documentos de su pagina.
    pub budget: RefCell<PageBudget>,
    /// El documento esta a la vista: solo entonces sus workers afinan las esperas.
    pub on_screen: Arc<AtomicBool>,
    /// Puertos que ahora estan en otra ventana: lo que se les mande sale por el integrador.
    pub outside: RefCell<HashSet<u64>>,
    /// Objetos `SharedWorker` de este documento, por su numero.
    pub clients: RefCell<HashMap<u32, Rooted>>,
    pub next_client: Cell<u32>,
}

impl Workers {
    /// El presupuesto de CPU por tarea de la pagina (10 s si no se fijo).
    #[doc(hidden)] // interno de sillar-webapi
    pub fn task_limit(&self) -> Duration {
        Some(self.task_limit.get()).filter(|d| !d.is_zero()).unwrap_or(Duration::from_secs(10))
    }
    #[doc(hidden)] // interno de sillar-webapi
    pub fn set_task_limit(&self, limit: Duration) {
        self.task_limit.set(limit);
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn child(cx: &Cx) -> Option<Rc<Child>> {
    cx.wk.child.borrow().clone()
}

/// Este contexto es un worker.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_worker(cx: &Cx) -> bool {
    cx.wk.child.borrow().is_some()
}

/// Servicios del integrador si este contexto es un worker.
#[doc(hidden)] // interno de sillar-webapi
pub fn thread_services(cx: &Cx) -> Option<Arc<dyn ThreadServices>> {
    child(cx).map(|c| c.services.clone())
}

/// Lo que el hilo necesita para arrancar.
#[doc(hidden)] // interno de sillar-webapi
pub struct Init {
    pub id: u32,
    pub url: String,
    pub name: String,
    pub module: bool,
    pub credentials: String,
    pub languages: Vec<String>,
    pub time_origin: f64,
    /// El instante de `time_origin`: el reloj del worker cuenta desde que lo crean, no desde que su
    /// hilo arranca, o `timeOrigin + performance.now()` se quedaria atras de `Date.now()`.
    pub started: Instant,
    /// El de quien lo crea (un worker dedicado esta en su mismo grupo).
    pub cross_origin_isolated: bool,
    /// El de quien lo crea: el sitio tiene bloqueados sus datos.
    pub data_blocked: bool,
    pub time_zone: Vec<(i64, i32)>,
    pub zone: String,
    /// Origen de la pagina, si no es el de su URL (marcos aislados).
    pub origin: Option<String>,
    /// Politicas de la pagina, que el worker hereda.
    pub csp: Vec<crate::csp::Policy>,
    /// Fuente ya obtenido (`blob:` y `data:`).
    pub source: Option<Vec<u8>>,
    /// Es el hilo de un service worker, con su mensaje `START`.
    pub service: Option<Vec<u8>>,
    /// Es el de un `SharedWorker`.
    pub shared_worker: bool,
    /// Es el de un `AudioWorklet`, con lo que le da `sillar-webapi-audio`.
    pub worklet: Option<Payload>,
    pub up: Sender<(u32, Up)>,
    pub down: wait::Receiver<Down>,
    /// Para despertar al propio worker cuando otro hilo atiende su `Atomics.waitAsync`.
    pub wake: wait::Sender<Down>,
    pub shared: Arc<Shared>,
    pub budget: Arc<Budget>,
    pub on_screen: Arc<AtomicBool>,
    pub pending: Arc<AtomicUsize>,
    pub services: Arc<dyn ThreadServices>,
    pub canvas_budget: Arc<AtomicUsize>,
    pub canvas_noise: bool,
    /// Si hay `VideoDecoder` (solo en un worker dedicado) y, si lo hay, si puede decodificar:
    /// en el de un marco en blanco, no.
    pub video: Option<bool>,
    /// El reloj del presupuesto de tiempo de quien lo crea (el de CPU del hilo, con el renderer).
    /// Un worker dedicado no tiene presupuesto por tarea; si algo se lo pone, mide con este reloj.
    pub budget_clock: Option<sillar_js::BudgetClock>,
}

#[doc(hidden)] // interno de sillar-webapi
pub fn new_parent(cx: &Cx, services: Arc<dyn ThreadServices>) -> Parent {
    let (tx, rx) = mpsc::channel();
    Parent {
        tx,
        rx,
        budget: cx.wk.budget.borrow().workers.clone(),
        pending: Arc::default(),
        services,
        workers: HashMap::new(),
        routes: HashMap::new(),
        ws_routes: HashMap::new(),
        owners: HashMap::new(),
        codecs: Default::default(),
        idb_users: HashSet::new(),
        service: None,
        shared_thread: None,
    }
}

/// Termina un worker: no vuelve a ejecutar nada ni a entregar eventos.
#[doc(hidden)] // interno de sillar-webapi
pub fn terminate(cx: &Cx, id: u32) {
    let (obj, aborts) = {
        let mut slot = cx.wk.parent.borrow_mut();
        let Some(p) = slot.as_mut() else { return };
        let Some(h) = p.workers.get_mut(&id) else { return };
        h.shared.terminate();
        let _ = h.down.send(Down::Terminate);
        let obj = h.obj.take();
        let aborts: Vec<RequestId> = p.routes.iter().filter(|(_, r)| r.0 == id).map(|(k, _)| *k).collect();
        for a in &aborts {
            p.routes.remove(a);
        }
        let socks: Vec<crate::host::WsId> = p.ws_routes.iter().filter(|(_, r)| r.0 == id).map(|(k, _)| *k).collect();
        for s in &socks {
            p.ws_routes.remove(s);
        }
        (obj, (aborts, socks))
    };
    for a in aborts.0 {
        cx.host().abort_fetch(a);
    }
    for s in aborts.1 {
        cx.host().ws_abort(s);
    }
    drop(obj);
    (crate::areas::areas().media_gone)(cx, id);
}

/// El numero de un hilo nuevo de `cx`: distinto en toda la familia de ventanas, porque con el
/// habla el navegador de cada uno (su red, sus bases y sus caches).
#[doc(hidden)] // interno de sillar-webapi
pub fn next_worker(cx: &Cx) -> u32 {
    let top = crate::blank::root(cx);
    let id = top.wk.next_worker.get().wrapping_add(1).max(1);
    top.wk.next_worker.set(id);
    id
}

/// El documento en blanco `cx` sale de su marco: sus workers terminan y el navegador cierra las
/// bases que tuvieran abiertas (ya no se atiende lo que digan).
pub(crate) fn retire(cx: &Cx) {
    let users: Vec<u32> = cx.wk.parent.borrow_mut().as_mut().map_or_else(Vec::new, |p| p.idb_users.drain().collect());
    terminate_all(cx);
    for id in users {
        let mut gone = Vec::new();
        sillar_idb::tlv::frame(&sillar_idb::Item::List(vec![sillar_idb::Item::Num(f64::from(sillar_idb::engine::op::GONE))]), &mut gone);
        cx.host().idb_send(id, gone);
    }
}

/// Termina todos los workers de un documento que se retira.
pub(crate) fn terminate_all(cx: &Cx) {
    let ids: Vec<u32> = cx.wk.parent.borrow().as_ref().map_or_else(Vec::new, |p| p.workers.keys().copied().collect());
    for id in ids {
        terminate(cx, id);
    }
}

/// Este contexto es un worker que se esta cerrando (no hay que avisar de la interrupcion).
#[doc(hidden)] // interno de sillar-webapi
pub fn closing(cx: &Cx) -> bool {
    child(cx).is_some_and(|c| c.closing())
}

/// El GC recogio objetos: de los `Worker` que hubiera entre ellos se olvida el objeto (su dato
/// puede pasar a otro), no el worker.
pub(crate) fn finalized(cx: &Cx, data: &[u64]) {
    let mut slot = cx.wk.parent.borrow_mut();
    let Some(p) = slot.as_mut() else { return };
    for h in p.workers.values_mut().filter(|h| h.obj.is_none() && data.contains(&h.data)) {
        h.val = Value::UNDEFINED;
    }
}
/// Aviso, en el documento dueno, de una redireccion de un worker que corto el navegador.
#[doc(hidden)] // interno de sillar-webapi
pub fn report_blocked(cx: &Cx, id: RequestId, blocked: &str, requested: &str) {
    let dest = cx.wk.parent.borrow().as_ref().and_then(|p| p.routes.get(&id)).map(|r| r.2);
    if let Some((directive, names)) = dest.map(sillar_webapi_host::csp::destination_directive) {
        crate::csp::report_blocked_as(cx, blocked, requested, directive, names);
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub use crate::host::BlockingResponse;

/// Peticion que bloquea el hilo del worker hasta que termina, como pide `XMLHttpRequest` sincrono.
/// Solo espera en el canal propio del worker (la ventana sigue a lo suyo) y como mucho `limit`;
/// lo demas que llegue mientras tanto queda para el bucle de eventos. En la ventana es el
/// integrador quien para el hilo (ver `Host::fetch_blocking`).
#[doc(hidden)] // interno de sillar-webapi
pub fn fetch_blocking(cx: &Cx, mut request: crate::host::FetchRequest, limit: Duration, max_bytes: usize) -> Option<BlockingResponse> {
    let Some(child) = child(cx) else { return cx.host().fetch_blocking(request, limit, max_bytes) };
    child.refer(&mut request.referrer);
    let id = child.next_id();
    child.send(Up::Fetch(id, Box::new(request.into())));
    let end = std::time::Instant::now() + limit;
    let mut out = BlockingResponse::default();
    loop {
        let now = std::time::Instant::now();
        if child.closing() || now >= end {
            out.timed_out = now >= end;
            child.send(Up::Abort(id));
            return Some(out);
        }
        let m = match child.down.recv_timeout((end - now).min(Duration::from_millis(200)), false) {
            Ok(m) => m,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Some(out),
        };
        match m {
            Down::Head(i, h) if i == id => out.head = Some(h),
            Down::Data(i, d) if i == id => {
                if out.body.len() + d.len() > max_bytes {
                    child.send(Up::Abort(id));
                    out.body.clear();
                    return Some(out);
                }
                out.body.extend_from_slice(&d);
            }
            Down::Done(i, ok) if i == id => {
                out.ok = ok && out.head.is_some();
                return Some(out);
            }
            Down::Terminate => {
                child.shared.closing.store(true, Ordering::SeqCst);
                return Some(out);
            }
            other => child.deferred.borrow_mut().push_back(other),
        }
    }
}

/// No se pudo cargar el script principal de un worker de modulo.
#[doc(hidden)] // interno de sillar-webapi
pub fn load_failed(cx: &Cx, msg: &str) {
    if let Some(c) = child(cx) {
        c.send(Up::LoadError(msg.to_string()));
        c.closing.set(true);
    }
}

/// Este contexto es el hilo de un `SharedWorker`.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_shared_worker(cx: &Cx) -> bool {
    child(cx).is_some_and(|c| c.shared_worker)
}

/// Excepcion sin capturar en un worker: sube a la ventana. Devuelve si este contexto es un worker.
pub(crate) fn forward_error(cx: &Cx, message: &str, source: &str, line: u32, col: u32) -> bool {
    match child(cx) {
        // Sin objeto `Worker` que lo oiga: a la consola, como Chrome.
        Some(c) if c.worklet => {
            c.send(Up::Console(ConsoleLevel::Error, message.to_string(), source.to_string(), line));
            true
        }
        Some(c) => {
            c.send(Up::Error(message.to_string(), source.to_string(), line, col));
            true
        }
        None => false,
    }
}

/// Si la ventana no lee, el worker espera (sin dejar de poder terminarse).
#[doc(hidden)] // interno de sillar-webapi
pub fn wait_room(cx: &Cx, c: &Child, size: usize) -> Res<()> {
    while c.shared.up_bytes.load(Ordering::SeqCst) + size > MAX_QUEUED_BYTES || c.shared.up_count.load(Ordering::SeqCst) >= MAX_QUEUED_MESSAGES {
        if c.closing() {
            cx.terminated.set(true);
            return Err(cx.hp().terminate);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Ok(())
}

/// Interfaces que solo existen en los workers.
const WORKER_ONLY: &[&str] =
    &["WorkerGlobalScope", "DedicatedWorkerGlobalScope", "SharedWorkerGlobalScope", "WorkerNavigator", "WorkerLocation", "FileReaderSync"];

/// Ayudantes del serializador; en la ventana, ademas, se ocultan las interfaces de los workers.
pub(crate) fn install(cx: &Rc<Cx>, rt: &mut Runtime, worker: bool) -> Res<()> {
    let h = rt.eval_internal(SER_JS, "sillar:clone").map_err(|e| cx.jerr(e))?;
    for (k, name) in [("check", "wCheck"), ("make", "wMake")] {
        let v = get(cx, rt, h, k)?;
        cx.set_misc(rt, name, v);
    }
    let c1 = cx.clone();
    let kind = rt.new_function("", 1, move |rt, call| Ok(Value::number(f64::from(kind_of(&c1, rt, call.arg(0))))));
    let c2 = cx.clone();
    let fail = rt.new_function("", 1, move |rt, call| {
        let m = rt.value_to_string(call.arg(0)).unwrap_or_default();
        Ok(dom_err(&c2, rt, "DataCloneError", &m))
    });
    let hooks = get(cx, rt, h, "hooks")?;
    let class = class_hook(rt);
    call(cx, rt, hooks, Value::UNDEFINED, &[kind, fail, class])?;
    if !worker {
        let g = rt.global_object();
        for n in WORKER_ONLY {
            rt.delete_property(g, n).map_err(|e| cx.jerr(e))?;
        }
    }
    Ok(())
}

/// Todos los nombres propios (cadenas) del global, enumerables o no.
#[doc(hidden)] // interno de sillar-webapi
pub fn global_names(rt: &mut Runtime) -> Result<Vec<String>, sillar_js::JsError> {
    let a = rt.eval_internal("Object.getOwnPropertyNames(globalThis)", "sillar:names")?;
    let keep = rt.root(a);
    let n = rt.get_property(a, "length")?.as_number().unwrap_or(0.0) as u32;
    let mut out = Vec::with_capacity(n as usize);
    for i in 0..n {
        let v = rt.get_index(a, i)?;
        out.push(rt.value_to_string(v)?);
    }
    drop(keep);
    Ok(out)
}
