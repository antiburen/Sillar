//! Los datos de WebCodecs para scripts: `VideoFrame`, `AudioData`, `EncodedVideoChunk`,
//! `EncodedAudioChunk` y `VideoColorSpace`. Los decodificadores que los usan estan en
//! `sillar-webapi-decoders`.
//!
//! Todo lo que llega es hostil: los tamanos se comprueban con aritmetica comprobada antes de
//! reservar, las opciones se leen enteras antes de tocar ningun bufer (un `valueOf` puede
//! separarlo o encogerlo) y la memoria de fuera del monton tiene topes (ver `memory`).
//!
//! Un fotograma es ademas una fuente de imagen del lienzo y de WebGL (ver `source`) y, como los
//! demas datos, se clona y viaja entre una ventana y sus workers sin copiar sus bytes (ver
//! `transfer`).
//!
//! Interno de sillar-webapi, que registra sus clases y lo engancha, y de sillar-webapi-decoders.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

#[doc(hidden)] // interno de sillar-webapi-decoders
pub mod audio;
#[doc(hidden)] // interno de sillar-webapi-decoders
pub mod chunk;
#[doc(hidden)] // interno de sillar-webapi-decoders
pub mod color;
#[doc(hidden)] // interno de sillar-webapi-decoders
pub mod frame;
#[doc(hidden)] // interno de sillar-webapi-decoders
pub mod layout;
#[doc(hidden)] // interno de sillar-webapi-decoders
pub mod memory;
mod source;
mod transfer;

pub use memory::{holding, released};
pub use source::image_of;
pub use transfer::{export, import, kind};

use sillar_js::{CallInfo, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use std::any::Any;
use std::rc::Rc;

/// Registra las clases de WebCodecs de una ventana o un worker.
#[doc(hidden)] // interno de sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    color::register(cx, rt, reg);
    chunk::register(cx, rt, reg);
    audio::register(cx, rt, reg);
    frame::register(cx, rt, reg);
    Ok(())
}

/// Como en Chrome, un constructor que pide un argumento lo dice en su `length`.
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn needs_argument(mut class: Cls) -> Cls {
    class.b = class.b.constructor_length(1);
    class
}

/// El estado de `v` si es un objeto de la clase cuyo estado es `T` (se copia: son referencias).
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn peek<T: Any + Clone>(cx: &Cx, rt: &Runtime, v: Value) -> Option<T> {
    let d = cx.obj_data(rt, v)?;
    cx.s.borrow().objs.get(d)?.area::<T>().cloned()
}

/// Como [`peek`] para `this`: si no lo es, `Illegal invocation`.
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn this<T: Any + Clone>(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<T> {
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
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn dictionary(cx: &Cx, rt: &mut Runtime, v: Value, what: &str, name: &str) -> Res<Value> {
    if v.is_object() {
        return Ok(v);
    }
    if v.is_undefined() || v.is_null() {
        return Ok(Value::UNDEFINED);
    }
    Err(cx.type_error(rt, &format!("Failed to {what}: The provided value is not of type '{name}'.")))
}

#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn missing(cx: &Cx, rt: &mut Runtime, what: &str, dict: &str, member: &str) -> Value {
    cx.type_error(rt, &format!("Failed to {what}: Failed to read the '{member}' property from '{dict}': Required member is undefined."))
}

/// Un entero con `[EnforceRange]`: finito y dentro de `min..=max` tras truncar.
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn enforce(cx: &Cx, rt: &mut Runtime, v: Value, min: f64, max: f64, what: &str, member: &str) -> Res<f64> {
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
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn choice(cx: &Cx, rt: &mut Runtime, v: Value, list: &[&'static str], what: &str, ty: &str) -> Res<&'static str> {
    let s = to_str(cx, rt, v)?;
    match list.iter().find(|x| **x == s) {
        Some(x) => Ok(x),
        None => Err(cx.type_error(rt, &format!("Failed to {what}: The provided value '{s}' is not a valid enum value of type {ty}."))),
    }
}

/// `DOMRectReadOnly` nuevo con esas medidas.
fn rect(cx: &Cx, rt: &mut Runtime, x: u32, y: u32, w: u32, h: u32) -> Res<Value> {
    let o = cx.new_obj(rt, cx.c().get("DOMRectReadOnly"), sillar_webapi_core::obj::ObjData::Plain)?;
    for (k, n) in [("x", x), ("y", y), ("w", w), ("h", h)] {
        cx.slot_set(rt, o, k, Value::number(f64::from(n)))?;
    }
    Ok(o)
}

/// Un `BufferSource`, compartido o no, aunque este separado.
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn is_buffer(rt: &Runtime, v: Value) -> bool {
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
#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn transfer_list(cx: &Cx, rt: &mut Runtime, init: Value, what: &str) -> Res<Option<sillar_js::Rooted>> {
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
            return Err(sillar_webapi_core::exc::dom_err(
                cx,
                rt,
                "DataCloneError",
                &format!("Failed to {what}: An ArrayBuffer is detached and could not be transferred."),
            ));
        }
        if list[..i].contains(b) {
            return Err(sillar_webapi_core::exc::dom_err(cx, rt, "DataCloneError", &format!("Failed to {what}: Duplicate ArrayBuffer in transfer.")));
        }
    }
    let a = array(rt, &list)?;
    Ok(Some(rt.root(a)))
}

const MAX_TRANSFER: usize = 256;

#[doc(hidden)] // interno de sillar-webapi-decoders
pub fn detach(rt: &mut Runtime, list: Option<sillar_js::Rooted>) {
    let Some(list) = list else { return };
    for i in 0..MAX_TRANSFER as u32 {
        let v = list.get(rt);
        match rt.get_index(v, i) {
            Ok(b) if b.is_object() => drop(rt.detach_array_buffer(b)),
            _ => break,
        }
    }
}
