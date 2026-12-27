//! Clonado y transferencia de los datos de WebCodecs dentro del proceso: a otra pila de la misma
//! ventana o a un worker y de vuelta. Viaja la referencia a los bytes, nunca los bytes, que siguen
//! contando para el documento que los creo mientras estan en camino. Fuera del proceso no salen.

use crate::audio::Audio;
use crate::chunk::Chunk;
use crate::frame::Frame;
use sillar_js::{Runtime, Value};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use std::any::Any;
use std::sync::Arc;

type Carried = Arc<dyn Any + Send + Sync>;

/// La clase de `v` para el serializador (ver `worker::kind_of`): 4 si se clona y se transfiere
/// (`VideoFrame`, `AudioData`), 1 si solo se clona (los trozos) y 0 si no es de aqui.
#[doc(hidden)] // interno de sillar-webapi
pub fn kind(cx: &Cx, rt: &Runtime, v: Value) -> i32 {
    if crate::peek::<Frame>(cx, rt, v).is_some() || crate::peek::<Audio>(cx, rt, v).is_some() {
        4
    } else if crate::peek::<Chunk>(cx, rt, v).is_some() {
        1
    } else {
        0
    }
}

/// Lo que viaja de `v`; `None` si no es de aqui. Con `transferred`, el original queda cerrado.
#[doc(hidden)] // interno de sillar-webapi
pub fn export(cx: &Cx, rt: &mut Runtime, v: Value, transferred: bool) -> Res<Option<Carried>> {
    if let Some(mut f) = crate::peek::<Frame>(cx, rt, v) {
        if f.pixels.is_none() {
            return Err(dom_err(cx, rt, "DataCloneError", "A VideoFrame is closed and could not be cloned."));
        }
        // La imagen para el lienzo la hace quien lo dibuje.
        f.drawn = None;
        if transferred {
            crate::update::<Frame>(cx, rt, v, Frame::close);
        }
        return Ok(Some(Arc::new(f)));
    }
    if let Some(a) = crate::peek::<Audio>(cx, rt, v) {
        if a.samples.is_none() {
            return Err(dom_err(cx, rt, "DataCloneError", "An AudioData is closed and could not be cloned."));
        }
        if transferred {
            crate::update::<Audio>(cx, rt, v, |a| a.samples = None);
        }
        return Ok(Some(Arc::new(a)));
    }
    Ok(crate::peek::<Chunk>(cx, rt, v).map(|c| Arc::new(c) as Carried))
}

/// El objeto de lo que llega.
#[doc(hidden)] // interno de sillar-webapi
pub fn import(cx: &Cx, rt: &mut Runtime, carried: Carried) -> Res<Value> {
    let (name, data) = if let Some(f) = carried.downcast_ref::<Frame>() {
        ("VideoFrame", ObjData::area_new(f.clone()))
    } else if let Some(a) = carried.downcast_ref::<Audio>() {
        ("AudioData", ObjData::area_new(a.clone()))
    } else if let Some(c) = carried.downcast_ref::<Chunk>() {
        (Chunk::interface(c.video), ObjData::area_new(c.clone()))
    } else {
        return Err(dom_err(cx, rt, "DataCloneError", "The object could not be cloned."));
    };
    cx.new_obj(rt, cx.c().get(name), data)
}
