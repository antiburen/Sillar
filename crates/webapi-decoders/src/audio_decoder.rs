//! `AudioDecoder`: trozos comprimidos que entran y `AudioData` que salen, con los codecs de
//! `audio_codec`.
//!
//! Lo pedido (`configure`, `decode`, `flush`) va en una cola, y se manda por tandas a otro hilo (en
//! un worker se hace en el suyo), una tanda cada vez. Lo que vuelve se entrega de uno en uno, cada
//! uno en una tarea. `reset()`, `close()` y un error tiran todo lo pendiente y paran la tanda que
//! este en marcha.
//!
//! La cola tiene tope de llamadas y de bytes, y sus trozos cuentan en `memory` como cualquier
//! `EncodedAudioChunk`. Antes de mandar trozos se aparta sitio para lo que salga: si no queda, el
//! decodificador espera a que se cierren datos y la cola crece. Lo que vuelve cuenta desde que
//! llega, aunque aun no se haya entregado.

use crate::audio::{Audio, Samples};
use crate::audio_codec::{Block, Config, Engine, Fail};
use crate::chunk::{Bytes, Chunk};
use crate::memory::{Account, Charge};
use crate::{dictionary, is_buffer, missing, needs_argument};
use sillar_js::{CallInfo, HostResult, Rooted, Runtime, Value};
use sillar_webapi_core::Job;
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use std::any::Any;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Llamadas sin atender de un decodificador, y los bytes de sus trozos.
const MAX_QUEUE: usize = 1 << 18;
const MAX_QUEUE_BYTES: usize = 64 << 20;
/// Un trozo, y una `description`.
const MAX_CHUNK: usize = 16 << 20;
/// Lo que va de una vez al otro hilo: llamadas, bytes comprimidos y muestras que se juntan.
const BATCH: usize = 64;
const BATCH_BYTES: usize = 256 << 10;
const BATCH_OUT: usize = 2 << 20;

const NAME: &str = "AudioDecoder";
const NO_MEMORY: Fail = Fail("QuotaExceededError", "There is not enough memory for the decoded audio.");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Unconfigured,
    Configured,
    Closed,
}

/// Lo pedido y aun sin hacer.
enum Msg {
    Configure(Arc<Config>),
    /// Un trozo y su marca de tiempo.
    Chunk(Arc<Bytes>, i64),
    Flush,
}

/// Lo hecho y aun sin contar a la pagina.
enum Done {
    Ready,
    Packet { timestamp: i64, delay: i64, blocks: Vec<(Block, Charge)> },
    Flushed,
    Failed(Fail),
}

struct State {
    status: Status,
    queue: VecDeque<Msg>,
    /// Las promesas de `flush()`, en el orden de sus mensajes.
    flushes: VecDeque<Rooted>,
    /// `decodeQueueSize`.
    size: u32,
    /// Bytes de los trozos en `queue`.
    bytes: usize,
    /// El siguiente trozo tiene que ser clave.
    key: bool,
    /// El decodificador configurado; no esta mientras lo tiene el otro hilo.
    engine: Option<Engine>,
    charge: Option<Charge>,
    /// El sitio apartado para lo que salga de la tanda que esta en otro hilo.
    room: Option<Charge>,
    done: VecDeque<Done>,
    /// Hay una tanda en otro hilo; sigue aunque se anule.
    busy: bool,
    /// Hay una tarea encolada.
    scheduled: bool,
    /// Esperando memoria, y apuntado en la lista de los que esperan.
    stalled: bool,
    listed: bool,
    overflowed: bool,
    /// La marca del primer trozo tras `configure()` o `flush()`, y las muestras dadas desde ella.
    base: Option<i64>,
    frames: u64,
    rate: u32,
    /// Cambia al tirar lo pendiente: lo que llegue de antes no vale.
    generation: u32,
    stop: Arc<AtomicBool>,
}

impl Default for State {
    fn default() -> State {
        State {
            status: Status::Unconfigured,
            queue: VecDeque::new(),
            flushes: VecDeque::new(),
            size: 0,
            bytes: 0,
            key: false,
            engine: None,
            charge: None,
            room: None,
            done: VecDeque::new(),
            busy: false,
            scheduled: false,
            stalled: false,
            listed: false,
            overflowed: false,
            base: None,
            frames: 0,
            rate: 0,
            generation: 0,
            stop: Arc::default(),
        }
    }
}

impl Drop for State {
    /// El documento se va: nadie va a recoger lo que se este haciendo.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn elapsed(frames: u64, rate: u32) -> i64 {
    if rate == 0 { 0 } else { (u128::from(frames) * 1_000_000 / u128::from(rate)) as i64 }
}

impl State {
    /// La marca de tiempo de las siguientes `frames` muestras: la del primer trozo mas lo dado.
    fn stamp(&mut self, rate: u32, frames: u32) -> i64 {
        if rate != self.rate {
            self.base = Some(self.base.unwrap_or(0).saturating_add(elapsed(self.frames, self.rate)));
            (self.frames, self.rate) = (0, rate);
        }
        let at = self.base.unwrap_or(0).saturating_add(elapsed(self.frames, rate));
        self.frames += u64::from(frames);
        at
    }
}

type Shared = Rc<RefCell<State>>;

#[derive(Clone)]
struct Decoder(Shared);

// ---- En otro hilo ----

enum Task {
    Open(Arc<Config>),
    Packet(Vec<u8>),
    Flush,
}

struct Work {
    engine: Option<Engine>,
    tasks: Vec<Task>,
    generation: u32,
    stop: Arc<AtomicBool>,
}

/// Las muestras de una tarea y lo que su codec se traga al empezar.
type Decoded = (Vec<Block>, i64);

struct Out {
    engine: Option<Engine>,
    /// Una por tarea hecha, en orden; tras un error no se sigue.
    results: Vec<Result<Decoded, Fail>>,
    generation: u32,
}

fn run(w: Work) -> Out {
    let Work { mut engine, tasks, generation, stop } = w;
    let stopped = || stop.load(Ordering::Relaxed);
    let (mut results, mut given) = (Vec::new(), 0);
    for task in tasks {
        if stopped() || given > BATCH_OUT {
            break;
        }
        let result = match task {
            Task::Open(config) => Engine::open(&config).map(|e| {
                engine = Some(e);
                Vec::new()
            }),
            // Sin decodificador no se manda ningun trozo: un `configure` fallido lo para todo.
            Task::Packet(data) => engine.as_mut().map_or_else(|| Ok(Vec::new()), |e| e.decode(&data, &stopped, &crate::made)),
            Task::Flush => {
                engine.iter_mut().for_each(Engine::reset);
                Ok(Vec::new())
            }
        };
        let result = result.map(|blocks| (blocks, engine.as_ref().map_or(0, Engine::delay)));
        given += result.iter().flat_map(|r| &r.0).map(|b| b.data.len()).sum::<usize>();
        let failed = result.is_err();
        results.push(result);
        if failed {
            break;
        }
    }
    Out { engine, results, generation }
}

// ---- Avanzar ----

/// Encola la tarea que entrega o manda lo siguiente, si hay algo que hacer y no esta ya.
fn schedule(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared) {
    {
        let mut s = d.borrow_mut();
        let idle = s.done.is_empty() && (s.busy || s.queue.is_empty());
        if s.status == Status::Closed || s.scheduled || s.stalled || idle {
            return;
        }
        s.scheduled = true;
    }
    let (held, d) = (rt.root(object), d.clone());
    sillar_webapi_core::eventloop::queue_task(cx, Box::new(move |cx, rt| step(cx, rt, &held, &d)));
}

/// Entrega una cosa hecha y, sin nada mas que entregar, manda la tanda siguiente.
fn step(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared) -> Res<()> {
    d.borrow_mut().scheduled = false;
    loop {
        let Some(done) = d.borrow_mut().done.pop_front() else { break };
        match done {
            Done::Ready => {
                let mut s = d.borrow_mut();
                (s.base, s.frames) = (None, 0);
                continue;
            }
            Done::Packet { timestamp, delay, blocks } => deliver(cx, rt, held, d, (timestamp, delay), blocks)?,
            Done::Flushed => {
                let promise = {
                    let mut s = d.borrow_mut();
                    (s.base, s.frames) = (None, 0);
                    s.flushes.pop_front()
                };
                if let Some(p) = promise {
                    let p = p.get(rt);
                    rt.fulfill_promise(p, Value::UNDEFINED).map_err(|e| cx.jerr(e))?;
                }
            }
            Done::Failed(fail) => {
                let object = held.get(rt);
                return error(cx, rt, object, d, fail);
            }
        }
        break;
    }
    let send = {
        let s = d.borrow();
        s.status != Status::Closed && s.done.is_empty() && !s.busy && !s.queue.is_empty()
    };
    if send {
        dispatch(cx, rt, held, d)?;
    }
    let object = held.get(rt);
    schedule(cx, rt, object, d);
    Ok(())
}

/// Un trozo hecho: sale de la cola (`dequeue`) y da sus `AudioData`. Cualquier llamada de la pagina
/// en medio puede tirarlo todo. `at`: la marca del trozo y lo que el codec se traga al empezar.
fn deliver(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared, at: (i64, i64), blocks: Vec<(Block, Charge)>) -> Res<()> {
    let generation = {
        let mut s = d.borrow_mut();
        s.size = s.size.saturating_sub(1);
        if s.base.is_none() {
            // Como Chrome: con una marca negativa, la salida empieza donde acaba lo tragado.
            let (timestamp, delay) = at;
            let base = if timestamp < 0 { timestamp.saturating_add(delay) } else { timestamp };
            (s.base, s.frames) = (Some(base), 0);
        }
        s.generation
    };
    let object = held.get(rt);
    sillar_webapi_core::events::fire_at(cx, rt, object, "dequeue", false, false)?;
    for (block, charge) in blocks {
        if d.borrow().generation != generation {
            break;
        }
        let at = d.borrow_mut().stamp(block.rate, block.frames);
        let audio = Audio {
            samples: Some(Arc::new(Samples::new(block.data, charge))),
            format: block.format,
            rate: block.rate as f32,
            frames: block.frames,
            channels: block.channels,
            timestamp: at,
        };
        let value = cx.new_obj(rt, cx.c().get("AudioData"), ObjData::area_new(audio))?;
        let value = rt.root(value);
        let object = held.get(rt);
        let output = cx.slot_get(rt, object, "output")?;
        let value = value.get(rt);
        cx.invoke(rt, output, Value::UNDEFINED, &[value])?;
    }
    Ok(())
}

/// Apunta al decodificador entre los que esperan memoria.
fn stall(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared) -> Res<()> {
    let listed = {
        let mut s = d.borrow_mut();
        s.stalled = true;
        std::mem::replace(&mut s.listed, true)
    };
    if !listed {
        let object = held.get(rt);
        let waiting = rt.root(object);
        crate::with_jobs(cx, rt, |j| j.stalled.push(waiting))?;
    }
    Ok(())
}

/// Manda al otro hilo el principio de la cola; los mensajes se quedan en ella hasta que vuelven.
fn dispatch(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared) -> Res<()> {
    let decodes = d.borrow().queue.iter().take(BATCH).any(|m| matches!(m, Msg::Chunk(..)));
    let room = match decodes.then(|| Account::of(cx).charge(cx, rt, BATCH_OUT)).transpose() {
        Ok(c) => c,
        Err(e) if cx.is_term(e) => return Err(e),
        Err(_) => return stall(cx, rt, held, d),
    };
    let (work, bytes) = {
        let mut s = d.borrow_mut();
        let (mut tasks, mut bytes) = (Vec::new(), 0usize);
        for m in s.queue.iter().take(BATCH) {
            match m {
                Msg::Configure(c) => tasks.push(Task::Open(c.clone())),
                Msg::Chunk(chunk, _) => {
                    if !tasks.is_empty() && bytes + chunk.data.len() > BATCH_BYTES {
                        break;
                    }
                    bytes += chunk.data.len();
                    tasks.push(Task::Packet(chunk.data.clone()));
                }
                Msg::Flush => tasks.push(Task::Flush),
            }
        }
        (s.busy, s.room) = (true, room);
        s.stop = Arc::default();
        (Work { engine: s.engine.take(), tasks, generation: s.generation, stop: s.stop.clone() }, bytes)
    };
    let job = Job(Box::new(move || -> Box<dyn Any + Send> { Box::new(run(work)) }));
    let object = held.get(rt);
    // En un worker: aqui mismo, que ya es una tarea suya.
    if let Err(job) = crate::send(cx, rt, object, bytes, job)? {
        let out = (job.0)();
        let object = held.get(rt);
        let object = rt.root(object);
        arrived(cx, rt, &object, out)?;
    }
    Ok(())
}

/// Llega una tanda para `object`.
pub fn arrived(cx: &Cx, rt: &mut Runtime, held: &Rooted, out: Box<dyn Any + Send>) -> Res<()> {
    let object = held.get(rt);
    let Some(Decoder(d)) = crate::peek::<Decoder>(cx, rt, object) else { return Ok(()) };
    let Ok(out) = out.downcast::<Out>() else { return Ok(()) };
    let Out { engine, results, generation } = *out;
    // Cada resultado con su mensaje, que sale de la cola.
    let answered = {
        let mut s = d.borrow_mut();
        (s.busy, s.room) = (false, None);
        let mut answered = Vec::new();
        if generation == s.generation {
            s.engine = engine;
            for result in results {
                let Some(msg) = s.queue.pop_front() else { break };
                if let Msg::Chunk(chunk, _) = &msg {
                    s.bytes = s.bytes.saturating_sub(chunk.data.len());
                }
                answered.push((msg, result));
            }
        }
        answered
    };
    let mut opened = false;
    'results: for (msg, result) in answered {
        let done = match (msg, result) {
            (_, Err(fail)) => Done::Failed(fail),
            (Msg::Configure(_), Ok(_)) => {
                opened = true;
                Done::Ready
            }
            (Msg::Chunk(_, timestamp), Ok((blocks, delay))) => {
                let mut counted = Vec::with_capacity(blocks.len());
                for block in blocks {
                    match Account::of(cx).charge(cx, rt, block.data.len()) {
                        Ok(charge) => counted.push((block, charge)),
                        Err(e) if cx.is_term(e) => return Err(e),
                        // Un trozo suelto que da mas de lo apartado y de lo que queda.
                        Err(_) => {
                            d.borrow_mut().done.push_back(Done::Failed(NO_MEMORY));
                            break 'results;
                        }
                    }
                }
                Done::Packet { timestamp, delay, blocks: counted }
            }
            (Msg::Flush, Ok(_)) => Done::Flushed,
        };
        d.borrow_mut().done.push_back(done);
    }
    let size = d.borrow().engine.as_ref().map(Engine::bytes);
    if opened && let Some(size) = size {
        match Account::of(cx).charge(cx, rt, size) {
            Ok(c) => d.borrow_mut().charge = Some(c),
            Err(e) if cx.is_term(e) => return Err(e),
            Err(_) => d.borrow_mut().done.push_front(Done::Failed(NO_MEMORY)),
        }
    }
    let object = held.get(rt);
    schedule(cx, rt, object, &d);
    // El sitio apartado ha quedado libre.
    wake(cx, rt)
}

/// Vuelve a intentar lo de los decodificadores que esperaban memoria (se ha cerrado algo).
pub fn wake(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if cx.misc(rt, "codecJobs").is_undefined() {
        return Ok(());
    }
    let waiting = crate::with_jobs(cx, rt, |j| std::mem::take(&mut j.stalled))?.unwrap_or_default();
    for held in waiting {
        let object = held.get(rt);
        if let Some(Decoder(d)) = crate::peek::<Decoder>(cx, rt, object) {
            {
                let mut s = d.borrow_mut();
                (s.stalled, s.listed) = (false, false);
            }
            schedule(cx, rt, object, &d);
        } else if let Some(video) = crate::peek::<crate::video_decoder::Decoder>(cx, rt, object) {
            crate::video_decoder::unstall(cx, rt, object, &video);
        }
    }
    Ok(())
}

// ---- Tirar lo pendiente ----

/// Tira todo lo pendiente. Da las promesas de `flush()` y si quedaba algo en la cola.
fn shut(d: &Shared, status: Status) -> (Vec<Rooted>, bool) {
    let mut s = d.borrow_mut();
    s.stop.store(true, Ordering::Relaxed);
    s.generation = s.generation.wrapping_add(1);
    s.status = status;
    s.queue.clear();
    s.done.clear();
    let had = s.size > 0;
    (s.size, s.bytes, s.stalled, s.overflowed) = (0, 0, false, false);
    (s.engine, s.charge, s.room, s.base, s.frames) = (None, None, None, None, 0);
    (s.flushes.drain(..).collect(), had)
}

/// `dequeue` en una tarea: la cola se ha vaciado de golpe.
fn dequeued(cx: &Cx, rt: &mut Runtime, object: Value) {
    let held = rt.root(object);
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let object = held.get(rt);
            sillar_webapi_core::events::fire_at(cx, rt, object, "dequeue", false, false).map(drop)
        }),
    );
}

fn reject_all(cx: &Cx, rt: &mut Runtime, promises: Vec<Rooted>, error: Value) -> Res<()> {
    let error = rt.root(error);
    for p in promises {
        let (p, e) = (p.get(rt), error.get(rt));
        rt.reject_promise_with(p, e).map_err(|e| cx.jerr(e))?;
    }
    Ok(())
}

/// `reset()` y `close()`.
fn abort(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared, status: Status, why: &str) -> Res<()> {
    let (flushes, had) = shut(d, status);
    if had {
        dequeued(cx, rt, object);
    }
    let e = sillar_webapi_core::exc::dom_value(cx, rt, "AbortError", why);
    reject_all(cx, rt, flushes, e)
}

/// Un fallo sin vuelta atras: se cierra, avisa a `error` y las promesas de `flush()` fallan con lo
/// mismo.
fn error(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared, fail: Fail) -> Res<()> {
    if d.borrow().status == Status::Closed {
        return Ok(());
    }
    let held = rt.root(object);
    let (flushes, had) = shut(d, Status::Closed);
    let e = sillar_webapi_core::exc::dom_value(cx, rt, fail.0, fail.1);
    let e = rt.root(e);
    let object = held.get(rt);
    let callback = cx.slot_get(rt, object, "error")?;
    let value = e.get(rt);
    cx.invoke(rt, callback, Value::UNDEFINED, &[value])?;
    let value = e.get(rt);
    reject_all(cx, rt, flushes, value)?;
    if had {
        let object = held.get(rt);
        dequeued(cx, rt, object);
    }
    Ok(())
}

/// Demasiado pendiente: se cierra en una tarea, no dentro de la llamada.
fn overflow(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared) {
    if std::mem::replace(&mut d.borrow_mut().overflowed, true) {
        return;
    }
    let (held, d) = (rt.root(object), d.clone());
    let generation = d.borrow().generation;
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            if d.borrow().generation != generation {
                return Ok(());
            }
            let object = held.get(rt);
            error(cx, rt, object, &d, Fail("QuotaExceededError", "The decoder has too much pending work."))
        }),
    );
}

// ---- La interfaz ----

fn this(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<Shared> {
    crate::this::<Decoder>(cx, rt, call).map(|d| d.0)
}

/// `InvalidStateError` de un metodo llamado cuando no toca.
fn not_now(cx: &Cx, rt: &mut Runtime, method: &str, state: &str) -> Value {
    let article = if state == "closed" { "a" } else { "an" };
    dom_err(cx, rt, "InvalidStateError", &format!("Failed to execute '{method}' on '{NAME}': Cannot call '{method}' on {article} {state} codec."))
}

/// Un miembro `[EnforceRange] unsigned long` obligatorio.
fn unsigned(cx: &Cx, rt: &mut Runtime, v: Value, what: &str, member: &str) -> Res<u32> {
    if v.is_undefined() {
        return Err(missing(cx, rt, what, "AudioDecoderConfig", member));
    }
    let n = to_num(cx, rt, v)?;
    if !n.is_finite() || n.trunc() < 0.0 || n.trunc() > f64::from(u32::MAX) {
        return Err(cx.type_error(
            rt,
            &format!("Failed to {what}: Failed to read the '{member}' property from 'AudioDecoderConfig': Value is outside the 'unsigned long' value range."),
        ));
    }
    Ok(n as u32)
}

/// Un `AudioDecoderConfig`, leido entero (en orden alfabetico) y comprobado.
fn config(cx: &Cx, rt: &mut Runtime, v: Value, method: &str) -> Res<Config> {
    let what = format!("execute '{method}' on '{NAME}'");
    let o = dictionary(cx, rt, v, &what, "AudioDecoderConfig")?;
    let codec = dict_get(cx, rt, o, "codec")?;
    if codec.is_undefined() {
        return Err(missing(cx, rt, &what, "AudioDecoderConfig", "codec"));
    }
    let codec = to_str(cx, rt, codec)?;
    let d = dict_get(cx, rt, o, "description")?;
    let description = if d.is_undefined() {
        None
    } else {
        // Separado, tampoco vale. Se copia ya: lo que se lee despues puede cambiarlo.
        let bytes = if is_buffer(rt, d) { rt.allow_shared_bytes(d).filter(|b| b.len() <= MAX_CHUNK).map(std::borrow::Cow::into_owned) } else { None };
        match bytes {
            Some(b) => Some(b),
            None => return Err(cx.type_error(rt, &format!("Failed to {what}: The 'description' is not a usable ArrayBuffer or ArrayBufferView."))),
        }
    };
    let channels = dict_get(cx, rt, o, "numberOfChannels")?;
    let channels = unsigned(cx, rt, channels, &what, "numberOfChannels")?;
    let rate = dict_get(cx, rt, o, "sampleRate")?;
    let rate = unsigned(cx, rt, rate, &what, "sampleRate")?;
    let wrong = if codec.trim().is_empty() {
        Some("Invalid codec; codec is required.".to_string())
    } else if rate == 0 {
        Some("Invalid sample rate; sample rate must be non-zero, received 0.".to_string())
    } else if channels == 0 {
        Some("Invalid channel count; channel count must be non-zero, received 0.".to_string())
    } else {
        None
    };
    match wrong {
        Some(m) => Err(cx.type_error(rt, &format!("Failed to {what}: {m}"))),
        None => Ok(Config { codec: codec.into(), rate, channels, description }),
    }
}

fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let what = format!("construct '{NAME}'");
    need(cx, rt, call, 1, NAME)?;
    let init = call.arg(0);
    if !init.is_object() {
        return Err(cx.type_error(rt, &format!("Failed to {what}: The provided value is not of type 'AudioDecoderInit'.")));
    }
    let mut callbacks = Vec::new();
    for name in ["error", "output"] {
        let f = dict_get(cx, rt, init, name)?;
        if f.is_undefined() {
            return Err(missing(cx, rt, &what, "AudioDecoderInit", name));
        }
        if !is_callable(rt, f) {
            return Err(cx.type_error(
                rt,
                &format!("Failed to {what}: Failed to read the '{name}' property from 'AudioDecoderInit': The given value is not a function."),
            ));
        }
        callbacks.push((name, rt.root(f)));
    }
    let d: Shared = Rc::default();
    let object = cx.new_obj_for(rt, call, cx.c().get(NAME), ObjData::area_new(Decoder(d)))?;
    let object = rt.root(object);
    for (name, f) in callbacks {
        let (o, f) = (object.get(rt), f.get(rt));
        cx.slot_set(rt, o, name, f)?;
    }
    Ok(object.get(rt))
}

fn configure(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let d = this(cx, rt, call)?;
    need(cx, rt, call, 1, "configure' on 'AudioDecoder")?;
    let config = config(cx, rt, call.arg(0), "configure")?;
    if d.borrow().status == Status::Closed {
        return Err(not_now(cx, rt, "configure", "closed"));
    }
    let full = {
        let mut s = d.borrow_mut();
        s.status = Status::Configured;
        s.key = true;
        let full = s.queue.len() >= MAX_QUEUE;
        if !full {
            s.queue.push_back(Msg::Configure(Arc::new(config)));
        }
        full
    };
    if full {
        overflow(cx, rt, call.this, &d);
    }
    schedule(cx, rt, call.this, &d);
    Ok(Value::UNDEFINED)
}

fn decode(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let d = this(cx, rt, call)?;
    need(cx, rt, call, 1, "decode' on 'AudioDecoder")?;
    let Some(chunk) = crate::peek::<Chunk>(cx, rt, call.arg(0)).filter(|c| !c.video) else {
        return Err(cx.type_error(rt, "Failed to execute 'decode' on 'AudioDecoder': parameter 1 is not of type 'EncodedAudioChunk'."));
    };
    let status = d.borrow().status;
    match status {
        Status::Closed => return Err(not_now(cx, rt, "decode", "closed")),
        Status::Unconfigured => return Err(not_now(cx, rt, "decode", "unconfigured")),
        Status::Configured => {}
    }
    if d.borrow().key && !chunk.key {
        return Err(dom_err(cx, rt, "DataError", "Failed to execute 'decode' on 'AudioDecoder'"));
    }
    let full = {
        let mut s = d.borrow_mut();
        s.key = false;
        let len = chunk.bytes.data.len();
        let full = len > MAX_CHUNK || s.queue.len() >= MAX_QUEUE || s.bytes + len > MAX_QUEUE_BYTES;
        if !full {
            s.bytes += len;
            s.size += 1;
            s.queue.push_back(Msg::Chunk(chunk.bytes, chunk.timestamp));
            // Quiza ya queda memoria.
            s.stalled = false;
        }
        full
    };
    if full {
        overflow(cx, rt, call.this, &d);
    }
    schedule(cx, rt, call.this, &d);
    Ok(Value::UNDEFINED)
}

fn flush(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let p = rt.create_promise();
    let promise = rt.root(p);
    let asked = this(cx, rt, call).and_then(|d| {
        let status = d.borrow().status;
        match status {
            Status::Closed => Err(not_now(cx, rt, "flush", "closed")),
            Status::Unconfigured => Err(not_now(cx, rt, "flush", "unconfigured")),
            Status::Configured => Ok(d),
        }
    });
    let refused = match asked {
        Ok(d) => {
            let full = {
                let mut s = d.borrow_mut();
                s.key = true;
                s.stalled = false;
                // Con la cola llena la promesa falla con el error que cierra el decodificador.
                s.flushes.push_back(rt.root(promise.get(rt)));
                let full = s.queue.len() >= MAX_QUEUE;
                if !full {
                    s.queue.push_back(Msg::Flush);
                }
                full
            };
            if full {
                overflow(cx, rt, call.this, &d);
            }
            schedule(cx, rt, call.this, &d);
            None
        }
        Err(e) if cx.is_term(e) => return Err(e),
        Err(e) => Some(e),
    };
    if let Some(e) = refused {
        let p = promise.get(rt);
        rt.reject_promise_with(p, e).map_err(|e| cx.jerr(e))?;
    }
    Ok(promise.get(rt))
}

/// `isConfigSupported(config)`: la configuracion reconocida y si se decodifica.
fn is_config_supported(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let p = rt.create_promise();
    let promise = rt.root(p);
    match need(cx, rt, call, 1, "isConfigSupported' on 'AudioDecoder").and_then(|()| config(cx, rt, call.arg(0), "isConfigSupported")) {
        Ok(c) => {
            let supported = c.supported();
            let copy = rt.object();
            let copy = rt.root(copy);
            let set = |cx: &Cx, rt: &mut Runtime, to: &Rooted, name: &str, v: Value| {
                let to = to.get(rt);
                rt.define_property(to, name, v, true).map_err(|e| cx.jerr(e))
            };
            let codec = rt.string(&c.codec)?;
            set(cx, rt, &copy, "codec", codec)?;
            if let Some(d) = c.description {
                let buffer = rt.array_buffer_from_vec(d)?;
                set(cx, rt, &copy, "description", buffer)?;
            }
            set(cx, rt, &copy, "numberOfChannels", Value::number(f64::from(c.channels)))?;
            set(cx, rt, &copy, "sampleRate", Value::number(f64::from(c.rate)))?;
            let result = rt.object();
            let result = rt.root(result);
            let value = copy.get(rt);
            set(cx, rt, &result, "config", value)?;
            set(cx, rt, &result, "supported", Value::boolean(supported))?;
            let (p, value) = (promise.get(rt), result.get(rt));
            rt.fulfill_promise(p, value).map_err(|e| cx.jerr(e))?;
        }
        Err(e) if cx.is_term(e) => return Err(e),
        Err(e) => {
            let p = promise.get(rt);
            rt.reject_promise_with(p, e).map_err(|e| cx.jerr(e))?;
        }
    }
    Ok(promise.get(rt))
}

pub fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    let class = needs_argument(Cls::new(cx, NAME).parent(reg.get("EventTarget")));
    sillar_webapi_core::events::handler_props(class, &["dequeue"])
        .ctor(construct)
        .static_method("isConfigSupported", 1, is_config_supported)
        .getter("state", |cx, rt, call| {
            let status = this(cx, rt, call)?.borrow().status;
            sv(
                rt,
                match status {
                    Status::Unconfigured => "unconfigured",
                    Status::Configured => "configured",
                    Status::Closed => "closed",
                },
            )
        })
        .getter("decodeQueueSize", |cx, rt, call| Ok(Value::number(f64::from(this(cx, rt, call)?.borrow().size))))
        .method("configure", 1, configure)
        .method("decode", 1, decode)
        .method("flush", 0, flush)
        .method("reset", 0, |cx, rt, call| {
            let d = this(cx, rt, call)?;
            if d.borrow().status == Status::Closed {
                return Err(not_now(cx, rt, "reset", "closed"));
            }
            abort(cx, rt, call.this, &d, Status::Unconfigured, "Aborted due to reset()")?;
            Ok(Value::UNDEFINED)
        })
        .method("close", 0, |cx, rt, call| {
            let d = this(cx, rt, call)?;
            if d.borrow().status == Status::Closed {
                return Err(not_now(cx, rt, "close", "closed"));
            }
            abort(cx, rt, call.this, &d, Status::Closed, "Aborted due to close()")?;
            Ok(Value::UNDEFINED)
        })
        .obj(rt, reg);
}
