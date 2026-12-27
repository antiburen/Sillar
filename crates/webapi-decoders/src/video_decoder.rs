//! `VideoDecoder`: trozos H.264 que entran y `VideoFrame` que salen. Los decodifica el
//! integrador (`Host::codec_send`, en un navegador su proceso de medios) y contesta por
//! `Window::codec_event`.
//!
//! Lo pedido (`configure`, `decode`, `flush`) va en una cola que se manda en tareas, sin pasarse de
//! una ventana de trozos sin admitir. Lo que vuelve se entrega de uno en uno, cada uno en una
//! tarea. Un fotograma solo suelta su hueco (`Free`) cuando su memoria ya cuenta en `memory`: una
//! pagina que no los cierra frena a su decodificador, y a nadie mas.
//!
//! El decodificador del integrador (la sesion) se abre al mandar el primer `configure` y se
//! reutiliza tras `reset()` si la siguiente configuracion decodifica lo mismo.

use crate::chunk::{Bytes, Chunk};
use crate::color::ColorSpace;
use crate::memory::Account;
use crate::{dictionary, is_buffer, missing, needs_argument};
use sillar_js::{CallInfo, HostResult, Rooted, Runtime, Value};
use sillar_media::fmp4;
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_host::codecs::{CodecEvent, CodecFail, CodecOp, Picture};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

/// Llamadas sin atender de un decodificador, y los bytes de sus trozos.
const MAX_QUEUE: usize = 1 << 18;
const MAX_QUEUE_BYTES: usize = 64 << 20;
/// Un trozo, y una `description` (mayor, no se admite).
const MAX_CHUNK: usize = 16 << 20;
const MAX_DESCRIPTION: usize = 64 << 10;
/// Trozos mandados sin admitir y sus bytes (uno solo cabe siempre), y `flush` sin contestar.
const IN_FLIGHT: usize = 8;
const IN_FLIGHT_BYTES: usize = 16 << 20;
const FLUSHES: usize = 32;
/// Trozos mandados cuya marca se recuerda: muchos mas de los que un decodificador retiene.
const REMEMBERED: usize = 1024;
/// El mayor fotograma: lado y pixeles.
const MAX_SIDE: u32 = 8192;
const MAX_PIXELS: u64 = 7680 * 4320;

const NAME: &str = "VideoDecoder";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Status {
    #[default]
    Unconfigured,
    Configured,
    Closed,
}

/// Un `VideoDecoderConfig` ya leido.
struct Config {
    codec: String,
    coded: Option<(u32, u32)>,
    description: Option<Vec<u8>>,
    color: Option<ColorSpace>,
    aspect: Option<(u32, u32)>,
    flip: bool,
    acceleration: &'static str,
    latency: Option<bool>,
    rotation: f64,
}

/// El perfil y el nivel de `avc1.PPCCLL` o `avc3.PPCCLL`, si es un nombre H.264 completo.
fn avc_codec(codec: &str) -> Option<(u8, u8)> {
    let rest = codec.strip_prefix("avc1.").or_else(|| codec.strip_prefix("avc3."))?;
    if rest.len() != 6 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at| u8::from_str_radix(rest.get(at..at + 2)?, 16).ok();
    Some((byte(0)?, byte(4)?))
}

/// Los niveles de la norma (tabla A-1), por diez.
const LEVELS: [u8; 20] = [9, 10, 11, 12, 13, 20, 21, 22, 30, 31, 32, 40, 41, 42, 50, 51, 52, 60, 61, 62];

impl Config {
    /// La `description`, si hay algo en ella (vacia vale como si no estuviera).
    fn avcc(&self) -> Option<&[u8]> {
        self.description.as_deref().filter(|d| !d.is_empty())
    }

    /// Bytes de longitud de cada NAL de sus trozos; `None` si son Annex B (o el `avcC` no se
    /// entiende, que ya lo dira `refusal`).
    fn nal_length(&self) -> Option<usize> {
        fmp4::avc_parameter_sets(self.avcc()?).map(|a| a.0)
    }

    /// Por que no se admite (sin mirar `avcC`): el nombre no se conoce, o la configuracion.
    fn unsupported(&self, cx: &Cx) -> Option<&'static str> {
        const CONFIG: &str = "Unsupported configuration. Check isConfigSupported() prior to calling configure().";
        let Some((profile, level)) = avc_codec(&self.codec) else { return Some("Unknown or ambiguous codec name.") };
        // Baseline, Main y High de 8 bits.
        let fits = |(w, h): (u32, u32)| w <= MAX_SIDE && h <= MAX_SIDE && u64::from(w) * u64::from(h) <= MAX_PIXELS;
        let refused = !matches!(profile, 66 | 77 | 100)
            || !LEVELS.contains(&level)
            || self.acceleration == "prefer-hardware"
            || self.coded.is_some_and(|c| !fits(c))
            || self.description.as_ref().is_some_and(|d| d.len() > MAX_DESCRIPTION)
            || !cx.host().video_decodes();
        refused.then_some(CONFIG)
    }

    /// Lo que impide abrirlo.
    fn refusal(&self, cx: &Cx) -> Option<&'static str> {
        if let Some(why) = self.unsupported(cx) {
            return Some(why);
        }
        let parsed = self.avcc().map(|d| (d[0] == 1, fmp4::avc_parameter_sets(d).is_some_and(|a| !a.1.is_empty())));
        parsed.filter(|p| *p != (true, true)).map(|_| "Failed to parse avcC.")
    }

    /// El decodificador abierto con `self` decodifica tambien `other`.
    fn same_decoder(&self, other: &Config) -> bool {
        self.codec == other.codec && self.coded == other.coded && self.avcc() == other.avcc()
    }
}

/// Si el trozo empieza una secuencia: un IDR, o un SEI de punto de recuperacion. Uno cuyas
/// longitudes no cuadran (o con un NAL vacio) pasa: lo rechaza el decodificador, como en Chrome.
fn starts_sequence(data: &[u8], nal_length: Option<usize>) -> bool {
    let key = |nal: &[u8]| match nal.split_first() {
        Some((h, _)) if h & 0x1f == 5 => true,
        Some((h, rest)) if h & 0x1f == 6 => recovery_point(rest),
        _ => false,
    };
    if data.is_empty() {
        return true;
    }
    match nal_length {
        Some(n) => {
            let mut at = 0;
            while at < data.len() {
                let Some(len) = data.get(at..at + n).map(|l| l.iter().fold(0usize, |a, b| (a << 8) | usize::from(*b))) else { return true };
                let Some(nal) = data.get(at + n..(at + n).saturating_add(len)).filter(|nal| !nal.is_empty()) else { return true };
                if key(nal) {
                    return true;
                }
                at += n + len;
            }
            false
        }
        None => data.windows(3).enumerate().filter(|(_, w)| *w == [0, 0, 1]).any(|(i, _)| key(&data[i + 3..])),
    }
}

/// Si entre los mensajes SEI hay un punto de recuperacion (tipo 6).
fn recovery_point(nal: &[u8]) -> bool {
    // Sin los bytes que evitan falsos arranques (`00 00 03`).
    let mut zeros = 0;
    let plain: Vec<u8> = nal
        .iter()
        .take(4096)
        .filter(|&&b| {
            let escape = zeros >= 2 && b == 3;
            zeros = if b == 0 { zeros + 1 } else { 0 };
            !escape
        })
        .copied()
        .collect();
    let mut sei = &plain[..];
    // Tipo y tamano: bytes a 255 que suman, y uno que cierra.
    let number = |from: &mut &[u8]| {
        let mut total = 0usize;
        loop {
            let (b, rest) = from.split_first()?;
            (total, *from) = (total + usize::from(*b), rest);
            if *b != 255 {
                return Some(total);
            }
        }
    };
    loop {
        let (Some(kind), Some(size)) = (number(&mut sei), number(&mut sei)) else { return false };
        if kind == 6 {
            return true;
        }
        let Some(rest) = sei.get(size..) else { return false };
        sei = rest;
    }
}

/// Lo pedido y aun sin mandar.
enum Msg {
    Configure(Rc<Config>),
    Chunk { bytes: Arc<Bytes>, key: bool, timestamp: i64, duration: Option<u64> },
    Flush,
}

/// Lo llegado y aun sin contar a la pagina.
enum Done {
    Dequeue,
    Picture(Picture),
    Flushed,
    Failed(&'static str, &'static str),
}

/// Lo que se recuerda de un trozo mandado, para su fotograma.
struct Sent {
    number: u32,
    timestamp: i64,
    duration: Option<u64>,
    config: Rc<Config>,
}

/// El decodificador abierto en el integrador.
struct Session {
    id: u32,
    config: Rc<Config>,
    generation: u32,
    /// Trozos sin admitir: numero y bytes.
    in_flight: VecDeque<(u32, usize)>,
    in_flight_bytes: usize,
    /// Los `flush` sin contestar, en orden; `true`: el de una reconfiguracion.
    flushing: VecDeque<bool>,
    /// Hay trozos mandados tras el ultimo `flush`.
    dirty: bool,
    /// Se ha mandado algo tras el ultimo `Reset`: un `reset()` tiene que decirlo.
    used: bool,
    number: u32,
    sent: VecDeque<Sent>,
}

#[derive(Default)]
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
    /// La ultima configuracion pedida.
    latest: Option<Rc<Config>>,
    session: Option<Session>,
    done: VecDeque<Done>,
    /// Hay una tarea encolada.
    scheduled: bool,
    /// La cola no avanza hasta que llegue algo.
    blocked: bool,
    /// Esperando memoria, y apuntado en la lista de los que esperan.
    stalled: bool,
    listed: bool,
    overflowed: bool,
    /// Cambia al tirar lo pendiente.
    epoch: u32,
}

type Shared = Rc<RefCell<State>>;

#[derive(Clone)]
pub(crate) struct Decoder(Shared);

fn send(cx: &Cx, id: u32, op: CodecOp) {
    if let Some(op) = sillar_webapi_core::worker::codec_up(cx, id, op) {
        cx.host().codec_send(id, op);
    }
}

// ---- Avanzar ----

/// Encola la tarea que entrega o manda lo siguiente, si hay algo que hacer y no esta ya.
fn schedule(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared) {
    {
        let mut s = d.borrow_mut();
        let idle = s.done.is_empty() && (s.blocked || s.queue.is_empty());
        if s.status == Status::Closed || s.scheduled || s.stalled || idle {
            return;
        }
        s.scheduled = true;
    }
    let (held, d) = (rt.root(object), d.clone());
    sillar_webapi_core::eventloop::queue_task(cx, Box::new(move |cx, rt| step(cx, rt, &held, &d)));
}

/// Entrega una cosa llegada y, sin nada mas que entregar, manda lo que quepa.
fn step(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared) -> Res<()> {
    d.borrow_mut().scheduled = false;
    let next = d.borrow_mut().done.pop_front();
    match next {
        Some(Done::Dequeue) => {
            let object = held.get(rt);
            sillar_webapi_core::events::fire_at(cx, rt, object, "dequeue", false, false)?;
        }
        Some(Done::Picture(picture)) => deliver(cx, rt, held, d, picture)?,
        Some(Done::Flushed) => {
            let promise = d.borrow_mut().flushes.pop_front();
            if let Some(p) = promise {
                let p = p.get(rt);
                rt.fulfill_promise(p, Value::UNDEFINED).map_err(|e| cx.jerr(e))?;
            }
        }
        Some(Done::Failed(name, message)) => {
            let object = held.get(rt);
            return error(cx, rt, object, d, (name, message));
        }
        None => {}
    }
    let send = {
        let s = d.borrow();
        s.status == Status::Configured && s.done.is_empty() && !s.blocked
    };
    if send {
        pump(cx, rt, held, d)?;
    }
    let object = held.get(rt);
    schedule(cx, rt, object, d);
    Ok(())
}

/// Lo que toca hacer con el principio de la cola.
enum Next {
    Send(u32, CodecOp),
    /// Abrir una sesion para esa configuracion.
    Open(Rc<Config>),
    Refuse(&'static str),
    Wait,
}

/// Manda el principio de la cola mientras quepa.
fn pump(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared) -> Res<()> {
    loop {
        let next = {
            let mut guard = d.borrow_mut();
            let s = &mut *guard;
            match s.queue.front() {
                None => return Ok(()),
                Some(Msg::Configure(c)) => {
                    let config = c.clone();
                    match &mut s.session {
                        // Antes, todo lo de la anterior.
                        Some(open) if open.dirty => {
                            open.dirty = false;
                            open.flushing.push_back(true);
                            open.used = true;
                            let id = open.id;
                            drop(guard);
                            send(cx, id, CodecOp::Flush);
                            continue;
                        }
                        Some(open) if !open.flushing.is_empty() => Next::Wait,
                        open => match config.refusal(cx) {
                            Some(why) => Next::Refuse(why),
                            None => {
                                s.queue.pop_front();
                                match open.as_mut().filter(|o| o.config.same_decoder(&config)) {
                                    Some(open) => {
                                        open.config = config;
                                        continue;
                                    }
                                    None => Next::Open(config),
                                }
                            }
                        },
                    }
                }
                Some(Msg::Chunk { bytes, .. }) => {
                    let len = bytes.data.len();
                    match &mut s.session {
                        Some(open) if !open.in_flight.is_empty() && (open.in_flight.len() >= IN_FLIGHT || open.in_flight_bytes + len > IN_FLIGHT_BYTES) => {
                            Next::Wait
                        }
                        Some(open) => {
                            let Some(Msg::Chunk { bytes, key, timestamp, duration }) = s.queue.pop_front() else { return Ok(()) };
                            s.bytes = s.bytes.saturating_sub(len);
                            open.number = open.number.wrapping_add(1);
                            let number = open.number;
                            open.in_flight.push_back((number, len));
                            open.in_flight_bytes += len;
                            (open.dirty, open.used) = (true, true);
                            if open.sent.len() >= REMEMBERED {
                                open.sent.pop_front();
                            }
                            open.sent.push_back(Sent { number, timestamp, duration, config: open.config.clone() });
                            Next::Send(open.id, CodecOp::Chunk { number, key, data: bytes.data.clone() })
                        }
                        None => return Ok(()),
                    }
                }
                Some(Msg::Flush) => match &mut s.session {
                    Some(open) if open.flushing.len() >= FLUSHES => Next::Wait,
                    Some(open) => {
                        s.queue.pop_front();
                        open.flushing.push_back(false);
                        (open.dirty, open.used) = (false, true);
                        Next::Send(open.id, CodecOp::Flush)
                    }
                    None => return Ok(()),
                },
            }
        };
        match next {
            Next::Send(id, op) => send(cx, id, op),
            Next::Open(config) => open(cx, rt, held, d, config)?,
            Next::Refuse(why) => {
                d.borrow_mut().done.push_back(Done::Failed("NotSupportedError", why));
                d.borrow_mut().blocked = true;
                return Ok(());
            }
            Next::Wait => {
                d.borrow_mut().blocked = true;
                return Ok(());
            }
        }
    }
}

/// Cierra la sesion que hubiera y abre otra para `config`.
fn open(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared, config: Rc<Config>) -> Res<()> {
    forget(cx, rt, d)?;
    // Un marco en blanco no tiene a quien volver.
    if sillar_webapi_core::blank::is_blank_frame(cx) {
        let mut s = d.borrow_mut();
        s.done.push_back(Done::Failed("NotSupportedError", "Video decoding is not available in this document."));
        s.blocked = true;
        return Ok(());
    }
    let id = crate::with_jobs(cx, rt, |j| {
        j.next = j.next.wrapping_add(1);
        j.next
    })?
    .unwrap_or_default();
    let object = held.get(rt);
    let object = rt.root(object);
    crate::with_jobs(cx, rt, |j| j.video.push((id, object)))?;
    let (width, height) = config.coded.unwrap_or((0, 0));
    let description = config.avcc().map_or_else(Vec::new, <[u8]>::to_vec);
    d.borrow_mut().session = Some(Session {
        id,
        config,
        generation: 0,
        in_flight: VecDeque::new(),
        in_flight_bytes: 0,
        flushing: VecDeque::new(),
        dirty: false,
        used: false,
        number: 0,
        sent: VecDeque::new(),
    });
    send(cx, id, CodecOp::Open { width, height, config: description });
    Ok(())
}

/// Cierra la sesion, si la hay, y suelta el objeto.
fn forget(cx: &Cx, rt: &mut Runtime, d: &Shared) -> Res<()> {
    let Some(id) = d.borrow_mut().session.take().map(|s| s.id) else { return Ok(()) };
    send(cx, id, CodecOp::Close);
    crate::with_jobs(cx, rt, |j| j.video.retain(|v| v.0 != id))?;
    Ok(())
}

/// El tamano de presentacion: el visible, estirado a la proporcion pedida.
fn natural_size((w, h): (u32, u32), aspect: Option<(u32, u32)>) -> (u32, u32) {
    let Some((aw, ah)) = aspect else { return (w, h) };
    let (w64, h64, aw, ah) = (u64::from(w), u64::from(h), u64::from(aw), u64::from(ah));
    let round = |n: u64, d: u64| u32::try_from((n + d / 2) / d).unwrap_or(u32::MAX).max(1);
    if aw.saturating_mul(h64) >= w64.saturating_mul(ah) { (round(h64.saturating_mul(aw), ah), h) } else { (w, round(w64.saturating_mul(ah), aw)) }
}

/// El color que se le supone a lo que dice el decodificador.
fn color_of(matrix: u8, full_range: bool) -> ColorSpace {
    let (primaries, transfer, matrix) = match matrix {
        0 => ("smpte170m", "smpte170m", "smpte170m"),
        2 => ("bt2020", "bt709", "bt2020-ncl"),
        _ => ("bt709", "bt709", "bt709"),
    };
    ColorSpace { primaries: Some(primaries), transfer: Some(transfer), matrix: Some(matrix), full_range: Some(full_range) }
}

/// Un fotograma llegado: cuenta su memoria, suelta el hueco y lo da.
fn deliver(cx: &Cx, rt: &mut Runtime, held: &Rooted, d: &Shared, picture: Picture) -> Res<()> {
    let charge = match Account::of(cx).charge(cx, rt, picture.data.len()) {
        Ok(c) => c,
        Err(e) if cx.is_term(e) => return Err(e),
        Err(_) => {
            d.borrow_mut().done.push_front(Done::Picture(picture));
            return stall(cx, rt, held, d);
        }
    };
    let found = {
        let s = d.borrow();
        let open = s.session.as_ref();
        open.map(|o| (o.id, o.sent.iter().rev().find(|x| x.number == picture.number).map(|x| (x.timestamp, x.duration, x.config.clone()))))
    };
    let Some((id, sent)) = found else { return Ok(()) };
    send(cx, id, CodecOp::Free { memory: picture.memory, slot: picture.slot });
    let Some((timestamp, duration, config)) = sent else { return Ok(()) };
    let (x, y, w, h) = picture.visible;
    let rotation = crate::frame::quarter_of(config.rotation);
    let (dw, dh) = natural_size((w, h), config.aspect);
    let frame = crate::frame::decoded(crate::frame::Decoded {
        size: (picture.width, picture.height),
        data: picture.data,
        charge,
        visible: crate::layout::Rect { x, y, w, h },
        display: if rotation % 180 == 90 { (dh, dw) } else { (dw, dh) },
        rotation,
        flip: config.flip,
        timestamp,
        duration,
        color: config.color.unwrap_or_else(|| color_of(picture.matrix, picture.full_range)),
    });
    let value = cx.new_obj(rt, cx.c().get("VideoFrame"), ObjData::area_new(frame))?;
    let value = rt.root(value);
    let object = held.get(rt);
    let output = cx.slot_get(rt, object, "output")?;
    let value = value.get(rt);
    cx.invoke(rt, output, Value::UNDEFINED, &[value])?;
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

/// Se ha liberado memoria: vuelve a intentarlo.
pub(crate) fn unstall(cx: &Cx, rt: &mut Runtime, object: Value, d: &Decoder) {
    {
        let mut s = d.0.borrow_mut();
        (s.stalled, s.listed) = (false, false);
    }
    schedule(cx, rt, object, &d.0);
}

// ---- Lo que llega del integrador ----

/// Llega una novedad del decodificador `id` del integrador.
pub(crate) fn event(cx: &Cx, rt: &mut Runtime, id: u32, ev: CodecEvent) -> Res<()> {
    let found = crate::with_jobs(cx, rt, |j| j.video.iter().position(|v| v.0 == id).map(|i| j.video.swap_remove(i)))?.flatten();
    // Uno cerrado: lo que llegue ya no es de nadie.
    let Some((_, held)) = found else { return Ok(()) };
    let object = held.get(rt);
    let object = rt.root(object);
    crate::with_jobs(cx, rt, |j| j.video.push((id, held)))?;
    let value = object.get(rt);
    let Some(Decoder(d)) = crate::peek::<Decoder>(cx, rt, value) else { return Ok(()) };
    let mut free = None;
    let mut dropped = false;
    {
        let mut guard = d.borrow_mut();
        let s = &mut *guard;
        let configured = s.status == Status::Configured;
        let Some(open) = s.session.as_mut().filter(|o| o.id == id) else { return Ok(()) };
        match ev {
            CodecEvent::Picture(picture) => {
                // Uno de antes de un `reset()`: solo se devuelve su hueco.
                if picture.generation != open.generation || !configured {
                    free = Some(CodecOp::Free { memory: picture.memory, slot: picture.slot });
                } else {
                    s.done.push_back(Done::Picture(picture));
                }
            }
            CodecEvent::Taken { generation, number } if generation == open.generation => {
                let mut taken = false;
                while let Some(&(_, len)) = open.in_flight.front().filter(|c| c.0 <= number) {
                    open.in_flight.pop_front();
                    open.in_flight_bytes -= len;
                    s.size = s.size.saturating_sub(1);
                    taken = true;
                }
                // Como mucho un `dequeue` por entregar.
                if taken && !s.done.iter().any(|d| matches!(d, Done::Dequeue)) {
                    s.done.push_back(Done::Dequeue);
                }
            }
            CodecEvent::Flushed { generation } if generation == open.generation => {
                if open.flushing.pop_front() == Some(false) {
                    s.done.push_back(Done::Flushed);
                }
            }
            CodecEvent::Failed(fail) => {
                if configured {
                    let (name, message) = match fail {
                        CodecFail::Data => ("EncodingError", "Decoder error."),
                        CodecFail::Unsupported => ("NotSupportedError", "The configuration is not supported."),
                        CodecFail::Resources => ("QuotaExceededError", "There are not enough resources for the decoder."),
                    };
                    s.done.push_back(Done::Failed(name, message));
                } else {
                    dropped = true;
                }
            }
            CodecEvent::Taken { .. } | CodecEvent::Flushed { .. } => {}
        }
        s.blocked = false;
    }
    if let Some(op) = free {
        send(cx, id, op);
    }
    if dropped {
        // Guardada para despues de un `reset()`: la siguiente configuracion abre otra.
        forget(cx, rt, &d)?;
    }
    let value = object.get(rt);
    schedule(cx, rt, value, &d);
    Ok(())
}

// ---- Tirar lo pendiente ----

/// Tira todo lo pendiente. Da las promesas de `flush()` y si quedaba algo en la cola.
fn shut(cx: &Cx, rt: &mut Runtime, d: &Shared, status: Status) -> Res<(Vec<Rooted>, bool)> {
    let (ops, flushes, had) = {
        let mut guard = d.borrow_mut();
        let s = &mut *guard;
        s.epoch = s.epoch.wrapping_add(1);
        s.status = status;
        let mut ops = Vec::new();
        if let Some(open) = &mut s.session {
            // Lo que no se llego a dar devuelve sus huecos.
            for done in &s.done {
                if let Done::Picture(p) = done {
                    ops.push((open.id, CodecOp::Free { memory: p.memory, slot: p.slot }));
                }
            }
            if status == Status::Unconfigured && std::mem::take(&mut open.used) {
                open.generation = open.generation.wrapping_add(1);
                ops.push((open.id, CodecOp::Reset { generation: open.generation }));
                open.in_flight.clear();
                open.flushing.clear();
                (open.in_flight_bytes, open.dirty) = (0, false);
            }
        }
        s.queue.clear();
        s.done.clear();
        let had = s.size > 0;
        (s.size, s.bytes, s.stalled, s.overflowed, s.blocked, s.latest) = (0, 0, false, false, false, None);
        (ops, s.flushes.drain(..).collect(), had)
    };
    for (id, op) in ops {
        send(cx, id, op);
    }
    if status == Status::Closed {
        forget(cx, rt, d)?;
    }
    Ok((flushes, had))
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
    let held = rt.root(object);
    let (flushes, had) = shut(cx, rt, d, status)?;
    let e = sillar_webapi_core::exc::dom_value(cx, rt, "AbortError", why);
    reject_all(cx, rt, flushes, e)?;
    if had {
        let object = held.get(rt);
        dequeued(cx, rt, object);
    }
    Ok(())
}

/// Un fallo sin vuelta atras: se cierra, avisa a `error` y las promesas de `flush()` fallan con lo
/// mismo.
fn error(cx: &Cx, rt: &mut Runtime, object: Value, d: &Shared, fail: (&str, &str)) -> Res<()> {
    if d.borrow().status == Status::Closed {
        return Ok(());
    }
    let held = rt.root(object);
    let (flushes, had) = shut(cx, rt, d, Status::Closed)?;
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
    let epoch = d.borrow().epoch;
    sillar_webapi_core::eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            if d.borrow().epoch != epoch {
                return Ok(());
            }
            let object = held.get(rt);
            error(cx, rt, object, &d, ("QuotaExceededError", "The decoder has too much pending work."))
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

/// `[EnforceRange] unsigned long` de un miembro opcional.
fn size_member(cx: &Cx, rt: &mut Runtime, o: Value, what: &str, member: &str) -> Res<Option<u32>> {
    let v = dict_get(cx, rt, o, member)?;
    if v.is_undefined() {
        return Ok(None);
    }
    let n = to_num(cx, rt, v)?;
    let t = n.trunc();
    if !n.is_finite() || t < 0.0 || t > f64::from(u32::MAX) {
        let why = format!("Failed to read the '{member}' property from 'VideoDecoderConfig': Value is outside the 'unsigned long' value range.");
        return Err(cx.type_error(rt, &format!("Failed to {what}: {why}")));
    }
    Ok(Some(t as u32))
}

/// Dos medidas que van juntas y no pueden ser cero.
fn pair(cx: &Cx, rt: &mut Runtime, what: &str, names: (&str, &str), a: Option<u32>, b: Option<u32>, zero: &str) -> Res<Option<(u32, u32)>> {
    let lone = match (a, b) {
        (None, None) => return Ok(None),
        (Some(a), Some(b)) if a > 0 && b > 0 => return Ok(Some((a, b))),
        (Some(a), Some(b)) => return Err(cx.type_error(rt, &format!("Failed to {what}: Invalid {zero} ({a}, {b})."))),
        (Some(_), None) => names,
        (None, Some(_)) => (names.1, names.0),
    };
    Err(cx.type_error(rt, &format!("Failed to {what}: Invalid config, {} specified without {}.", lone.0, lone.1)))
}

/// Un `VideoDecoderConfig`, leido entero (en orden alfabetico) y comprobado.
fn config(cx: &Cx, rt: &mut Runtime, v: Value, method: &str) -> Res<Config> {
    let what = format!("execute '{method}' on '{NAME}'");
    let o = dictionary(cx, rt, v, &what, "VideoDecoderConfig")?;
    let codec = dict_get(cx, rt, o, "codec")?;
    if codec.is_undefined() {
        return Err(missing(cx, rt, &what, "VideoDecoderConfig", "codec"));
    }
    let codec = to_str(cx, rt, codec)?.to_string();
    let height = size_member(cx, rt, o, &what, "codedHeight")?;
    let width = size_member(cx, rt, o, &what, "codedWidth")?;
    let color = match dict_get(cx, rt, o, "colorSpace")? {
        v if v.is_undefined() || v.is_null() => None,
        v => {
            let v = dictionary(cx, rt, v, &what, "VideoColorSpaceInit")?;
            Some(ColorSpace::read(cx, rt, v, &what)?)
        }
    };
    let d = dict_get(cx, rt, o, "description")?;
    let description = if d.is_undefined() {
        None
    } else if !is_buffer(rt, d) {
        return Err(cx.type_error(
            rt,
            &format!("Failed to {what}: Failed to read the 'description' property from 'VideoDecoderConfig': The provided value is not of type '([AllowShared] ArrayBuffer or [AllowShared] ArrayBufferView)'."),
        ));
    } else {
        // Se copia ya: lo que se lee despues puede cambiarla. De una demasiado larga basta saberlo.
        match rt.allow_shared_bytes(d) {
            Some(b) => Some(b[..b.len().min(MAX_DESCRIPTION + 1)].to_vec()),
            None => return Err(cx.type_error(rt, &format!("Failed to {what}: description is detached."))),
        }
    };
    let aspect_h = size_member(cx, rt, o, &what, "displayAspectHeight")?;
    let aspect_w = size_member(cx, rt, o, &what, "displayAspectWidth")?;
    let flip = dict_bool(cx, rt, o, "flip", false)?;
    let acceleration = match dict_get(cx, rt, o, "hardwareAcceleration")? {
        v if v.is_undefined() => "no-preference",
        v => {
            let what = format!("{what}: Failed to read the 'hardwareAcceleration' property from 'VideoDecoderConfig'");
            crate::choice(cx, rt, v, &["no-preference", "prefer-hardware", "prefer-software"], &what, "HardwarePreference")?
        }
    };
    let latency = match dict_get(cx, rt, o, "optimizeForLatency")? {
        v if v.is_undefined() => None,
        v => Some(to_bool(rt, v)),
    };
    let rotation = match dict_get(cx, rt, o, "rotation")? {
        v if v.is_undefined() => 0.0,
        v => to_num(cx, rt, v)?,
    };
    if !rotation.is_finite() {
        return Err(cx.type_error(
            rt,
            &format!("Failed to {what}: Failed to read the 'rotation' property from 'VideoDecoderConfig': The provided double value is non-finite."),
        ));
    }
    if codec.trim().is_empty() {
        return Err(cx.type_error(rt, &format!("Failed to {what}: Invalid codec; codec is required.")));
    }
    let coded = pair(cx, rt, &what, ("codedWidth", "codedHeight"), width, height, "coded size")?;
    let aspect = pair(cx, rt, &what, ("displayAspectWidth", "displayAspectHeight"), aspect_w, aspect_h, "display aspect")?;
    Ok(Config { codec, coded, description, color, aspect, flip, acceleration, latency, rotation })
}

fn construct(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let what = format!("construct '{NAME}'");
    need(cx, rt, call, 1, NAME)?;
    let init = call.arg(0);
    if !init.is_object() {
        return Err(cx.type_error(rt, &format!("Failed to {what}: The provided value is not of type 'VideoDecoderInit'.")));
    }
    let mut callbacks = Vec::new();
    for name in ["error", "output"] {
        let f = dict_get(cx, rt, init, name)?;
        if f.is_undefined() {
            return Err(missing(cx, rt, &what, "VideoDecoderInit", name));
        }
        if !is_callable(rt, f) {
            return Err(cx.type_error(
                rt,
                &format!("Failed to {what}: Failed to read the '{name}' property from 'VideoDecoderInit': The given value is not a function."),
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
    need(cx, rt, call, 1, "configure' on 'VideoDecoder")?;
    let config = Rc::new(config(cx, rt, call.arg(0), "configure")?);
    if d.borrow().status == Status::Closed {
        return Err(not_now(cx, rt, "configure", "closed"));
    }
    let full = {
        let mut s = d.borrow_mut();
        s.status = Status::Configured;
        s.key = true;
        s.latest = Some(config.clone());
        let full = s.queue.len() >= MAX_QUEUE;
        if !full {
            s.queue.push_back(Msg::Configure(config));
        }
        full
    };
    if full {
        overflow(cx, rt, call.this, &d);
    }
    schedule(cx, rt, call.this, &d);
    Ok(Value::UNDEFINED)
}

/// Por que no vale como primer trozo, si no vale.
fn not_a_key(chunk: &Chunk, config: &Config) -> Option<&'static str> {
    if !chunk.key {
        return Some("A key frame is required after configure() or flush().");
    }
    // Un nombre que no es H.264 falla al configurar, no aqui.
    if avc_codec(&config.codec).is_none() || (config.avcc().is_some() && config.nal_length().is_none()) {
        return None;
    }
    if starts_sequence(&chunk.bytes.data, config.nal_length()) {
        return None;
    }
    Some(if config.avcc().is_some() {
        "An EncodedVideoChunk was marked as type `key` but wasn't a key frame. A key frame is required after configure() or flush()."
    } else {
        "A key frame is required after configure() or flush(). If you're using AVC formatted H.264 you must fill out the description field in the VideoDecoderConfig."
    })
}

fn decode(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let d = this(cx, rt, call)?;
    need(cx, rt, call, 1, "decode' on 'VideoDecoder")?;
    let Some(chunk) = crate::peek::<Chunk>(cx, rt, call.arg(0)).filter(|c| c.video) else {
        return Err(cx.type_error(rt, "Failed to execute 'decode' on 'VideoDecoder': parameter 1 is not of type 'EncodedVideoChunk'."));
    };
    let status = d.borrow().status;
    match status {
        Status::Closed => return Err(not_now(cx, rt, "decode", "closed")),
        Status::Unconfigured => return Err(not_now(cx, rt, "decode", "unconfigured")),
        Status::Configured => {}
    }
    let refused = {
        let s = d.borrow();
        s.latest.as_ref().filter(|_| s.key).and_then(|c| not_a_key(&chunk, c))
    };
    if let Some(why) = refused {
        return Err(dom_err(cx, rt, "DataError", &format!("Failed to execute 'decode' on 'VideoDecoder': {why}")));
    }
    let full = {
        let mut s = d.borrow_mut();
        s.key = false;
        let len = chunk.bytes.data.len();
        let full = len > MAX_CHUNK || s.queue.len() >= MAX_QUEUE || s.bytes + len > MAX_QUEUE_BYTES;
        if !full {
            s.bytes += len;
            s.size += 1;
            s.queue.push_back(Msg::Chunk { bytes: chunk.bytes, key: chunk.key, timestamp: chunk.timestamp, duration: chunk.duration });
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

/// La copia de la configuracion reconocida que da `isConfigSupported`.
fn copy_of(cx: &Cx, rt: &mut Runtime, c: Config) -> Res<Value> {
    let copy = rt.object();
    let copy = rt.root(copy);
    let set = |cx: &Cx, rt: &mut Runtime, to: &Rooted, name: &str, v: Value| {
        let to = to.get(rt);
        rt.define_property(to, name, v, true).map_err(|e| cx.jerr(e))
    };
    let codec = rt.string(&c.codec)?;
    set(cx, rt, &copy, "codec", codec)?;
    if let Some((w, h)) = c.coded {
        set(cx, rt, &copy, "codedHeight", Value::number(f64::from(h)))?;
        set(cx, rt, &copy, "codedWidth", Value::number(f64::from(w)))?;
    }
    if let Some(color) = c.color {
        let o = rt.object();
        let o = rt.root(o);
        let full = color.full_range.map_or(Value::NULL, Value::boolean);
        set(cx, rt, &o, "fullRange", full)?;
        for (name, v) in [("matrix", color.matrix), ("primaries", color.primaries), ("transfer", color.transfer)] {
            let v = match v {
                Some(v) => rt.string(v)?,
                None => Value::NULL,
            };
            set(cx, rt, &o, name, v)?;
        }
        let v = o.get(rt);
        set(cx, rt, &copy, "colorSpace", v)?;
    }
    if let Some(d) = c.description {
        let buffer = rt.array_buffer_from_vec(d)?;
        set(cx, rt, &copy, "description", buffer)?;
    }
    if let Some((w, h)) = c.aspect {
        set(cx, rt, &copy, "displayAspectHeight", Value::number(f64::from(h)))?;
        set(cx, rt, &copy, "displayAspectWidth", Value::number(f64::from(w)))?;
    }
    set(cx, rt, &copy, "flip", Value::boolean(c.flip))?;
    let acceleration = rt.string(c.acceleration)?;
    set(cx, rt, &copy, "hardwareAcceleration", acceleration)?;
    if let Some(latency) = c.latency {
        set(cx, rt, &copy, "optimizeForLatency", Value::boolean(latency))?;
    }
    set(cx, rt, &copy, "rotation", Value::number(c.rotation))?;
    Ok(copy.get(rt))
}

/// `isConfigSupported(config)`: la configuracion reconocida y si se decodifica. No abre nada: lo
/// que decodifica el equipo ya lo anuncio el integrador.
fn is_config_supported(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let p = rt.create_promise();
    let promise = rt.root(p);
    match need(cx, rt, call, 1, "isConfigSupported' on 'VideoDecoder").and_then(|()| config(cx, rt, call.arg(0), "isConfigSupported")) {
        Ok(c) => {
            let supported = c.unsupported(cx).is_none();
            let copy = copy_of(cx, rt, c)?;
            let copy = rt.root(copy);
            let result = rt.object();
            let result = rt.root(result);
            for (name, v) in [("config", copy.get(rt)), ("supported", Value::boolean(supported))] {
                let to = result.get(rt);
                rt.define_property(to, name, v, true).map_err(|e| cx.jerr(e))?;
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Lo que puede empezar una secuencia, en los dos formatos.
    #[test]
    fn a_key_chunk_has_an_idr_or_a_recovery_point() {
        let annexb = |nals: &[&[u8]]| nals.iter().flat_map(|n| [&[0u8, 0, 0, 1][..], n].concat()).collect::<Vec<u8>>();
        let avcc = |nals: &[&[u8]]| nals.iter().flat_map(|n| [&(n.len() as u32).to_be_bytes()[..], n].concat()).collect::<Vec<u8>>();
        let (sps, idr, slice): (&[u8], &[u8], &[u8]) = (&[0x67, 1, 2], &[0x65, 9], &[0x41, 9]);
        // SEI: un mensaje de tipo 5 (de 2 bytes) y detras el punto de recuperacion (tipo 6).
        let recovery: &[u8] = &[0x06, 5, 2, 0, 0, 6, 1, 0xC4, 0x80];
        let other: &[u8] = &[0x06, 5, 1, 0, 0x80];
        for make in [&annexb as &dyn Fn(&[&[u8]]) -> Vec<u8>, &avcc] {
            let length = (make(&[]).is_empty() && make(&[idr]).starts_with(&[0, 0, 0, 2])).then_some(4);
            assert!(starts_sequence(&make(&[sps, idr]), length));
            assert!(starts_sequence(&make(&[recovery, slice]), length));
            assert!(!starts_sequence(&make(&[sps, other, slice]), length));
            // Con un mensaje anterior que lleva `00 00 03 00` (tres ceros).
            assert!(starts_sequence(&make(&[&[0x06, 5, 3, 0, 0, 3, 0, 6, 1, 0xC4, 0x80], slice]), length));
        }
        // Vacio o con longitudes falsas: que lo rechace el decodificador.
        assert!(starts_sequence(&[], Some(4)));
        assert!(starts_sequence(&[0, 0, 0, 9, 0x41], Some(4)));
        assert!(starts_sequence(&[0, 0, 0, 0], Some(4)));
        assert!(!starts_sequence(&[0, 0, 0, 2, 0x41, 1], None));
    }

    #[test]
    fn codec_names_and_display_sizes() {
        assert_eq!(avc_codec("avc1.64000b"), Some((100, 11)));
        assert_eq!(avc_codec("avc3.4D401F"), Some((77, 31)));
        for bad in ["avc1", "avc1.64", "AVC1.64000B", "avc1.6400zz", "vp8"] {
            assert_eq!(avc_codec(bad), None, "{bad}");
        }
        assert_eq!(natural_size((320, 240), None), (320, 240));
        assert_eq!(natural_size((320, 240), Some((2, 1))), (480, 240));
        assert_eq!(natural_size((320, 240), Some((1, 1))), (320, 320));
        assert_eq!(natural_size((1, 1), Some((1, u32::MAX))).0, 1);
    }
}
