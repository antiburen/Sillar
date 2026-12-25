//! WebCodecs para scripts: los datos (`VideoFrame`, `AudioData`, `EncodedVideoChunk`,
//! `EncodedAudioChunk` y `VideoColorSpace`) y los decodificadores de imagenes (`ImageDecoder`, en
//! `image`), de audio (`AudioDecoder`, en `audio_decoder`, con sus codecs en `audio_codec`) y de
//! video (`VideoDecoder`, en `video_decoder`, que pide al integrador que decodifique). Todavia no
//! hay codificadores.
//!
//! Todo lo que llega es hostil: los tamanos se comprueban con aritmetica comprobada antes de
//! reservar, las opciones se leen enteras antes de tocar ningun bufer (un `valueOf` puede
//! separarlo o encogerlo) y la memoria de fuera del monton tiene topes (ver `memory`).
//!
//! Un fotograma es ademas una fuente de imagen del lienzo y de WebGL (ver `source`) y, como los
//! demas datos, se clona y viaja entre una ventana y sus workers sin copiar sus bytes (ver
//! `transfer`).
//!
//! Interno de rsm-webapi, que registra sus clases y lo engancha.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod audio;
mod audio_codec;
mod audio_decoder;
mod chunk;
mod color;
mod frame;
mod image;
mod layout;
mod memory;
mod source;
mod transfer;
mod video_decoder;

pub use memory::{holding, released};
pub use source::image_of;
pub use transfer::{export, import, kind};

use rsm_js::{CallInfo, Rooted, Runtime, Value};
use rsm_webapi_core::bind::*;
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::obj::ObjData;
use rsm_webapi_core::{CanvasWork, Job};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

/// Registra las clases de WebCodecs de una ventana o un worker.
#[doc(hidden)] // interno de rsm-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    color::register(cx, rt, reg);
    chunk::register(cx, rt, reg);
    audio::register(cx, rt, reg);
    frame::register(cx, rt, reg);
    image::register(cx, rt, reg);
    audio_decoder::register(cx, rt, reg);
    video_decoder::register(cx, rt, reg);
    Ok(())
}

/// Fuera de un contexto seguro los decodificadores no existen, ni `VideoDecoder` sin un
/// integrador que decodifique.
#[doc(hidden)] // interno de rsm-webapi
pub fn hide_if_insecure(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if !rsm_webapi_core::page::secure_context(cx) {
        let global = rt.global_object();
        for name in ["AudioDecoder", "ImageDecoder", "ImageTrack", "ImageTrackList"] {
            rt.delete_property(global, name).map_err(|e| cx.jerr(e))?;
        }
    }
    if !rsm_webapi_core::page::secure_context(cx) || !cx.host().video_codecs() {
        let global = rt.global_object();
        rt.delete_property(global, "VideoDecoder").map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// Lo que un documento tiene a medias en otros hilos.
#[derive(Default)]
struct Jobs {
    next: u32,
    /// Los trabajos mandados, por su numero, con su decodificador.
    list: Vec<(u32, Rooted)>,
    /// Los decodificadores que esperan a que quede memoria.
    stalled: Vec<Rooted>,
    /// Los `VideoDecoder` abiertos en el integrador, por su numero.
    video: Vec<(u32, Rooted)>,
}

/// Como en Chrome, un constructor que pide un argumento lo dice en su `length`.
fn needs_argument(mut class: Cls) -> Cls {
    class.b = class.b.constructor_length(1);
    class
}

fn with_jobs<R>(cx: &Cx, rt: &mut Runtime, f: impl FnOnce(&mut Jobs) -> R) -> Res<Option<R>> {
    let mut holder = cx.misc(rt, "codecJobs");
    if holder.is_undefined() {
        holder = cx.new_obj(rt, cx.c().get("VideoColorSpace"), ObjData::area_new(Jobs::default()))?;
        cx.set_misc(rt, "codecJobs", holder);
    }
    let Some(d) = cx.obj_data(rt, holder) else { return Ok(None) };
    Ok(cx.s.borrow_mut().objs.get_mut(d).and_then(ObjData::area_mut::<Jobs>).map(f))
}

/// Manda `job`, que retiene `bytes`, a otro hilo para `object`. `Err`: no se puede (un worker, un
/// marco en blanco o demasiado pendiente) y lo hace quien llama.
fn send(cx: &Cx, rt: &mut Runtime, object: Value, bytes: usize, job: Job) -> Res<Result<(), Job>> {
    let held = rt.root(object);
    let id = with_jobs(cx, rt, |j| {
        j.next = j.next.wrapping_add(1);
        j.next
    })?
    .unwrap_or_default();
    let run = CanvasWork::Run { bytes, job };
    // Un marco en blanco no tiene a quien volver.
    let sent = if rsm_webapi_core::blank::is_blank_frame(cx) { Err(run) } else { cx.host().offload(id, run) };
    match sent {
        Ok(()) => {
            with_jobs(cx, rt, |j| j.list.push((id, held)))?;
            Ok(Ok(()))
        }
        Err(CanvasWork::Run { job, .. }) => Ok(Err(job)),
        // El integrador devuelve lo que se le dio.
        Err(_) => Ok(Ok(())),
    }
}

/// Llega una novedad del decodificador de video `decoder` del integrador.
#[doc(hidden)] // interno de rsm-webapi
pub fn codec_event(cx: &Cx, rt: &mut Runtime, decoder: u32, event: rsm_webapi_host::codecs::CodecEvent) -> Res<()> {
    video_decoder::event(cx, rt, decoder, event)
}

/// Si el documento tiene algun `VideoDecoder` abierto en el integrador.
#[doc(hidden)] // interno de rsm-webapi
pub fn busy(cx: &Cx, rt: &Runtime) -> bool {
    let holder = cx.misc(rt, "codecJobs");
    let Some(d) = cx.obj_data(rt, holder) else { return false };
    cx.s.borrow().objs.get(d).and_then(|o| o.area::<Jobs>()).is_some_and(|j| !j.video.is_empty())
}

/// Llega lo que hizo otro hilo.
#[doc(hidden)] // interno de rsm-webapi
pub fn offloaded(cx: &Cx, rt: &mut Runtime, id: u32, out: Box<dyn Any + Send>) -> Res<()> {
    let found = with_jobs(cx, rt, |j| j.list.iter().position(|x| x.0 == id).map(|i| j.list.remove(i).1))?;
    let Some(object) = found.flatten() else { return Ok(()) };
    match image::arrived(cx, rt, &object, out)? {
        Ok(()) => Ok(()),
        Err(out) => audio_decoder::arrived(cx, rt, &object, out),
    }
}

thread_local! {
    static MADE: Cell<u64> = const { Cell::new(0) };
}

/// Fotogramas y tramas descomprimidos en este hilo desde que nacio. Para las pruebas: cuenta lo que
/// hace un trabajo que ya no se espera.
#[doc(hidden)]
pub fn frames_made() -> u64 {
    MADE.get()
}

fn made() {
    MADE.set(MADE.get() + 1);
}

/// El estado de `v` si es un objeto de la clase cuyo estado es `T` (se copia: son referencias).
fn peek<T: Any + Clone>(cx: &Cx, rt: &Runtime, v: Value) -> Option<T> {
    let d = cx.obj_data(rt, v)?;
    cx.s.borrow().objs.get(d)?.area::<T>().cloned()
}

/// Como [`peek`] para `this`: si no lo es, `Illegal invocation`.
fn this<T: Any + Clone>(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<T> {
    match peek(cx, rt, call.this) {
        Some(s) => Ok(s),
        None => Err(cx.type_error(rt, "Illegal invocation")),
    }
}

/// Cambia el estado de `this` (ya comprobado con [`this`]).
fn update<T: Any>(cx: &Cx, rt: &Runtime, v: Value, f: impl FnOnce(&mut T)) {
    if let Some(d) = cx.obj_data(rt, v)
        && let Some(s) = cx.s.borrow_mut().objs.get_mut(d).and_then(|o| o.area_mut::<T>())
    {
        f(s);
    }
}

/// Un argumento que es un diccionario: `undefined` y `null` valen por uno vacio.
fn dictionary(cx: &Cx, rt: &mut Runtime, v: Value, what: &str, name: &str) -> Res<Value> {
    if v.is_object() {
        return Ok(v);
    }
    if v.is_undefined() || v.is_null() {
        return Ok(Value::UNDEFINED);
    }
    Err(cx.type_error(rt, &format!("Failed to {what}: The provided value is not of type '{name}'.")))
}

fn missing(cx: &Cx, rt: &mut Runtime, what: &str, dict: &str, member: &str) -> Value {
    cx.type_error(rt, &format!("Failed to {what}: Failed to read the '{member}' property from '{dict}': Required member is undefined."))
}

/// Un entero con `[EnforceRange]`: finito y dentro de `min..=max` tras truncar.
fn enforce(cx: &Cx, rt: &mut Runtime, v: Value, min: f64, max: f64, what: &str, member: &str) -> Res<f64> {
    let n = to_num(cx, rt, v)?;
    let t = n.trunc();
    if !n.is_finite() || t < min || t > max {
        return Err(cx.type_error(rt, &format!("Failed to {what}: Failed to read the '{member}' property: Value is outside the value range.")));
    }
    Ok(t)
}

/// El mayor entero que un numero de JS guarda exacto.
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;

/// Un valor de enumeracion IDL de `list`.
fn choice(cx: &Cx, rt: &mut Runtime, v: Value, list: &[&'static str], what: &str, ty: &str) -> Res<&'static str> {
    let s = to_str(cx, rt, v)?;
    match list.iter().find(|x| **x == s) {
        Some(x) => Ok(x),
        None => Err(cx.type_error(rt, &format!("Failed to {what}: The provided value '{s}' is not a valid enum value of type {ty}."))),
    }
}

/// `DOMRectReadOnly` nuevo con esas medidas.
fn rect(cx: &Cx, rt: &mut Runtime, x: u32, y: u32, w: u32, h: u32) -> Res<Value> {
    let o = cx.new_obj(rt, cx.c().get("DOMRectReadOnly"), rsm_webapi_core::obj::ObjData::Plain)?;
    for (k, n) in [("x", x), ("y", y), ("w", w), ("h", h)] {
        cx.slot_set(rt, o, k, Value::number(f64::from(n)))?;
    }
    Ok(o)
}

/// Un `BufferSource`, compartido o no, aunque este separado.
fn is_buffer(rt: &Runtime, v: Value) -> bool {
    rt.is_buffer_source(v) || rt.is_shared_source(v)
}

/// Escribe con `fill` en los primeros `size` bytes de `dest`, un `[AllowShared] BufferSource`;
/// `false`, sin escribir, si no caben. En memoria compartida se rellena una copia de lo que hay (lo
/// que `fill` no toca queda igual) y se escribe entera.
fn write_into(rt: &mut Runtime, dest: Value, size: usize, fill: impl FnOnce(&mut [u8])) -> bool {
    if let Some(d) = rt.buffer_bytes_mut(dest) {
        return d.get_mut(..size).map(fill).is_some();
    }
    if !rt.is_shared_source(dest) || rt.allow_shared_len(dest).is_none_or(|n| n < size) {
        return false;
    }
    let Some(mut copy) = rt.allow_shared_range(dest, 0, size).map(std::borrow::Cow::into_owned) else { return false };
    fill(&mut copy);
    rt.allow_shared_write(dest, 0, &copy)
}

/// Los `ArrayBuffer` de `transfer`, comprobados: se separan con [`detach`] cuando todo ha ido bien.
fn transfer_list(cx: &Cx, rt: &mut Runtime, init: Value, what: &str) -> Res<Option<rsm_js::Rooted>> {
    let v = dict_get(cx, rt, init, "transfer")?;
    if v.is_undefined() {
        return Ok(None);
    }
    let list = list_from(cx, rt, v, MAX_TRANSFER)?;
    for (i, b) in list.iter().enumerate() {
        if !rt.is_buffer_source(*b) || rt.typed_array_type(*b).is_some() {
            return Err(cx.type_error(rt, &format!("Failed to {what}: The provided value is not of type 'ArrayBuffer'.")));
        }
        if rt.allow_shared_len(*b).is_none() {
            return Err(rsm_webapi_core::exc::dom_err(
                cx,
                rt,
                "DataCloneError",
                &format!("Failed to {what}: An ArrayBuffer is detached and could not be transferred."),
            ));
        }
        if list[..i].contains(b) {
            return Err(rsm_webapi_core::exc::dom_err(cx, rt, "DataCloneError", &format!("Failed to {what}: Duplicate ArrayBuffer in transfer.")));
        }
    }
    let a = array(rt, &list)?;
    Ok(Some(rt.root(a)))
}

const MAX_TRANSFER: usize = 256;

fn detach(rt: &mut Runtime, list: Option<rsm_js::Rooted>) {
    let Some(list) = list else { return };
    for i in 0..MAX_TRANSFER as u32 {
        let v = list.get(rt);
        match rt.get_index(v, i) {
            Ok(b) if b.is_object() => drop(rt.detach_array_buffer(b)),
            _ => break,
        }
    }
}
