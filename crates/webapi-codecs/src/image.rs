//! `ImageDecoder`, `ImageTrackList` e `ImageTrack`: los fotogramas de una imagen, fija o animada,
//! como `VideoFrame`.
//!
//! Se descomprime como las imagenes de la pagina, fuera de su hilo (`Host::offload`; en un worker,
//! en el suyo), un fotograma cada vez por decodificador, y una animacion sigue donde se quedo
//! (`rsm_image::Resume`). Los bytes que entran, el lienzo que se guarda y cada fotograma cuentan en
//! `memory`, y la entrada tiene el tope de una imagen de la pagina: un flujo sin fin no crece sin el.
//!
//! Un fotograma se guarda como el de un `<img>` (BGRA premultiplicado) y leerlo lleva la
//! perturbacion de huella. No se da un fotograma hasta que esta entero, y siempre en RGB.

use crate::color::ColorSpace;
use crate::frame::{Data, Frame, MAX_SIDE, Pixels};
use crate::layout::{Format as PixelFormat, Rect};
use crate::memory::{Account, Charge, MAX_BUFFER};
use crate::{detach, dictionary, enforce, is_buffer, missing, transfer_list};
use rsm_image::{Animation, Format, Limits, Resume, Timeline};
use rsm_js::{CallInfo, HostResult, Rooted, Runtime, Value};
use rsm_webapi_core::bind::*;
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::exc::dom_err;
use rsm_webapi_core::obj::ObjData;
use rsm_webapi_core::{Bitmap, CanvasWork, Job};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Los tipos que se admiten, los de Chrome con un decodificador aqui.
const TYPES: [(&str, Format); 9] = [
    ("image/png", Format::Png),
    ("image/apng", Format::Png),
    ("image/jpeg", Format::Jpeg),
    ("image/jpg", Format::Jpeg),
    ("image/pjpeg", Format::Jpeg),
    ("image/gif", Format::Gif),
    ("image/webp", Format::WebP),
    ("image/bmp", Format::Bmp),
    ("image/avif", Format::Avif),
];
/// Bytes de un archivo, los de una imagen de la pagina.
const MAX_INPUT: usize = 64 << 20;
/// Lo que se cuenta de golpe de un flujo.
const STEP: usize = 64 << 10;
/// Llamadas a `decode()` sin contestar de un decodificador.
const MAX_WAITING: usize = 1024;

/// Una llamada a `decode()` y su promesa.
struct Want {
    index: u32,
    promise: Rooted,
}

struct Decoder {
    mime: String,
    /// `None`: un tipo que no se admite.
    format: Option<Format>,
    data: Arc<Vec<u8>>,
    /// Lo que ha llegado mientras otro hilo leia `data`.
    tail: Vec<u8>,
    complete: bool,
    charges: Vec<Charge>,
    charged: usize,
    info: Option<Timeline>,
    /// Bytes que habia al mirar `info`.
    looked: usize,
    desired: Option<(u32, u32)>,
    selected: bool,
    closed: bool,
    waiting: VecDeque<Want>,
    /// La llamada que se esta atendiendo en otro hilo; `busy` sigue aunque se anule.
    running: Option<Want>,
    busy: bool,
    ready: Option<Rooted>,
    completed: Option<Rooted>,
    resume: Option<(Resume, Charge, usize)>,
    /// El cargo del lienzo guardado mientras lo tiene otro hilo.
    spare: Option<(Charge, usize)>,
    /// El flujo de entrada y quien lo lee, mientras no acaba.
    stream: Option<(Rooted, Rooted)>,
    /// Hay una tarea encolada para mirar lo que ha llegado.
    scheduled: bool,
    /// Para el trabajo que esta en el otro hilo, cuando ya no hace falta.
    stop: Arc<AtomicBool>,
}

impl Drop for Decoder {
    /// El documento se va: nadie va a recoger lo que se este descomprimiendo.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

type Shared = Rc<RefCell<Decoder>>;

/// El estado de un `ImageDecoder`, de su `ImageTrackList` y de su `ImageTrack`.
#[derive(Clone)]
struct Main(Shared);
#[derive(Clone)]
struct List(Shared);
#[derive(Clone)]
struct Track(Shared);

impl Decoder {
    /// Fotogramas que se conocen.
    fn count(&self) -> u32 {
        match &self.info {
            Some(i) if i.width > 0 && !i.animated => 1,
            Some(i) if i.width > 0 => (i.delays_ms.len() as u32).max(u32::from(self.complete)),
            _ => 0,
        }
    }

    /// Si el fotograma `index` ya esta entero.
    fn available(&self, index: u32) -> bool {
        index < self.count() && (self.complete || self.info.as_ref().is_some_and(|i| i.animated))
    }

    /// Lo que se ve en `tracks`.
    fn tracks(&self) -> u32 {
        u32::from(!self.closed && self.count() > 0)
    }

    fn repetitions(&self) -> f64 {
        let loops = self.info.as_ref().map_or(1, |i| i.loops);
        // Chrome dice "sin fin" de un GIF de un solo fotograma que no dice nada.
        let lone = loops == 1 && self.count() == 1 && self.info.as_ref().is_some_and(|i| i.format == Format::Gif);
        if loops == 0 || lone { f64::INFINITY } else { f64::from(loops - 1) }
    }

    /// Junta lo llegado y vuelve a mirar que hay; nada mientras otro hilo lee.
    fn look(&mut self) {
        if self.busy || self.closed {
            return;
        }
        if !self.tail.is_empty() {
            Arc::make_mut(&mut self.data).append(&mut self.tail);
        }
        if self.looked != self.data.len() {
            self.looked = self.data.len();
            self.info = rsm_image::timeline(&self.data).filter(|i| Some(i.format) == self.format);
        }
    }

    /// Deja de tener bytes y lienzo.
    fn drop_data(&mut self) {
        (self.data, self.tail, self.charged) = (Arc::default(), Vec::new(), 0);
        self.charges.clear();
        (self.resume, self.spare) = (None, None);
    }
}

// ---- Descomprimir (en otro hilo) ----

struct Work {
    data: Arc<Vec<u8>>,
    resume: Option<Resume>,
    index: u32,
    animated: bool,
    desired: Option<(u32, u32)>,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct Out {
    /// Los pixeles y si son opacos.
    frame: Option<(Bitmap, bool)>,
    resume: Option<Resume>,
}

fn limits() -> Limits {
    Limits { max_pixels: (MAX_BUFFER / 4) as u64, max_bytes: 256 << 20, max_dimension: MAX_SIDE }
}

/// De RGBA premultiplicado a como lo guarda el lienzo.
fn bitmap(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<(Bitmap, bool)> {
    let mut opaque = true;
    for p in rgba.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        opaque &= p[3] == 255;
    }
    Some((Bitmap::new(width, height, rgba.into())?, opaque))
}

/// El factor de un JPEG que se pide mas pequeno: el mayor que no baja de lo pedido.
fn scale_of(data: &[u8], desired: Option<(u32, u32)>) -> u8 {
    let (Some((w, h)), Ok(info)) = (desired, rsm_image::read_info(data)) else { return 1 };
    if info.format != Format::Jpeg {
        return 1;
    }
    [8u8, 4, 2].into_iter().find(|d| info.width.div_ceil(u32::from(*d)) >= w && info.height.div_ceil(u32::from(*d)) >= h).unwrap_or(1)
}

thread_local! {
    static MADE: Cell<u64> = const { Cell::new(0) };
}

/// Fotogramas descomprimidos en este hilo desde que nacio. Para las pruebas: cuenta lo que hace un
/// trabajo que ya no se espera.
#[doc(hidden)]
pub fn frames_made() -> u64 {
    MADE.get()
}

fn made() {
    MADE.set(MADE.get() + 1);
}

fn decode(w: Work) -> Out {
    let stop = w.stop.clone();
    decode_until(w, move || stop.load(Ordering::Relaxed))
}

/// Descomprime el fotograma pedido, preguntando antes de cada uno si aun hace falta. Parado, no
/// deja nada: tampoco por donde iba.
fn decode_until(w: Work, mut stopped: impl FnMut() -> bool) -> Out {
    if !w.animated {
        if stopped() {
            return Out::default();
        }
        let denom = scale_of(&w.data, w.desired);
        // Una imagen fija a medias no se da.
        let image = rsm_image::decode_scaled(&w.data, &limits(), denom).ok().filter(|i| i.complete);
        made();
        return Out { frame: image.and_then(|i| bitmap(i.width, i.height, i.rgba)), resume: None };
    }
    let resumed = match w.resume {
        Some(r) if r.position() <= w.index as usize => Animation::resume(&w.data, &limits(), r),
        _ => Animation::new(&w.data, &limits()),
    };
    let Ok(mut a) = resumed else { return Out::default() };
    while !stopped() {
        let found = a.position() == w.index as usize;
        let Ok(Some(f)) = a.next_frame() else { break };
        made();
        if found {
            let frame = bitmap(f.width, f.height, f.rgba.to_vec());
            return Out { frame, resume: Some(a.suspend()) };
        }
    }
    Out::default()
}

// ---- Avanzar ----

/// Los trabajos en otros hilos de un documento, por su numero, con su decodificador.
#[derive(Default)]
struct Jobs {
    next: u32,
    list: Vec<(u32, Rooted)>,
}

fn with_jobs<R>(cx: &Cx, rt: &mut Runtime, f: impl FnOnce(&mut Jobs) -> R) -> Res<Option<R>> {
    let mut holder = cx.misc(rt, "imageJobs");
    if holder.is_undefined() {
        holder = cx.new_obj(rt, cx.c().get("ImageTrack"), ObjData::area_new(Jobs::default()))?;
        cx.set_misc(rt, "imageJobs", holder);
    }
    let Some(d) = cx.obj_data(rt, holder) else { return Ok(None) };
    Ok(cx.s.borrow_mut().objs.get_mut(d).and_then(ObjData::area_mut::<Jobs>).map(f))
}

fn reject(cx: &Cx, rt: &mut Runtime, promise: &Rooted, error: Value) -> Res<()> {
    let p = promise.get(rt);
    rt.reject_promise_with(p, error).map_err(|e| cx.jerr(e))
}

fn resolve(cx: &Cx, rt: &mut Runtime, promise: &Rooted, value: Value) -> Res<()> {
    let p = promise.get(rt);
    rt.fulfill_promise(p, value).map_err(|e| cx.jerr(e))
}

/// Rechaza todo lo pedido con el mismo nombre y mensaje.
fn reject_all(cx: &Cx, rt: &mut Runtime, wants: Vec<Want>, name: &str, message: &str) -> Res<()> {
    for w in wants {
        let e = dom_err(cx, rt, name, message);
        reject(cx, rt, &w.promise, e)?;
    }
    Ok(())
}

/// Deja sin atender todo lo pedido, y para lo que se este descomprimiendo para ello.
fn take_wants(d: &Shared) -> Vec<Want> {
    let mut s = d.borrow_mut();
    s.stop.store(true, Ordering::Relaxed);
    let running = s.running.take();
    running.into_iter().chain(std::mem::take(&mut s.waiting)).collect()
}

/// Cierra: `close()` (`why` es `AbortError`) o un fallo sin vuelta atras.
fn shut(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared, name: &str, message: &str) -> Res<()> {
    let wants = take_wants(d);
    let (ready, completed, stream) = {
        let mut s = d.borrow_mut();
        s.closed = true;
        s.drop_data();
        (s.ready.take(), s.completed.take(), s.stream.take())
    };
    let list = cx.slot_get(rt, object, "tracks")?;
    // La pagina puede haber congelado la lista: entonces se queda como este.
    let _ = rt.delete_property(list, "0");
    reject_all(cx, rt, wants, name, message)?;
    if let Some(p) = ready {
        let e = dom_err(cx, rt, "InvalidStateError", "Failed to retrieve track metadata.");
        reject(cx, rt, &p, e)?;
    }
    if let Some(p) = completed {
        let e = dom_err(cx, rt, "AbortError", "Aborted by failure.");
        reject(cx, rt, &p, e)?;
    }
    if let Some((stream, _)) = stream {
        let stream = stream.get(rt);
        rsm_webapi_core::data::stream_hook(cx, rt, "hostCancel", &[stream])?;
    }
    Ok(())
}

/// Lo siguiente que se puede hacer con lo que hay: cumplir `completed` y `ready`, contestar lo que
/// se sabe y mandar a descomprimir un fotograma.
fn advance(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared) -> Res<()> {
    let keep = rt.root(object);
    loop {
        let object = keep.get(rt);
        let (complete, supported, ready, completed) = {
            let mut s = d.borrow_mut();
            if s.closed {
                return Ok(());
            }
            s.look();
            let done = s.complete && !s.busy;
            let ready = if s.count() > 0 { s.ready.take() } else { None };
            (done, s.format.is_some(), ready, if done && s.format.is_some() { s.completed.take() } else { None })
        };
        if !supported {
            let (pending, mime) = {
                let mut s = d.borrow_mut();
                (s.ready.take(), s.mime.clone())
            };
            let message = format!("The provided image type ({mime}) is not supported");
            if let Some(p) = pending {
                let e = dom_err(cx, rt, "NotSupportedError", &message);
                reject(cx, rt, &p, e)?;
            }
            let wants = take_wants(d);
            return reject_all(cx, rt, wants, "NotSupportedError", &message);
        }
        if let Some(p) = completed {
            resolve(cx, rt, &p, Value::UNDEFINED)?;
        }
        if let Some(p) = ready {
            let list = cx.slot_get(rt, object, "tracks")?;
            let track = cx.slot_get(rt, list, "track")?;
            let _ = rt.define_property(list, "0", track, true);
            resolve(cx, rt, &p, Value::UNDEFINED)?;
        }
        // Con todo dentro y sin un solo fotograma, o con los bytes de otro formato, no hay imagen.
        let broken = {
            let s = d.borrow();
            let other = rsm_image::detect(&s.data).is_some_and(|f| Some(f) != s.format);
            !s.busy && (other || complete && s.count() == 0)
        };
        if broken {
            let object = keep.get(rt);
            return fail(cx, rt, object, d, None);
        }
        let (want, count, selected) = {
            let mut s = d.borrow_mut();
            if s.busy || s.closed {
                return Ok(());
            }
            let next = s.waiting.iter().position(|w| s.complete || s.available(w.index));
            let Some(want) = next.and_then(|i| s.waiting.remove(i)) else { return Ok(()) };
            (want, s.count(), s.selected)
        };
        if !selected {
            let e = dom_err(cx, rt, "InvalidStateError", "No selected track.");
            reject(cx, rt, &want.promise, e)?;
            continue;
        }
        if want.index >= count {
            let e = cx.range_error(rt, &format!("The frame index provided ({}) is outside the range [0, {count}).", want.index));
            reject(cx, rt, &want.promise, e)?;
            continue;
        }
        let work = {
            let mut s = d.borrow_mut();
            // El cargo del lienzo guardado sigue mientras el otro hilo lo tiene.
            let resume = s.resume.take().map(|(r, charge, size)| {
                s.spare = Some((charge, size));
                r
            });
            let animated = s.info.as_ref().is_some_and(|i| i.animated);
            // Cada trabajo con su aviso: el anterior pudo quedar parado.
            s.stop = Arc::default();
            let work = Work { data: s.data.clone(), resume, index: want.index, animated, desired: s.desired, stop: s.stop.clone() };
            (s.busy, s.running) = (true, Some(want));
            work
        };
        let bytes = work.data.len();
        let job = Job(Box::new(move || -> Box<dyn Any + Send> { Box::new(decode(work)) }));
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
                let object = keep.get(rt);
                let held = rt.root(object);
                with_jobs(cx, rt, |j| j.list.push((id, held)))?;
                return Ok(());
            }
            // En un worker ya se esta fuera del hilo de la pagina: en una tarea suya, para que nada
            // se conteste dentro de `decode()`.
            Err(CanvasWork::Run { job, .. }) => {
                let object = keep.get(rt);
                let (held, d) = (rt.root(object), d.clone());
                rsm_webapi_core::eventloop::queue_task(
                    cx,
                    Box::new(move |cx, rt| {
                        let out = (job.0)();
                        let object = held.get(rt);
                        finish(cx, rt, object, &d, out)?;
                        let object = held.get(rt);
                        advance(cx, rt, object, &d)
                    }),
                );
                return Ok(());
            }
            Err(_) => return Ok(()),
        }
    }
}

/// Llega lo que descomprimio otro hilo.
#[doc(hidden)] // interno de rsm-webapi
pub fn offloaded(cx: &Cx, rt: &mut Runtime, id: u32, out: Box<dyn Any + Send>) -> Res<()> {
    let found = with_jobs(cx, rt, |j| j.list.iter().position(|x| x.0 == id).map(|i| j.list.remove(i).1))?;
    let Some(held) = found.flatten() else { return Ok(()) };
    let object = held.get(rt);
    let Some(Main(d)) = crate::peek::<Main>(cx, rt, object) else { return Ok(()) };
    finish(cx, rt, object, &d, out)?;
    let object = held.get(rt);
    advance(cx, rt, object, &d)
}

/// No hay imagen: el decodificador se cierra y todo lo pedido falla por ello.
fn fail(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared, asked: Option<Want>) -> Res<()> {
    let wants: Vec<Want> = asked.into_iter().chain(take_wants(d)).collect();
    shut(cx, rt, object, d, "InvalidStateError", "The decoder has been closed.")?;
    for w in wants {
        let e = dom_err(cx, rt, "EncodingError", &format!("Failed to decode frame at index {}", w.index));
        reject(cx, rt, &w.promise, e)?;
    }
    Ok(())
}

/// Contesta la llamada atendida con lo que salio.
fn finish(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared, out: Box<dyn Any + Send>) -> Res<()> {
    let Ok(out) = out.downcast::<Out>() else { return Ok(()) };
    let (want, frame) = {
        let mut s = d.borrow_mut();
        s.busy = false;
        let Some(want) = s.running.take() else { return Ok(()) };
        (want, out.frame)
    };
    let Some((map, opaque)) = frame else { return fail(cx, rt, object, d, Some(want)) };
    if let Some(resume) = out.resume {
        keep_resume(cx, rt, d, resume);
    }
    match video_frame(cx, rt, d, want.index, map, opaque) {
        Ok(image) => {
            let image = rt.root(image);
            let result = rt.object();
            let result = rt.root(result);
            for (name, value) in [("image", image.get(rt)), ("complete", Value::TRUE)] {
                let to = result.get(rt);
                rt.define_property(to, name, value, true).map_err(|e| cx.jerr(e))?;
            }
            let value = result.get(rt);
            resolve(cx, rt, &want.promise, value)
        }
        Err(e) if cx.is_term(e) => Err(e),
        Err(e) => reject(cx, rt, &want.promise, e),
    }
}

/// Guarda por donde va la animacion, si cabe: sin ello solo se tarda mas.
fn keep_resume(cx: &Cx, rt: &mut Runtime, d: &Shared, resume: Resume) {
    let size = resume.bytes();
    let spare = d.borrow_mut().spare.take().filter(|(_, held)| *held >= size);
    let charge = match spare {
        Some(c) => Some(c),
        None => Account::of(cx).charge(cx, rt, size).ok().map(|c| (c, size)),
    };
    if let Some((charge, size)) = charge {
        d.borrow_mut().resume = Some((resume, charge, size));
    }
}

fn video_frame(cx: &Cx, rt: &mut Runtime, d: &Shared, index: u32, map: Bitmap, opaque: bool) -> Res<Value> {
    let (timestamp, duration) = {
        let s = d.borrow();
        let info = s.info.as_ref();
        let delays = info.filter(|i| i.animated).map(|i| i.delays_ms.as_slice()).unwrap_or_default();
        let before: u64 = delays.iter().take(index as usize).map(|d| u64::from(*d)).sum();
        let duration = info.filter(|i| i.animated).map(|_| u64::from(delays.get(index as usize).copied().unwrap_or(0)) * 1000);
        (before as i64 * 1000, duration)
    };
    let account = Account::of(cx);
    account.hold(cx, rt, &map.data)?;
    let charge = account.charge(cx, rt, 0)?;
    let (width, height) = (map.width, map.height);
    let pixels = Pixels::canvas(map, charge);
    let format = if opaque { PixelFormat::by_name("BGRX").unwrap_or(pixels.format) } else { pixels.format };
    // Lo opaco se dibuja tal cual, sin copiarlo.
    let drawn = match &pixels.data {
        Data::Canvas(map) if opaque => Some(map.clone()),
        _ => None,
    };
    let frame = Frame {
        pixels: Some(Arc::new(pixels)),
        format,
        visible: Rect { x: 0, y: 0, w: width, h: height },
        // La orientacion de Exif ya viene aplicada.
        display: (width, height),
        rotation: 0,
        flip: false,
        timestamp,
        duration,
        color: ColorSpace::default_for(format),
        drawn,
    };
    cx.new_obj(rt, cx.c().get("VideoFrame"), ObjData::area_new(frame))
}

// ---- Entrada por un flujo ----

/// Encola mirar lo llegado, una vez por tanda de trozos.
fn schedule(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared) {
    if std::mem::replace(&mut d.borrow_mut().scheduled, true) {
        return;
    }
    let (held, d) = (rt.root(object), d.clone());
    rsm_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            d.borrow_mut().scheduled = false;
            let object = held.get(rt);
            advance(cx, rt, object, &d)
        }),
    );
}

/// Pide el trozo siguiente.
fn read(cx: &Cx, rt: &mut Runtime, object: Rc<Rooted>, d: Shared) -> Res<()> {
    let Some(reader) = d.borrow().stream.as_ref().map(|s| s.1.get(rt)) else { return Ok(()) };
    let promise = call(cx, rt, reader, Value::UNDEFINED, &[])?;
    let promise = rt.root(promise);
    let Some(me) = cx.me.borrow().upgrade() else { return Ok(()) };
    let (c, o, s) = (me.clone(), object.clone(), d.clone());
    let ok = rt.new_function("", 1, move |rt, call| chunk(&c, rt, call.arg(0), &o, &s).map(|()| Value::UNDEFINED));
    let ok = rt.root(ok);
    // Un flujo que falla es un archivo que acaba ahi.
    let failed = rt.new_function("", 1, move |rt, _| {
        end(&me, rt, &object, &d);
        Ok(Value::UNDEFINED)
    });
    let (promise, ok) = (promise.get(rt), ok.get(rt));
    rt.react(promise, ok, failed).map_err(|e| cx.jerr(e))?;
    Ok(())
}

fn end(cx: &Cx, rt: &mut Runtime, object: &Rooted, d: &Shared) {
    {
        let mut s = d.borrow_mut();
        if s.closed {
            return;
        }
        (s.complete, s.stream) = (true, None);
    }
    let object = object.get(rt);
    schedule(cx, rt, object, d);
}

/// Llega un trozo (o el final) del flujo.
fn chunk(cx: &Cx, rt: &mut Runtime, result: Value, object: &Rc<Rooted>, d: &Shared) -> Res<()> {
    if d.borrow().closed {
        return Ok(());
    }
    let done = get(cx, rt, result, "done")?;
    if to_bool(rt, done) {
        end(cx, rt, object, d);
        return Ok(());
    }
    let value = get(cx, rt, result, "value")?;
    let value = rt.root(value);
    let v = value.get(rt);
    let size = (rt.typed_array_type(v) == Some("Uint8Array")).then(|| rt.allow_shared_bytes(v).map(|b| b.len())).flatten();
    let fits = size.and_then(|n| {
        let s = d.borrow();
        let total = s.data.len() + s.tail.len() + n;
        (total <= MAX_INPUT).then_some((total, s.charged))
    });
    let charged = match fits {
        Some((total, charged)) if total > charged => {
            let more = (total - charged).max(STEP);
            Account::of(cx).charge(cx, rt, more).ok().map(|c| (Some(c), more))
        }
        Some(_) => Some((None, 0)),
        None => None,
    };
    let Some((charge, more)) = charged else {
        // Ni bytes ni sitio para ellos: se cierra.
        let object = object.get(rt);
        return shut(cx, rt, object, d, "InvalidStateError", "The decoder has been closed.");
    };
    {
        let v = value.get(rt);
        let mut s = d.borrow_mut();
        s.charges.extend(charge);
        s.charged += more;
        if let Some(bytes) = rt.allow_shared_bytes(v) {
            s.tail.extend_from_slice(&bytes);
        }
    }
    let o = object.get(rt);
    schedule(cx, rt, o, d);
    read(cx, rt, object.clone(), d.clone())
}

// ---- El constructor y los metodos ----

/// `new ImageDecoder(init)`: los miembros se leen en orden alfabetico.
fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let what = "construct 'ImageDecoder'";
    let dict = "ImageDecoderInit";
    need(cx, rt, call, 1, "ImageDecoder")?;
    let init = dictionary(cx, rt, call.arg(0), what, dict)?;
    choice_member(cx, rt, init, "colorSpaceConversion", &["default", "none"], "ColorSpaceConversion")?;
    let data = dict_get(cx, rt, init, "data")?;
    if data.is_undefined() {
        return Err(missing(cx, rt, what, dict, "data"));
    }
    let data = rt.root(data);
    let side = |cx: &Cx, rt: &mut Runtime, name: &str| match dict_get(cx, rt, init, name)? {
        v if v.is_undefined() => Ok(None),
        v => enforce(cx, rt, v, 0.0, f64::from(u32::MAX), what, name).map(|n| Some(n as u32)),
    };
    let height = side(cx, rt, "desiredHeight")?;
    let width = side(cx, rt, "desiredWidth")?;
    dict_get(cx, rt, init, "preferAnimation")?;
    choice_member(cx, rt, init, "premultiplyAlpha", &["none", "premultiply", "default"], "PremultiplyAlpha")?;
    let transfer = transfer_list(cx, rt, init, what)?;
    let ty = match dict_get(cx, rt, init, "type")? {
        v if v.is_undefined() => return Err(missing(cx, rt, what, dict, "type")),
        v => to_str(cx, rt, v)?.to_ascii_lowercase(),
    };

    // Los bytes, o el flujo que los trae.
    let v = data.get(rt);
    let wrong = "Failed to construct 'ImageDecoder': Failed to read the 'data' property from 'ImageDecoderInit': The provided value is not of type '(ReadableStream or [AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'.";
    let buffer = is_buffer(rt, v);
    let mut bytes = Vec::new();
    let mut charges = Vec::new();
    if buffer {
        let size = rt.allow_shared_bytes(v).map_or(0, |b| b.len());
        if size == 0 {
            return Err(cx.type_error(rt, "Failed to construct 'ImageDecoder': No image data provided"));
        }
        if size > MAX_INPUT {
            return Err(dom_err(cx, rt, "NotSupportedError", "Failed to construct 'ImageDecoder': The data is larger than the implementation limit."));
        }
        charges.push(Account::of(cx).charge(cx, rt, size)?);
        let v = data.get(rt);
        bytes = rt.allow_shared_bytes(v).map_or_else(Vec::new, |b| b.into_owned());
    } else if !v.is_object() {
        return Err(cx.type_error(rt, wrong));
    } else {
        match rsm_webapi_core::data::stream_usage(cx, rt, v) {
            Ok((false, _)) => {}
            Ok(_) => {
                return Err(
                    cx.type_error(rt, "Failed to construct 'ImageDecoder': ImageDecoder can only accept readable streams that are not yet locked to a reader")
                );
            }
            Err(e) if cx.is_term(e) => return Err(e),
            Err(_) => return Err(cx.type_error(rt, wrong)),
        }
    }

    let ready = rt.create_promise();
    let ready = rt.root(ready);
    let completed = rt.create_promise();
    let completed = rt.root(completed);
    // Quien no las mira no tiene un rechazo sin atender.
    let ignore = rt.new_function("", 1, |_, _| Ok(Value::UNDEFINED));
    let ignore = rt.root(ignore);
    for p in [&ready, &completed] {
        let (p, f) = (p.get(rt), ignore.get(rt));
        rt.react(p, f, f).map_err(|e| cx.jerr(e))?;
    }
    let format = TYPES.iter().find(|t| t.0 == ty).map(|t| t.1);
    let d: Shared = Rc::new(RefCell::new(Decoder {
        mime: ty,
        format,
        data: Arc::new(bytes),
        tail: Vec::new(),
        complete: buffer,
        charges,
        charged: 0,
        info: None,
        looked: 0,
        desired: width.zip(height),
        selected: true,
        closed: false,
        waiting: VecDeque::new(),
        running: None,
        busy: false,
        ready: Some(rt.root(ready.get(rt))),
        completed: Some(rt.root(completed.get(rt))),
        resume: None,
        spare: None,
        stream: None,
        scheduled: false,
        stop: Arc::default(),
    }));
    let object = cx.new_obj_for(rt, call, cx.c().get("ImageDecoder"), ObjData::area_new(Main(d.clone())))?;
    let object = rt.root(object);
    let p = completed.get(rt);
    let o = object.get(rt);
    cx.slot_set(rt, o, "completed", p)?;
    let list = cx.new_obj(rt, cx.c().get("ImageTrackList"), ObjData::area_new(List(d.clone())))?;
    let list = rt.root(list);
    let (o, l) = (object.get(rt), list.get(rt));
    cx.slot_set(rt, o, "tracks", l)?;
    let track = cx.new_obj(rt, cx.c().get("ImageTrack"), ObjData::area_new(Track(d.clone())))?;
    let track = rt.root(track);
    let (l, t) = (list.get(rt), track.get(rt));
    cx.slot_set(rt, l, "track", t)?;
    let (l, p) = (list.get(rt), ready.get(rt));
    cx.slot_set(rt, l, "ready", p)?;
    if !buffer {
        let stream = data.get(rt);
        let reader = rsm_webapi_core::data::stream_hook(cx, rt, "hostReader", &[stream])?;
        let reader = rt.root(reader);
        let stream = data.get(rt);
        d.borrow_mut().stream = Some((rt.root(stream), reader));
        let held = Rc::new(rt.root(object.get(rt)));
        read(cx, rt, held, d.clone())?;
    }
    detach(rt, transfer);
    // `ready` y `completed` se deciden en una tarea: al volver del constructor aun no hay pistas.
    let o = object.get(rt);
    schedule(cx, rt, o, &d);
    Ok(object.get(rt))
}

fn choice_member(cx: &Cx, rt: &mut Runtime, init: Value, member: &str, list: &[&'static str], ty: &str) -> Res<()> {
    let v = dict_get(cx, rt, init, member)?;
    if !v.is_undefined() {
        crate::choice(cx, rt, v, list, "construct 'ImageDecoder'", ty)?;
    }
    Ok(())
}

fn this(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Shared> {
    crate::this::<Main>(cx, rt, call).map(|m| m.0)
}

/// `decode(options)`: la promesa de un fotograma.
fn decode_method(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let p = rt.create_promise();
    let promise = rt.root(p);
    let asked = want(cx, rt, call);
    match asked {
        Ok((d, index)) => {
            d.borrow_mut().waiting.push_back(Want { index, promise: rt.root(promise.get(rt)) });
            // Antes de saber que hay, lo atiende la tarea ya encolada.
            if d.borrow().ready.is_none() || !d.borrow().scheduled {
                advance(cx, rt, call.this, &d)?;
            }
        }
        Err(e) if cx.is_term(e) => return Err(e),
        Err(e) => reject(cx, rt, &promise, e)?,
    }
    Ok(promise.get(rt))
}

fn want(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<(Shared, u32)> {
    let what = "execute 'decode' on 'ImageDecoder'";
    let d = this(cx, rt, call)?;
    let options = dictionary(cx, rt, call.arg(0), what, "ImageDecodeOptions")?;
    dict_get(cx, rt, options, "completeFramesOnly")?;
    let v = dict_get(cx, rt, options, "frameIndex")?;
    let index = if v.is_undefined() {
        0
    } else {
        let n = to_num(cx, rt, v)?;
        if !n.is_finite() || n.trunc() < 0.0 || n.trunc() > f64::from(u32::MAX) {
            return Err(cx.type_error(
                rt,
                "Failed to execute 'decode' on 'ImageDecoder': Failed to read the 'frameIndex' property from 'ImageDecodeOptions': Value is outside the 'unsigned long' value range.",
            ));
        }
        n as u32
    };
    let (closed, full) = {
        let s = d.borrow();
        (s.closed, s.waiting.len() >= MAX_WAITING)
    };
    if closed {
        return Err(dom_err(cx, rt, "InvalidStateError", "The decoder has been closed."));
    }
    if full {
        return Err(dom_err(cx, rt, "QuotaExceededError", "Too many pending decode() calls."));
    }
    Ok((d, index))
}

fn track_of(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Shared> {
    crate::this::<Track>(cx, rt, call).map(|t| t.0)
}

fn list_of(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Shared> {
    crate::this::<List>(cx, rt, call).map(|t| t.0)
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    Cls::new(cx, "ImageDecoder")
        .ctor(construct)
        .static_method("isTypeSupported", 1, |cx, rt, call| {
            need(cx, rt, call, 1, "isTypeSupported' on 'ImageDecoder")?;
            let ty = arg_str(cx, rt, call, 0)?.to_ascii_lowercase();
            let p = rt.create_promise();
            let yes = Value::boolean(TYPES.iter().any(|t| t.0 == ty));
            rt.fulfill_promise(p, yes).map_err(|e| cx.jerr(e))?;
            Ok(p)
        })
        .getter("type", |cx, rt, call| {
            let d = this(cx, rt, call)?;
            let s = d.borrow();
            sv(rt, if s.closed { "" } else { &s.mime })
        })
        .getter("complete", |cx, rt, call| Ok(Value::boolean(this(cx, rt, call)?.borrow().complete)))
        .getter("completed", |cx, rt, call| {
            this(cx, rt, call)?;
            cx.slot_get(rt, call.this, "completed")
        })
        .getter("tracks", |cx, rt, call| {
            this(cx, rt, call)?;
            cx.slot_get(rt, call.this, "tracks")
        })
        .method("close", 0, |cx, rt, call| {
            let d = this(cx, rt, call)?;
            let open = !d.borrow().closed;
            if open {
                shut(cx, rt, call.this, &d, "AbortError", "Aborted by failure.")?;
            }
            Ok(Value::UNDEFINED)
        })
        .method("decode", 0, decode_method)
        .method("reset", 0, |cx, rt, call| {
            let d = this(cx, rt, call)?;
            let wants = take_wants(&d);
            reject_all(cx, rt, wants, "AbortError", "Aborted by reset.")?;
            Ok(Value::UNDEFINED)
        })
        .obj(rt, reg);
    Cls::new(cx, "ImageTrackList")
        .getter("length", |cx, rt, call| num(f64::from(list_of(cx, rt, call)?.borrow().tracks())))
        .getter("selectedIndex", |cx, rt, call| {
            let d = list_of(cx, rt, call)?;
            let s = d.borrow();
            num(if s.tracks() == 1 && s.selected { 0.0 } else { -1.0 })
        })
        .getter("selectedTrack", |cx, rt, call| {
            let d = list_of(cx, rt, call)?;
            let shown = d.borrow().tracks() == 1 && d.borrow().selected;
            if shown { cx.slot_get(rt, call.this, "track") } else { Ok(Value::NULL) }
        })
        .getter("ready", |cx, rt, call| {
            list_of(cx, rt, call)?;
            cx.slot_get(rt, call.this, "ready")
        })
        .obj(rt, reg);
    Cls::new(cx, "ImageTrack")
        .getter("frameCount", |cx, rt, call| num(f64::from(track_of(cx, rt, call)?.borrow().count())))
        .getter("animated", |cx, rt, call| Ok(Value::boolean(track_of(cx, rt, call)?.borrow().info.as_ref().is_some_and(|i| i.animated))))
        .getter("repetitionCount", |cx, rt, call| num(track_of(cx, rt, call)?.borrow().repetitions()))
        .accessor(
            "selected",
            |cx, rt, call| Ok(Value::boolean(track_of(cx, rt, call)?.borrow().selected)),
            |cx, rt, call| {
                let d = track_of(cx, rt, call)?;
                let selected = to_bool(rt, call.arg(0));
                let changed = {
                    let mut s = d.borrow_mut();
                    let changed = !s.closed && s.selected != selected;
                    if changed {
                        s.selected = selected;
                    }
                    changed
                };
                if changed {
                    let wants = take_wants(&d);
                    reject_all(cx, rt, wants, "AbortError", "Aborted by track change.")?;
                }
                Ok(Value::UNDEFINED)
            },
        )
        .obj(rt, reg);
}

/// `ImageDecoder` solo existe en contextos seguros.
#[doc(hidden)] // interno de rsm-webapi
pub fn hide_if_insecure(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if rsm_webapi_core::page::secure_context(cx) {
        return Ok(());
    }
    let g = rt.global_object();
    for n in ["ImageDecoder", "ImageTrack", "ImageTrackList"] {
        rt.delete_property(g, n).map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un GIF de 2 x 1 con `n` fotogramas.
    fn gif(n: usize) -> Vec<u8> {
        let mut out = b"GIF89a\x02\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff".to_vec();
        for _ in 0..n {
            out.extend_from_slice(&[0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2, 2, 0x04, 0x0a, 0]);
        }
        out.push(0x3b);
        out
    }

    fn work(index: u32) -> Work {
        Work { data: Arc::new(gif(100)), resume: None, index, animated: true, desired: None, stop: Arc::default() }
    }

    #[test]
    fn a_job_told_to_stop_half_way_makes_no_more_frames() {
        let before = frames_made();
        let whole = decode(work(99));
        assert_eq!(frames_made() - before, 100);
        assert!(whole.frame.is_some() && whole.resume.is_some());
        let before = frames_made();
        let mut asked = 0;
        let cut = decode_until(work(99), || {
            asked += 1;
            asked > 3
        });
        assert_eq!(frames_made() - before, 3);
        assert!(cut.frame.is_none() && cut.resume.is_none());
    }
}
