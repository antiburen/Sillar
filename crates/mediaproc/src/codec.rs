//! Decodificadores sueltos (`VideoDecoder` de WebCodecs): cada uno en su hilo, con los trozos que
//! le manda el navegador y sus fotogramas en los huecos de una memoria que el navegador crea.
//!
//! El decodificador solo para por si mismo: sin hueco libre guarda un fotograma y no toma mas
//! trozos, sin que el canal ni los demas decodificadores o reproductores lo noten. Quien manda
//! los trozos espera a `CodecTaken` para mandar mas.
//!
//! Media Foundation decodifica con baja latencia: el orden de presentacion sale bien tambien con
//! fotogramas B (lo que retiene son los que el flujo permite reordenar), y cada fotograma lleva la
//! marca del trozo del que salio, que aqui es su numero.

use crate::media::Shm;
use sillar_media::fmp4;
use sillar_media::shared::SharedBytes;
use sillar_protocol::gpu::VIDEO_CODEC_H264;
use sillar_protocol::media::{FromMedia, MAX_CODEC_SLOTS, MAX_CODECS, MIN_CODEC_SLOTS, ToMedia, codec_slot_len};
use sillar_sys::ipc::{Channel, SharedAccess, SharedHandle, SharedMemory};
use sillar_sys::media::{ColorMatrix, Packet, PixelLayout, VideoDecoder, VideoFrame};
use sillar_sys::wait;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// Motivos de `CodecError`.
const BROKEN: u8 = 1;
const UNSUPPORTED: u8 = 2;
const RESOURCES: u8 = 3;

/// Sin trozos este tiempo, un decodificador suelta sus huecos.
const IDLE: Duration = Duration::from_secs(10);
/// Bytes de trozos sin decodificar que se guardan: quien manda respeta una ventana mucho menor.
const MAX_QUEUED: usize = 64 << 20;
/// Segundos que un paso dentro del sistema puede durar.
const STUCK_SECONDS: u32 = 10;
/// Unidades de tiempo del sistema por numero de trozo.
const TICKS: i64 = 10_000;

enum Cmd {
    Chunk { number: u32, key: bool, data: Vec<u8> },
    Memory(Memory),
    Free { memory: u32, slot: u32 },
    Flush,
    Reset(u32),
}

/// Los huecos de un decodificador. Al soltarla se le dice al navegador que no se escribira mas en
/// ella (`CodecUnmapped`), sea cual sea el motivo: el navegador la puede volver a dar.
struct Memory {
    decoder: u32,
    chan: Arc<Channel>,
    serial: u32,
    shm: Arc<Shm>,
    width: u32,
    height: u32,
    slots: u32,
    busy: [bool; MAX_CODEC_SLOTS as usize],
}

impl Drop for Memory {
    fn drop(&mut self) {
        unmapped(&self.chan, self.decoder, self.serial);
    }
}

fn unmapped(chan: &Channel, decoder: u32, memory: u32) {
    let _ = chan.send(&FromMedia::CodecUnmapped { decoder, memory }.encode());
}

struct Handle {
    tx: wait::Sender<Cmd>,
    /// El trozo que esta llegando por partes: su numero y lo recibido.
    partial: (u32, Vec<u8>),
}

/// Un decodificador bajo vigilancia: el paso en que esta (0: esperando) y los segundos en el.
struct Watched {
    decoder: u32,
    pulse: Weak<AtomicU32>,
    step: u32,
    seconds: u32,
}

#[derive(Clone, Default)]
pub(crate) struct Watch(Arc<Mutex<Vec<Watched>>>);

impl Watch {
    /// Cada segundo: avisa de los que llevan demasiado en un paso. Su hilo se queda ahi.
    pub(crate) fn tick(&self, chan: &Channel) {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).retain_mut(|w| {
            let Some(pulse) = w.pulse.upgrade() else { return false };
            let now = pulse.load(Ordering::Relaxed);
            if now == 0 || now != w.step {
                (w.step, w.seconds) = (now, 0);
                return true;
            }
            w.seconds += 1;
            if w.seconds < STUCK_SECONDS {
                return true;
            }
            let _ = chan.send(&FromMedia::CodecError { decoder: w.decoder, kind: RESOURCES }.encode());
            false
        });
    }
}

/// Los decodificadores sueltos de este proceso.
pub(crate) struct Codecs {
    chan: Arc<Channel>,
    map: HashMap<u32, Handle>,
    watch: Watch,
    idle: Duration,
    /// Como se crea cada uno (las pruebas ponen uno que no acaba).
    create: Create,
}

type Create = fn(u32, Arc<Channel>, (u32, u32), &[u8]) -> Result<Session, u8>;

impl Codecs {
    pub(crate) fn new(chan: Arc<Channel>, watch: Watch) -> Codecs {
        Codecs { chan, map: HashMap::new(), watch, idle: IDLE, create: Session::open }
    }

    fn fail(&mut self, decoder: u32, kind: u8) {
        self.map.remove(&decoder);
        let _ = self.chan.send(&FromMedia::CodecError { decoder, kind }.encode());
    }

    /// Atiende un mensaje `Codec*` (los demas no hacen nada).
    pub(crate) fn message(&mut self, m: ToMedia) {
        let (decoder, cmd) = match m {
            ToMedia::CodecOpen { decoder, codec, width, height, config } => return self.open(decoder, codec, (width, height), config.0),
            ToMedia::CodecChunk { decoder, number, offset, total, key, data } => {
                let Some(h) = self.map.get_mut(&decoder) else { return };
                if offset == 0 {
                    h.partial = (number, Vec::new());
                }
                if h.partial.0 != number || h.partial.1.len() != offset as usize {
                    return self.fail(decoder, BROKEN);
                }
                h.partial.1.extend_from_slice(&data.0);
                if h.partial.1.len() < total as usize {
                    return;
                }
                (decoder, Cmd::Chunk { number, key, data: std::mem::take(&mut h.partial.1) })
            }
            ToMedia::CodecFrames { decoder, memory, handle, len, slots, width, height } => {
                // Se abre aunque el decodificador ya no este: asi se cierra.
                let Ok(shm) = SharedMemory::open_received(SharedHandle(handle), len as usize, SharedAccess::ReadWrite) else {
                    return unmapped(&self.chan, decoder, memory);
                };
                return self.memory(decoder, memory, Arc::new(Shm(shm)), slots, (width, height));
            }
            ToMedia::CodecFree { decoder, memory, slot } => (decoder, Cmd::Free { memory, slot }),
            ToMedia::CodecFlush { decoder } => (decoder, Cmd::Flush),
            ToMedia::CodecReset { decoder, generation } => {
                if let Some(h) = self.map.get_mut(&decoder) {
                    h.partial = (0, Vec::new());
                }
                (decoder, Cmd::Reset(generation))
            }
            ToMedia::CodecClose { decoder } => {
                self.map.remove(&decoder);
                return;
            }
            _ => return,
        };
        // Uno que fallo ya no tiene hilo: lo que le quede por llegar se tira.
        if let Some(h) = self.map.get(&decoder) {
            let _ = h.tx.send(cmd);
        }
    }

    fn memory(&mut self, decoder: u32, serial: u32, shm: Arc<Shm>, slots: u32, (width, height): (u32, u32)) {
        // La de uno que ya no esta se suelta aqui mismo, y se dice.
        let memory = Memory { decoder, chan: self.chan.clone(), serial, shm, width, height, slots, busy: Default::default() };
        if let Some(h) = self.map.get(&decoder) {
            let _ = h.tx.send(Cmd::Memory(memory));
        }
    }

    fn open(&mut self, decoder: u32, codec: u8, size: (u32, u32), config: Vec<u8>) {
        self.map.remove(&decoder);
        if self.map.len() >= MAX_CODECS {
            return self.fail(decoder, RESOURCES);
        }
        if codec != VIDEO_CODEC_H264 {
            return self.fail(decoder, UNSUPPORTED);
        }
        let (tx, rx) = wait::channel();
        // Crear el decodificador en el sistema es su primer paso.
        let pulse = Arc::new(AtomicU32::new(1));
        let watched = Watched { decoder, pulse: Arc::downgrade(&pulse), step: 0, seconds: 0 };
        self.watch.0.lock().unwrap_or_else(|p| p.into_inner()).push(watched);
        let (chan, idle, create) = (self.chan.clone(), self.idle, self.create);
        let spawned = std::thread::Builder::new().name("sillar-codec".into()).spawn(move || {
            let created = create(decoder, chan.clone(), size, &config);
            pulse.store(0, Ordering::Relaxed);
            match created {
                Ok(mut s) => s.run(&rx, &pulse, idle),
                Err(kind) => {
                    let _ = chan.send(&FromMedia::CodecError { decoder, kind }.encode());
                }
            }
        });
        if spawned.is_err() {
            return self.fail(decoder, RESOURCES);
        }
        self.map.insert(decoder, Handle { tx, partial: (0, Vec::new()) });
    }
}

/// El hilo de un decodificador.
struct Session {
    id: u32,
    chan: Arc<Channel>,
    decoder: VideoDecoder,
    /// Con `avcC`: bytes de longitud de cada NAL y los conjuntos de parametros.
    avc: Option<(usize, Vec<Vec<u8>>)>,
    /// Trozos por decodificar (`Cmd::Chunk` y `Cmd::Flush`) y lo que ocupan.
    queue: VecDeque<Cmd>,
    queued: usize,
    /// El trozo que el decodificador aun no admitio.
    input: Option<(u32, Packet)>,
    /// El fotograma sacado que aun no tiene hueco.
    held: Option<VideoFrame>,
    draining: bool,
    generation: u32,
    memory: Option<Memory>,
    /// La memoria pedida que no ha llegado: numero, ancho, alto y huecos.
    asked: Option<(u32, u32, u32, u32)>,
    serial: u32,
}

impl Session {
    fn open(id: u32, chan: Arc<Channel>, (width, height): (u32, u32), config: &[u8]) -> Result<Session, u8> {
        let avc = match config {
            [] => None,
            [1, ..] => Some(fmp4::avc_parameter_sets(config).filter(|(_, sets)| !sets.is_empty()).ok_or(UNSUPPORTED)?),
            _ => return Err(UNSUPPORTED),
        };
        let mut header = Vec::new();
        for set in avc.iter().flat_map(|a| &a.1) {
            header.extend_from_slice(&[0, 0, 0, 1]);
            header.extend_from_slice(set);
        }
        // El tamano es orientativo: el decodificador sigue al del flujo.
        let (w, h) = if width == 0 { (1920, 1088) } else { (width.next_multiple_of(2), height.next_multiple_of(2)) };
        let decoder = VideoDecoder::h264(w, h, &header, true).map_err(|_| UNSUPPORTED)?;
        Ok(Session {
            id,
            chan,
            decoder,
            avc,
            queue: VecDeque::new(),
            queued: 0,
            input: None,
            held: None,
            draining: false,
            generation: 0,
            memory: None,
            asked: None,
            serial: 0,
        })
    }

    fn tell(&self, m: FromMedia) {
        let _ = self.chan.send(&m.encode());
    }

    fn run(&mut self, rx: &wait::Receiver<Cmd>, pulse: &AtomicU32, idle: Duration) {
        // El 1 fue la creacion.
        let mut step = 1u32;
        loop {
            // Antes de cada paso: un `reset` o un cierre no esperan a la cola.
            let waiting = match rx.try_recv() {
                Ok(cmd) => Some(cmd),
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => None,
            };
            let result = match waiting {
                Some(cmd) => self.command(cmd).map(|()| true),
                None => {
                    step = step.wrapping_add(1).max(1);
                    pulse.store(step, Ordering::Relaxed);
                    let r = self.step();
                    pulse.store(0, Ordering::Relaxed);
                    r
                }
            };
            let result = match result {
                Ok(true) => continue,
                Ok(false) => {
                    // Nada que hacer hasta que llegue algo.
                    let cmd = if self.can_release() { rx.recv_timeout(idle, false) } else { rx.recv().map_err(|_| RecvTimeoutError::Disconnected) };
                    match cmd {
                        Ok(cmd) => self.command(cmd),
                        Err(RecvTimeoutError::Timeout) => {
                            self.release();
                            Ok(())
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                Err(kind) => Err(kind),
            };
            if let Err(kind) = result {
                return self.tell(FromMedia::CodecError { decoder: self.id, kind });
            }
        }
    }

    fn command(&mut self, cmd: Cmd) -> Result<(), u8> {
        match cmd {
            Cmd::Chunk { ref data, .. } => {
                self.queued += data.len();
                if self.queued > MAX_QUEUED {
                    return Err(RESOURCES);
                }
                self.queue.push_back(cmd);
            }
            Cmd::Flush => self.queue.push_back(cmd),
            Cmd::Memory(memory) => {
                // Solo la que se pidio: una anterior ya no sirve.
                if self.asked.is_some_and(|a| a.0 == memory.serial) {
                    (self.memory, self.asked) = (Some(memory), None);
                }
            }
            Cmd::Free { memory, slot } => {
                if let Some(busy) = self.memory.as_mut().filter(|m| m.serial == memory).and_then(|m| m.busy.get_mut(slot as usize)) {
                    *busy = false;
                }
            }
            Cmd::Reset(generation) => {
                self.queue.clear();
                (self.queued, self.input, self.held, self.draining) = (0, None, None, false);
                self.generation = generation;
                self.decoder.flush();
            }
        }
        Ok(())
    }

    /// Un paso: da un fotograma, mete un trozo o acaba un vaciado. `false`: nada que hacer.
    fn step(&mut self) -> Result<bool, u8> {
        if self.held.is_none() {
            self.held = self.decoder.pull().map_err(|_| BROKEN)?;
        }
        if self.held.is_some() {
            return self.give();
        }
        if self.draining {
            self.draining = false;
            self.tell(FromMedia::CodecFlushed { decoder: self.id, generation: self.generation });
            return Ok(true);
        }
        if let Some((number, packet)) = &self.input {
            let number = *number;
            if self.decoder.push(packet).map_err(|_| BROKEN)? {
                self.input = None;
                self.tell(FromMedia::CodecTaken { decoder: self.id, generation: self.generation, number });
            } else {
                // No admite mas sin dar antes algo; si no tiene nada que dar, no avanza.
                self.held = Some(self.decoder.pull().map_err(|_| BROKEN)?.ok_or(BROKEN)?);
            }
            return Ok(true);
        }
        match self.queue.pop_front() {
            Some(Cmd::Chunk { number, key, data }) => {
                self.queued = self.queued.saturating_sub(data.len());
                self.input = Some((number, self.packet(number, key, data)?));
            }
            Some(Cmd::Flush) => {
                self.decoder.drain();
                self.draining = true;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn packet(&self, number: u32, key: bool, data: Vec<u8>) -> Result<Packet, u8> {
        // Un trozo vacio esta roto (con `avcC` quedarian los parametros, y no se notaria).
        if data.is_empty() {
            return Err(BROKEN);
        }
        let data = match &self.avc {
            Some((length, sets)) => {
                // Un NAL vacio es un trozo roto, como en Chrome (el decodificador del sistema lo pasa
                // por alto sin decir nada).
                let mut at = 0;
                while let Some(header) = data.get(at..at + *length) {
                    let size = header.iter().fold(0usize, |a, b| (a << 8) | usize::from(*b));
                    if size == 0 {
                        return Err(BROKEN);
                    }
                    at = at.saturating_add(*length + size);
                }
                let mut out = Vec::new();
                fmp4::avc_to_annexb(&data, *length, false, if key { sets } else { &[] }, &mut out).ok_or(BROKEN)?;
                out
            }
            None => data,
        };
        // El bit prohibido de una cabecera de NAL a uno: datos rotos (el decodificador del sistema
        // los salta sin decir nada; Chrome da error). Tras `00 00 01` solo puede haber una cabecera.
        if data.windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 0x80 != 0) {
            return Err(BROKEN);
        }
        Packet::new(0, &data, i64::from(number) * TICKS, TICKS, key).map_err(|_| RESOURCES)
    }

    fn ask(&mut self, width: u32, height: u32, slots: u32) {
        self.serial = self.serial.wrapping_add(1);
        self.asked = Some((self.serial, width, height, slots));
        self.tell(FromMedia::CodecNeeds { decoder: self.id, memory: self.serial, slots, width, height });
    }

    /// Pone el fotograma guardado en un hueco, si lo hay; si no, pide lo que falta.
    fn give(&mut self) -> Result<bool, u8> {
        let Some(frame) = &self.held else { return Ok(false) };
        let format = frame.format;
        let (width, height) = (format.coded_width, format.coded_height);
        if format.layout != PixelLayout::Nv12 || width % 2 != 0 || height % 2 != 0 {
            return Err(UNSUPPORTED);
        }
        let fits = |w: u32, h: u32| width <= w && height <= h;
        let slots = match &self.memory {
            Some(m) if fits(m.width, m.height) => {
                let free = m.busy.iter().take(m.slots as usize).position(|b| !b);
                let Some(slot) = free else {
                    // Espero por los huecos: una vez, pido mas.
                    let (w, h) = (m.width, m.height);
                    if m.slots < MAX_CODEC_SLOTS && self.asked.is_none() {
                        self.ask(w, h, MAX_CODEC_SLOTS);
                    }
                    return Ok(false);
                };
                self.write(slot as u32)?;
                return Ok(true);
            }
            Some(m) => m.slots,
            None => MIN_CODEC_SLOTS,
        };
        if !self.asked.is_some_and(|a| fits(a.1, a.2)) {
            self.ask(width, height, slots);
        }
        Ok(false)
    }

    fn write(&mut self, slot: u32) -> Result<(), u8> {
        let (Some(frame), Some(memory)) = (self.held.take(), self.memory.as_mut()) else { return Ok(()) };
        let f = frame.format;
        let (stride, w, h) = (f.stride as usize, f.coded_width as usize, f.coded_height as usize);
        let start = slot as usize * codec_slot_len(memory.width, memory.height);
        let shm = &memory.shm;
        // NV12: las filas de luminancia y, detras, las de croma entrelazado (la mitad).
        let written = frame.with_data(|d| (0..h + h / 2).all(|y| d.get(y * stride..y * stride + w).is_some_and(|row| shm.write(start + y * w, row))));
        if !written.map_err(|_| BROKEN)? {
            return Err(RESOURCES);
        }
        if let Some(busy) = memory.busy.get_mut(slot as usize) {
            *busy = true;
        }
        let message = FromMedia::CodecFrame {
            decoder: self.id,
            generation: self.generation,
            number: u32::try_from(frame.time / TICKS).unwrap_or(u32::MAX),
            memory: memory.serial,
            slot,
            width: f.coded_width,
            height: f.coded_height,
            crop_x: f.crop_x,
            crop_y: f.crop_y,
            visible_width: f.width,
            visible_height: f.height,
            matrix: match f.matrix {
                ColorMatrix::Bt601 => 0,
                ColorMatrix::Bt709 => 1,
                ColorMatrix::Bt2020 => 2,
            },
            full_range: f.full_range,
        };
        self.tell(message);
        Ok(())
    }

    /// Sin nada pendiente y con los huecos ya copiados.
    fn can_release(&self) -> bool {
        let pending = self.held.is_some() || self.input.is_some() || self.draining || !self.queue.is_empty();
        !pending && self.memory.as_ref().is_some_and(|m| m.busy.iter().all(|b| !b))
    }

    fn release(&mut self) {
        self.asked = None;
        if self.memory.take().is_some() {
            self.tell(FromMedia::CodecReleased { decoder: self.id });
        }
    }
}

#[cfg(test)]
#[path = "codec_tests.rs"]
mod tests;
