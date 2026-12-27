//! Los `VideoDecoder` de las paginas, vistos desde el navegador: reparte entre un renderer y su
//! proceso de medios los trozos, los avisos y la memoria de los fotogramas.
//!
//! El renderer es hostil: solo llega a los decodificadores que abrio su documento, manda trozos
//! dentro de una ventana ([`MAX_CODEC_IN_FLIGHT`]) y solo devuelve huecos que tiene; si no,
//! termina. El proceso de medios tambien lo es: sus huecos se comprueban contra los dados, y si
//! miente, termina.
//!
//! La memoria de los huecos la crea el navegador y la comparte con el proceso de medios (que
//! escribe) y con el renderer (que solo lee). Hay un tope a la que esta en uso por pestana y otro
//! de todo el navegador. Quitarsela a quien se le dio no se puede, asi que se la queda y la vuelve a
//! dar (ver `pool`).

mod pool;

pub use pool::Usage;

use super::{Inner, MediaHub, Process, lock};
use pool::{Owner, Pool, Writer};
use sillar_host_base::send::post;
use sillar_protocol::codecs::{CodecEvent, CodecOp, MAX_CODEC_FLUSHES, MAX_CODEC_IN_FLIGHT, MAX_CODEC_IN_FLIGHT_BYTES, MAX_DOCUMENT_CODECS, MAX_TAB_CODECS};
use sillar_protocol::gpu::VIDEO_CODEC_H264;
use sillar_protocol::media::{FromMedia, ToMedia, codec_slot_len};
use sillar_protocol::{DocumentId, PageId, ToRenderer};
use sillar_sys::ipc::{AsyncChannel, SharedAccess};
use sillar_sys::sandbox::{MediaProfile, SandboxedProcess};
use std::collections::{HashMap, VecDeque};
use std::os::windows::io::AsHandle;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

/// Memoria de huecos de todos los decodificadores de una pestana, y de todo el navegador.
const TAB_MEMORY: u64 = 256 << 20;
const TOTAL_MEMORY: u64 = 512 << 20;
/// Bytes de trozos que pueden esperar a procesos que arrancan.
const PENDING_BYTES: usize = 32 << 20;
/// Con esto ya pendiente en el canal de medios no se le mandan mas trozos.
const CHANNEL_CEILING: usize = 48 << 20;
/// Motivos de [`CodecEvent::Error`].
const DATA: u8 = 1;
const RESOURCES: u8 = 3;

/// Quien manda una operacion: la pagina `page` (de la pestana `tab`) en su documento `doc`, y su
/// renderer.
pub struct Caller {
    pub host: u32,
    pub tab: PageId,
    pub page: PageId,
    pub doc: DocumentId,
    pub renderer: Arc<SandboxedProcess>,
    pub chan: Arc<AsyncChannel>,
}

/// Una memoria de huecos dada a un decodificador.
struct Memory {
    serial: u32,
    bytes: u64,
    slots: u32,
    width: u32,
    height: u32,
    /// Huecos con un fotograma que el renderer no ha devuelto.
    given: u8,
}

struct Decoder {
    who: Caller,
    /// El numero que le puso la pagina.
    id: u32,
    process: Option<Arc<Process>>,
    /// Lo que espera a que el proceso arranque, en orden.
    pending: Vec<ToMedia>,
    /// Trozos sin admitir: numero y bytes.
    sent: VecDeque<(u32, usize)>,
    sent_bytes: usize,
    /// El trozo que llega por partes: numero, total y recibido.
    part: Option<(u32, u32, u32)>,
    flushes: u32,
    generation: u32,
    /// Las memorias que aun pueden usarse, la ultima al final.
    memories: Vec<Memory>,
    /// El numero de la ultima memoria pedida por el proceso y dada.
    serial: u32,
}

impl Decoder {
    fn tell(&self, event: CodecEvent) {
        let m = ToRenderer::Codec { page: self.who.page, doc: self.who.doc, decoder: self.id, event };
        let _ = post(&self.who.chan, &m);
    }

    fn held(&self) -> u64 {
        self.memories.iter().map(|m| m.bytes).sum()
    }

    fn pending_bytes(&self) -> usize {
        self.pending.iter().map(|m| if let ToMedia::CodecChunk { data, .. } = m { data.0.len() } else { 0 }).sum()
    }

    /// Manda `m` al proceso, o lo guarda hasta que arranque. `false`: el canal esta lleno.
    fn forward(&mut self, m: ToMedia) -> bool {
        match &self.process {
            None => self.pending.push(m),
            Some(p) => return send(p, &m),
        }
        true
    }
}

/// Manda un mensaje de decodificador. Los que llevan datos (hasta 256 KiB) no caben como control.
fn send(p: &Process, m: &ToMedia) -> bool {
    match m {
        ToMedia::CodecChunk { .. } | ToMedia::CodecOpen { .. } => p.chan.send_below(m.encode(), CHANNEL_CEILING).is_ok(),
        _ => {
            p.control(m);
            true
        }
    }
}

/// Los decodificadores abiertos, por su numero en el navegador (el que conoce el proceso).
#[derive(Default)]
pub(super) struct Codecs(Mutex<HashMap<u32, Decoder>>, Mutex<Pool>);

fn find(map: &HashMap<u32, Decoder>, page: PageId, doc: DocumentId, id: u32) -> Option<u32> {
    map.iter().find(|(_, d)| d.who.page == page && d.who.doc == doc && d.id == id).map(|(k, _)| *k)
}

/// Quita el decodificador `key` y se lo dice al proceso.
fn close(map: &mut HashMap<u32, Decoder>, key: u32) {
    if let Some(mut d) = map.remove(&key)
        && d.process.is_some()
    {
        d.forward(ToMedia::CodecClose { decoder: key });
    }
}

/// Lo mismo, diciendo ademas a la pagina por que no sigue.
fn fail(map: &mut HashMap<u32, Decoder>, key: u32, kind: u8) {
    if let Some(d) = map.get(&key) {
        d.tell(CodecEvent::Error { kind });
    }
    close(map, key);
}

impl Codecs {
    /// Los procesos con algun decodificador, por su direccion.
    pub(super) fn processes(&self) -> Vec<usize> {
        lock(&self.0).values().filter_map(|d| d.process.as_ref().map(|p| Arc::as_ptr(p) as usize)).collect()
    }

    /// Cierra los de las paginas o renderers que cumplen `gone`.
    pub(super) fn close_where(&self, gone: impl Fn(PageId, u32) -> bool) {
        let mut map = lock(&self.0);
        let keys: Vec<u32> = map.iter().filter(|(_, d)| gone(d.who.page, d.who.host)).map(|(k, _)| *k).collect();
        for k in keys {
            close(&mut map, k);
        }
    }

    /// El proceso `p` ya no existe: sus decodificadores, con error.
    pub(super) fn process_gone(&self, p: &Arc<Process>) {
        let mut map = lock(&self.0);
        lock(&self.1).process_gone(Arc::as_ptr(p) as usize);
        map.retain(|_, d| {
            let mine = d.process.as_ref().is_some_and(|q| Arc::ptr_eq(q, p));
            if mine {
                d.tell(CodecEvent::Error { kind: DATA });
            }
            !mine
        });
    }

    /// El renderer `host` termino: sus secciones se sueltan.
    pub(super) fn drop_host(&self, host: u32) {
        lock(&self.1).drop_host(host);
    }

    /// Mensaje `Codec*` del proceso de medios del renderer `host`. `false`: miente.
    pub(super) fn message(&self, host: u32, m: FromMedia) -> bool {
        use FromMedia as F;
        // De uno ya cerrado tambien cuenta, y solo alcanza las secciones de su renderer.
        if let F::CodecUnmapped { decoder, memory } = m {
            lock(&self.1).unmapped(host, decoder, memory);
            return true;
        }
        let (F::CodecNeeds { decoder: key, .. }
        | F::CodecFrame { decoder: key, .. }
        | F::CodecTaken { decoder: key, .. }
        | F::CodecFlushed { decoder: key, .. }
        | F::CodecError { decoder: key, .. }
        | F::CodecReleased { decoder: key }) = m
        else {
            return true;
        };
        let mut map = lock(&self.0);
        // Uno recien cerrado: lo que iba de camino.
        let Some(d) = map.get(&key) else { return true };
        if d.who.host != host {
            return false;
        }
        match m {
            F::CodecNeeds { memory, slots, width, height, .. } => return needs(&mut map, &mut lock(&self.1), key, memory, slots, (width, height)),
            F::CodecFrame { generation, number, memory, slot, width, height, crop_x, crop_y, visible_width, visible_height, matrix, full_range, .. } => {
                let Some(d) = map.get_mut(&key) else { return true };
                let Some(m) = d.memories.iter_mut().find(|m| m.serial == memory) else { return false };
                let fits = width <= m.width && height <= m.height && width % 2 == 0 && height % 2 == 0;
                if slot >= m.slots || m.given & (1 << slot) != 0 || !fits {
                    return false;
                }
                m.given |= 1 << slot;
                // Ya escribe en esta: en las anteriores no escribira mas.
                d.memories.retain(|m| m.serial >= memory);
                d.tell(CodecEvent::Frame {
                    generation,
                    number,
                    memory,
                    slot,
                    width,
                    height,
                    crop_x,
                    crop_y,
                    visible_width,
                    visible_height,
                    matrix,
                    full_range,
                });
            }
            F::CodecTaken { generation, number, .. } => {
                let Some(d) = map.get_mut(&key) else { return true };
                if generation == d.generation {
                    while let Some(&(_, len)) = d.sent.front().filter(|c| c.0 <= number) {
                        d.sent.pop_front();
                        d.sent_bytes -= len;
                    }
                }
                d.tell(CodecEvent::Taken { generation, number });
            }
            F::CodecFlushed { generation, .. } => {
                let Some(d) = map.get_mut(&key) else { return true };
                if generation == d.generation {
                    d.flushes = d.flushes.saturating_sub(1);
                }
                d.tell(CodecEvent::Flushed { generation });
            }
            F::CodecError { kind, .. } => {
                if let Some(d) = map.remove(&key) {
                    d.tell(CodecEvent::Error { kind });
                }
            }
            _ => {
                let Some(d) = map.get_mut(&key) else { return true };
                d.memories.clear();
                d.tell(CodecEvent::Released {});
            }
        }
        true
    }
}

/// El decodificador `key` pide memoria: se le da si cabe en los topes. `false`: el proceso miente.
fn needs(map: &mut HashMap<u32, Decoder>, pool: &mut Pool, key: u32, serial: u32, slots: u32, (width, height): (u32, u32)) -> bool {
    let bytes = u64::from(slots) * codec_slot_len(width, height) as u64;
    let Some(d) = map.get(&key) else { return true };
    if serial <= d.serial {
        return false;
    }
    let tab = d.who.tab;
    let in_tab: u64 = map.values().filter(|x| x.who.tab == tab).map(Decoder::held).sum();
    let total: u64 = map.values().map(Decoder::held).sum();
    let fits = |size| in_tab + size <= TAB_MEMORY && total + size <= TOTAL_MEMORY;
    let Some(process) = d.process.as_ref() else { return true };
    let (host, owner) = (d.who.host, Owner { page: d.who.page, doc: d.who.doc, decoder: d.id });
    let writer = Writer { process: Arc::as_ptr(process) as usize, decoder: key, memory: serial };
    let Some((section, size, shm)) = pool.take(host, owner, bytes, writer, fits) else {
        // Solo queria mas huecos: sigue con los que tiene.
        if !d.memories.last().is_some_and(|m| (m.width, m.height) == (width, height)) {
            fail(map, key, RESOURCES);
        }
        return true;
    };
    let media = shm.share_with(process.process.as_handle(), SharedAccess::ReadWrite);
    let renderer = shm.share_with(d.who.renderer.as_handle(), SharedAccess::ReadOnly);
    let (Ok(media), Ok(renderer)) = (media, renderer) else {
        pool.released(host, owner, section);
        pool.unmapped(host, key, serial);
        fail(map, key, RESOURCES);
        return true;
    };
    let Some(d) = map.get_mut(&key) else { return true };
    d.serial = serial;
    d.memories.push(Memory { serial, bytes: size, slots, width, height, given: 0 });
    // Al renderer antes que al proceso: cualquier fotograma llega despues de su memoria.
    d.tell(CodecEvent::Memory { memory: serial, section, handle: renderer.0, len: bytes, slots, width, height });
    d.forward(ToMedia::CodecFrames { decoder: key, memory: serial, handle: media.0, len: bytes, slots, width, height });
    true
}

impl MediaHub {
    /// Lo que un documento hace con su `VideoDecoder` numero `decoder`. `Err`: el renderer no
    /// cumple y hay que terminarlo.
    pub fn codec(&self, who: Caller, decoder: u32, op: CodecOp) -> Result<(), &'static str> {
        let inner = &self.inner;
        if let CodecOp::Open { width, height, config } = op {
            open(inner, who, decoder, (width, height), config.0);
            return Ok(());
        }
        let mut map = lock(&inner.codecs.0);
        // Uno que no esta: cerrado o fallido mientras esto venia de camino.
        let Some(key) = find(&map, who.page, who.doc, decoder) else { return Ok(()) };
        let waiting: usize = map.values().map(Decoder::pending_bytes).sum();
        let Some(d) = map.get_mut(&key) else { return Ok(()) };
        match op {
            CodecOp::Chunk { number, offset, total, key: is_key, data } => {
                let len = data.0.len() as u32;
                if offset == 0 {
                    let full = d.sent.len() >= MAX_CODEC_IN_FLIGHT || d.sent_bytes + total as usize > MAX_CODEC_IN_FLIGHT_BYTES;
                    if d.part.is_some() || (full && !d.sent.is_empty()) {
                        return Err("trozos de video por encima de la ventana");
                    }
                    d.sent.push_back((number, total as usize));
                    d.sent_bytes += total as usize;
                } else if d.part != Some((number, total, offset)) {
                    return Err("partes de un trozo de video desordenadas");
                }
                // Una parte vacia solo vale para un trozo vacio.
                if len == 0 && total != 0 {
                    return Err("parte de trozo de video vacia");
                }
                d.part = (offset + len < total).then_some((number, total, offset + len));
                let queued = d.process.is_some() || waiting + len as usize <= PENDING_BYTES;
                if !queued || !d.forward(ToMedia::CodecChunk { decoder: key, number, offset, total, key: is_key, data }) {
                    fail(&mut map, key, RESOURCES);
                }
            }
            CodecOp::Free { memory, slot } => {
                if memory > d.serial {
                    return Err("hueco de una memoria de video no dada");
                }
                // Uno de una memoria ya retirada no importa.
                let Some(m) = d.memories.iter_mut().find(|m| m.serial == memory) else { return Ok(()) };
                if slot >= m.slots || m.given & (1 << slot) == 0 {
                    return Err("hueco de video no dado");
                }
                m.given &= !(1 << slot);
                d.forward(ToMedia::CodecFree { decoder: key, memory, slot });
            }
            CodecOp::Flush {} => {
                if d.flushes >= MAX_CODEC_FLUSHES {
                    return Err("demasiados vaciados de video sin contestar");
                }
                d.flushes += 1;
                d.forward(ToMedia::CodecFlush { decoder: key });
            }
            CodecOp::Reset { generation } => {
                d.sent.clear();
                (d.sent_bytes, d.part, d.flushes, d.generation) = (0, None, 0, generation);
                // Lo que esperaba al proceso ya no hace falta.
                d.pending.retain(|m| matches!(m, ToMedia::CodecOpen { .. }));
                d.forward(ToMedia::CodecReset { decoder: key, generation });
            }
            CodecOp::Close {} => close(&mut map, key),
            // Se atienden antes: `Open` aqui y `Release` en `codec_release`.
            CodecOp::Open { .. } | CodecOp::Release { .. } => {}
        }
        Ok(())
    }

    /// El renderer `host` ya no mapea la seccion de la entrega `section`, hecha al decodificador
    /// `decoder` de ese documento, que puede no estar ya. Lo que no cuadre no hace nada.
    pub fn codec_release(&self, host: u32, page: PageId, doc: DocumentId, decoder: u32, section: u32) {
        lock(&self.inner.codecs.1).released(host, Owner { page, doc, decoder }, section);
    }

    /// La reserva de secciones de huecos (pruebas y diagnostico).
    #[doc(hidden)]
    pub fn codec_pool(&self) -> Usage {
        lock(&self.inner.codecs.1).usage()
    }

    /// Decodificadores sueltos abiertos y la memoria de sus huecos (pruebas y diagnostico).
    #[doc(hidden)]
    pub fn codec_use(&self) -> (usize, u64) {
        let map = lock(&self.inner.codecs.0);
        (map.len(), map.values().map(Decoder::held).sum())
    }
}

/// Abre el decodificador `id` del documento, lanzando el proceso de medios de su renderer si hace
/// falta.
fn open(inner: &Arc<Inner>, who: Caller, id: u32, (width, height): (u32, u32), config: Vec<u8>) {
    let host = who.host;
    // El que ya este vivo, sin esperar (y sin que caduque entretanto).
    let ready = lock(&inner.processes).get(&(host, MediaProfile::Strict)).filter(|p| !p.dead.load(Ordering::Acquire)).cloned();
    if let Some(p) = &ready {
        *lock(&p.idle) = None;
    }
    let launch = ready.is_none();
    let key = {
        let mut map = lock(&inner.codecs.0);
        if let Some(old) = find(&map, who.page, who.doc, id) {
            close(&mut map, old);
        }
        let in_document = map.values().filter(|d| d.who.page == who.page && d.who.doc == who.doc).count();
        let in_tab = map.values().filter(|d| d.who.tab == who.tab).count();
        let key = inner.new_key();
        let mut d = Decoder {
            who,
            id,
            process: ready,
            pending: Vec::new(),
            sent: VecDeque::new(),
            sent_bytes: 0,
            part: None,
            flushes: 0,
            generation: 0,
            memories: Vec::new(),
            serial: 0,
        };
        if in_document >= MAX_DOCUMENT_CODECS || in_tab >= MAX_TAB_CODECS {
            d.tell(CodecEvent::Error { kind: RESOURCES });
            return;
        }
        let open = ToMedia::CodecOpen { decoder: key, codec: VIDEO_CODEC_H264, width, height, config: sillar_protocol::Bytes(config) };
        if !d.forward(open) {
            d.tell(CodecEvent::Error { kind: RESOURCES });
            return;
        }
        map.insert(key, d);
        key
    };
    if !launch {
        return;
    }
    let held = inner.clone();
    let spawned = std::thread::Builder::new().name("sillar-medios-codec".into()).stack_size(256 << 10).spawn(move || {
        let process = held.process((host, MediaProfile::Strict));
        let mut map = lock(&held.codecs.0);
        let Some(d) = map.get_mut(&key) else { return };
        match process {
            Ok(p) if !p.dead.load(Ordering::Acquire) => {
                let pending = std::mem::take(&mut d.pending);
                d.process = Some(p);
                let sent = pending.into_iter().all(|m| d.forward(m));
                if !sent {
                    fail(&mut map, key, RESOURCES);
                }
            }
            _ => fail(&mut map, key, RESOURCES),
        }
    });
    if spawned.is_err() {
        fail(&mut lock(&inner.codecs.0), key, RESOURCES);
    }
}
