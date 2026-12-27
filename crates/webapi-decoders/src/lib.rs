//! Los decodificadores de WebCodecs para scripts: `ImageDecoder` (en `image`), `AudioDecoder` (en
//! `audio_decoder`, con sus codecs en `audio_codec`) y `VideoDecoder` (en `video_decoder`, que pide
//! al integrador que decodifique). Los datos que reciben y dan son de `sillar-webapi-codecs`. Todavia
//! no hay codificadores.
//!
//! Interno de sillar-webapi, que registra sus clases y lo engancha.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod audio_codec;
mod audio_decoder;
mod image;
mod video_decoder;

pub use audio_decoder::wake;

use sillar_js::{Rooted, Runtime, Value};
use sillar_webapi_codecs::{audio, chunk, color, frame, layout, memory};
use sillar_webapi_codecs::{choice, detach, dictionary, enforce, is_buffer, missing, needs_argument, peek, this, transfer_list};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_core::{CanvasWork, Job};
use std::any::Any;
use std::cell::Cell;
use std::rc::Rc;

/// Registra los decodificadores de una ventana o un worker (tras los datos de `sillar-webapi-codecs`).
#[doc(hidden)] // interno de sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) -> Res<()> {
    image::register(cx, rt, reg);
    audio_decoder::register(cx, rt, reg);
    video_decoder::register(cx, rt, reg);
    Ok(())
}

/// Fuera de un contexto seguro los decodificadores no existen, ni `VideoDecoder` sin un
/// integrador que decodifique.
#[doc(hidden)] // interno de sillar-webapi
pub fn hide_if_insecure(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if !sillar_webapi_core::page::secure_context(cx) {
        let global = rt.global_object();
        for name in ["AudioDecoder", "ImageDecoder", "ImageTrack", "ImageTrackList"] {
            rt.delete_property(global, name).map_err(|e| cx.jerr(e))?;
        }
    }
    if !sillar_webapi_core::page::secure_context(cx) || !cx.host().video_codecs() {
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
    let sent = if sillar_webapi_core::blank::is_blank_frame(cx) { Err(run) } else { cx.host().offload(id, run) };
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
#[doc(hidden)] // interno de sillar-webapi
pub fn codec_event(cx: &Cx, rt: &mut Runtime, decoder: u32, event: sillar_webapi_host::codecs::CodecEvent) -> Res<()> {
    video_decoder::event(cx, rt, decoder, event)
}

/// Si el documento tiene algun `VideoDecoder` abierto en el integrador.
#[doc(hidden)] // interno de sillar-webapi
pub fn busy(cx: &Cx, rt: &Runtime) -> bool {
    let holder = cx.misc(rt, "codecJobs");
    let Some(d) = cx.obj_data(rt, holder) else { return false };
    cx.s.borrow().objs.get(d).and_then(|o| o.area::<Jobs>()).is_some_and(|j| !j.video.is_empty())
}

/// Llega lo que hizo otro hilo.
#[doc(hidden)] // interno de sillar-webapi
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
