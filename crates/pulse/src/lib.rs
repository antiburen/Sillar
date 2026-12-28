//! Cliente del protocolo nativo de PulseAudio (lo hablan PulseAudio y `pipewire-pulse`) en Rust seguro
//! y **solo para reproducir**. No abre sockets ni crea hilos: quien lo usa le da lo que llega del
//! servidor ([`Client::receive`]) y le envia lo que [`Client::output`] tiene preparado.
//!
//! Por el mismo socket se puede grabar el microfono, asi que los mandos que este cliente sabe escribir
//! son una lista cerrada ([`Request`]) sin ninguno de grabacion, y unas muestras que lleguen del
//! servidor (solo las reciben los flujos de grabacion) cortan la conexion.
//!
//! El servidor es de fiar a medias: cada paquete tiene tope, cada campo se comprueba y lo que llega a
//! medias espera.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod wire;

use std::collections::HashMap;
use wire::{CONTROL, DESCRIPTOR, Reader, Writer, descriptor};

/// Version del protocolo que se anuncia: la primera con listas de propiedades. Sin memoria compartida
/// ni las ampliaciones posteriores, que no hacen falta para reproducir.
pub const VERSION: u32 = 13;
/// Bytes de la galleta de autenticacion.
pub const COOKIE_LEN: usize = 256;
/// Flujos a la vez por conexion.
pub const MAX_STREAMS: usize = 32;
/// Cuerpo de un paquete de control, como mucho.
pub const MAX_PACKET: usize = 64 << 10;
/// Muestras por paquete que se envia.
const MAX_DATA: usize = 16 << 10;
/// Bytes que el servidor puede tener pedidos y sin recibir de un flujo.
pub const MAX_MISSING: u64 = 4 << 20;
/// Formato de muestra: coma flotante de 32 bits, byte bajo primero.
const FLOAT32LE: u8 = 5;
/// Volumen sin cambios.
const VOLUME_NORMAL: u32 = 0x1_0000;
/// "Ninguno" en un indice.
const NO_INDEX: u32 = u32::MAX;

/// Respuestas y avisos del servidor (`native-common.h`).
const ERROR: u32 = 0;
const REPLY: u32 = 2;
const DATA_REQUEST: u32 = 61;
const OVERFLOW: u32 = 62;
const UNDERFLOW: u32 = 63;
const STREAM_KILLED: u32 = 64;
const STARTED: u32 = 86;

/// Todo lo que este cliente puede pedirle al servidor, con su numero de `native-common.h`. No hay
/// mando de grabacion, ni de subir muestras, ni de cambiar nada del servidor o de otros clientes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    CreatePlaybackStream = 3,
    DeletePlaybackStream = 4,
    Auth = 8,
    SetClientName = 9,
    DrainPlaybackStream = 12,
    GetPlaybackLatency = 14,
    CorkPlaybackStream = 41,
    FlushPlaybackStream = 42,
}

/// Por que la conexion no sigue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// El servidor dijo algo que el protocolo no permite.
    Malformed(&'static str),
    /// El servidor rechazo la conexion con este codigo.
    Refused(u32),
    /// Demasiados flujos.
    Full,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Malformed(why) => write!(f, "respuesta de sonido no valida: {why}"),
            Error::Refused(code) => write!(f, "el servidor de sonido rechazo la conexion ({code})"),
            Error::Full => f.write_str("demasiados flujos de sonido"),
        }
    }
}

impl std::error::Error for Error {}

/// Un flujo de reproduccion de esta conexion (numero propio, no el del servidor).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StreamId(u32);

/// Formato de un flujo y lo que el servidor guarda de el.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spec {
    pub rate: u32,
    /// 1 o 2.
    pub channels: u8,
    /// Bytes que el servidor procura tener en su bufer.
    pub target: u32,
    /// Bytes minimos de cada peticion suya.
    pub minimum: u32,
}

impl Spec {
    /// Bytes de una trama (una muestra por canal).
    pub fn frame(&self) -> usize {
        usize::from(self.channels) * 4
    }
}

/// Posicion de un flujo en el servidor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timing {
    /// Lo que tarda en sonar lo que sale del bufer del flujo.
    pub sink_usec: u64,
    pub playing: bool,
    /// Bytes escritos en el bufer y leidos de el desde que se creo el flujo.
    pub write_index: i64,
    pub read_index: i64,
}

/// Lo que el servidor ha dicho.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Autenticado y con nombre: la conexion sirve.
    Ready,
    /// El flujo existe y admite muestras.
    Created(StreamId),
    /// El servidor no quiso crearlo.
    Failed(StreamId, u32),
    /// Pide mas muestras ([`Client::writable`]).
    Requested(StreamId),
    /// Se quedo sin muestras, o no le cupieron.
    Underflow(StreamId),
    Overflow(StreamId),
    Started(StreamId),
    /// Respuesta a [`Client::timing`] con ese numero.
    Timing(StreamId, u32, Timing),
    /// El servidor lo cerro.
    Killed(StreamId),
}

struct Stream {
    spec: Spec,
    /// El numero que le dio el servidor, cuando lo dio.
    channel: Option<u32>,
    /// Bytes que el servidor pide y aun no se le han enviado.
    missing: u64,
    corked: bool,
    /// Borrado antes de que el servidor contestara.
    gone: bool,
    /// Hay una pregunta de posicion sin responder.
    asking: bool,
}

#[derive(Clone, Copy)]
enum Pending {
    Auth,
    Name,
    Create(StreamId),
    Timing(StreamId, u32),
}

/// Una conexion con el servidor de sonido, sin su socket.
pub struct Client {
    name: String,
    ready: bool,
    output: Vec<u8>,
    input: Vec<u8>,
    tag: u32,
    next_stream: u32,
    serial: u32,
    pending: HashMap<u32, Pending>,
    streams: HashMap<StreamId, Stream>,
}

impl Client {
    /// Empieza una conexion: deja preparada la autenticacion. `cookie` se rellena con ceros o se
    /// recorta a [`COOKIE_LEN`]; `name` es el que se ve en el mezclador del sistema.
    pub fn new(cookie: &[u8], name: &str) -> Client {
        let mut c = Client {
            name: name.chars().take(64).collect(),
            ready: false,
            output: Vec::new(),
            input: Vec::new(),
            tag: 0,
            next_stream: 0,
            serial: 0,
            pending: HashMap::new(),
            streams: HashMap::new(),
        };
        let mut secret = [0u8; COOKIE_LEN];
        let n = cookie.len().min(COOKIE_LEN);
        secret[..n].copy_from_slice(&cookie[..n]);
        let tag = c.request(Request::Auth, |w| {
            w.u32(VERSION);
            w.arbitrary(&secret);
        });
        c.pending.insert(tag, Pending::Auth);
        c
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    /// Lo que hay que enviar al servidor; se entrega una vez.
    pub fn output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    fn request(&mut self, command: Request, body: impl FnOnce(&mut Writer)) -> u32 {
        self.tag = self.tag.wrapping_add(1);
        let mut w = Writer::default();
        w.u32(command as u32);
        w.u32(self.tag);
        body(&mut w);
        self.output.extend_from_slice(&descriptor(w.0.len(), CONTROL));
        self.output.extend_from_slice(&w.0);
        self.tag
    }

    /// Pide un flujo de reproduccion. Nace parado ([`Client::cork`]).
    pub fn create(&mut self, spec: Spec) -> Result<StreamId, Error> {
        if !(1..=2).contains(&spec.channels) || !(1000..=384_000).contains(&spec.rate) {
            return Err(Error::Malformed("formato no admitido"));
        }
        if self.streams.len() >= MAX_STREAMS {
            return Err(Error::Full);
        }
        self.next_stream = self.next_stream.wrapping_add(1);
        let id = StreamId(self.next_stream);
        self.streams.insert(id, Stream { spec, channel: None, missing: 0, corked: true, gone: false, asking: false });
        if self.ready {
            self.send_create(id);
        }
        Ok(id)
    }

    fn send_create(&mut self, id: StreamId) {
        let Some(spec) = self.streams.get(&id).map(|s| s.spec) else { return };
        let frame = spec.frame() as u32;
        let target = spec.target.clamp(frame, 1 << 20) / frame * frame;
        let minimum = spec.minimum.clamp(frame, target) / frame * frame;
        let tag = self.request(Request::CreatePlaybackStream, |w| {
            w.sample_spec(FLOAT32LE, spec.channels, spec.rate);
            // Posiciones: mono, o izquierda y derecha delanteras.
            w.channel_map(if spec.channels == 1 { &[0] } else { &[1, 2] });
            // La salida por omision.
            w.u32(NO_INDEX);
            w.null_string();
            w.u32(target.saturating_mul(4));
            // Parado.
            w.boolean(true);
            w.u32(target);
            // Arranca (y vuelve a arrancar tras quedarse sin datos) con una sola trama.
            w.u32(frame);
            w.u32(minimum);
            // Sin sincronia entre flujos.
            w.u32(0);
            w.volume(spec.channels, VOLUME_NORMAL);
            // Version 12: sin reasignar ni mezclar canales, formato, frecuencia ni canales fijos,
            // se puede mover, frecuencia fija.
            for _ in 0..7 {
                w.boolean(false);
            }
            // Version 13: sin silencio al empezar, sin ajustar la latencia, propiedades.
            w.boolean(false);
            w.boolean(false);
            w.properties(&[("media.name", "audio")]);
        });
        self.pending.insert(tag, Pending::Create(id));
    }

    /// Para (`true`) o pone en marcha un flujo.
    pub fn cork(&mut self, id: StreamId, on: bool) {
        let Some(s) = self.streams.get_mut(&id) else { return };
        if s.corked == on {
            return;
        }
        s.corked = on;
        if let Some(channel) = s.channel {
            self.send_cork(channel, on);
        }
    }

    fn send_cork(&mut self, channel: u32, on: bool) {
        self.request(Request::CorkPlaybackStream, |w| {
            w.u32(channel);
            w.boolean(on);
        });
    }

    /// Tira lo que el servidor tiene sin sonar.
    pub fn flush(&mut self, id: StreamId) {
        if let Some(channel) = self.streams.get(&id).and_then(|s| s.channel) {
            self.request(Request::FlushPlaybackStream, |w| w.u32(channel));
        }
    }

    /// Pide que suene todo lo que queda en el bufer del servidor, aunque sea menos de lo que junta
    /// para cada tanda. La posicion del flujo ([`Client::timing`]) dice cuando ha salido.
    pub fn drain(&mut self, id: StreamId) {
        if let Some(channel) = self.streams.get(&id).and_then(|s| s.channel) {
            self.request(Request::DrainPlaybackStream, |w| w.u32(channel));
        }
    }

    pub fn delete(&mut self, id: StreamId) {
        let Some(s) = self.streams.get_mut(&id) else { return };
        if let Some(channel) = s.channel {
            self.streams.remove(&id);
            self.request(Request::DeletePlaybackStream, |w| w.u32(channel));
        } else if self.ready {
            // Se borra cuando el servidor diga su numero.
            s.gone = true;
        } else {
            self.streams.remove(&id);
        }
    }

    /// Flujos que existen (tambien los pedidos y sin crear).
    pub fn streams(&self) -> usize {
        self.streams.len()
    }

    /// Pregunta la posicion de un flujo. `None` si no existe aun o ya hay una pregunta en camino;
    /// si no, el numero con el que llegara la respuesta.
    pub fn timing(&mut self, id: StreamId, seconds: u32, micros: u32) -> Option<u32> {
        let s = self.streams.get_mut(&id).filter(|s| !s.asking)?;
        let channel = s.channel?;
        s.asking = true;
        self.serial = self.serial.wrapping_add(1);
        let serial = self.serial;
        let tag = self.request(Request::GetPlaybackLatency, |w| {
            w.u32(channel);
            w.timeval(seconds, micros);
        });
        self.pending.insert(tag, Pending::Timing(id, serial));
        Some(serial)
    }

    /// Bytes que el servidor pide ahora de un flujo.
    pub fn writable(&self, id: StreamId) -> usize {
        self.streams.get(&id).filter(|s| s.channel.is_some()).map_or(0, |s| usize::try_from(s.missing).unwrap_or(usize::MAX))
    }

    /// Prepara muestras (coma flotante, byte bajo primero, entrelazadas) de un flujo: las tramas
    /// enteras que el servidor pide. Devuelve los bytes que se quedan.
    pub fn write(&mut self, id: StreamId, data: &[u8]) -> usize {
        let Some(s) = self.streams.get_mut(&id) else { return 0 };
        let (Some(channel), frame) = (s.channel, s.spec.frame()) else { return 0 };
        let n = data.len().min(usize::try_from(s.missing).unwrap_or(usize::MAX)) / frame * frame;
        s.missing -= n as u64;
        for part in data[..n].chunks(MAX_DATA / frame * frame) {
            self.output.extend_from_slice(&descriptor(part.len(), channel));
            self.output.extend_from_slice(part);
        }
        n
    }

    /// Lo que ha llegado del servidor, en trozos de cualquier tamano.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<Vec<Event>, Error> {
        self.input.extend_from_slice(bytes);
        let input = std::mem::take(&mut self.input);
        let mut rest = &input[..];
        let mut events = Vec::new();
        while let Some((head, after)) = rest.split_first_chunk::<DESCRIPTOR>() {
            let word = |i: usize| u32::from_be_bytes([head[i], head[i + 1], head[i + 2], head[i + 3]]);
            let (len, channel, flags) = (word(0) as usize, word(4), word(16));
            // Antes de esperar el cuerpo: lo que no vale no se guarda.
            if channel != CONTROL {
                return Err(Error::Malformed("muestras sin flujo de grabacion"));
            }
            if len > MAX_PACKET {
                return Err(Error::Malformed("paquete demasiado largo"));
            }
            if flags != 0 || word(8) != 0 || word(12) != 0 {
                return Err(Error::Malformed("memoria compartida sin pedirla"));
            }
            let Some((body, tail)) = after.split_at_checked(len) else { break };
            rest = tail;
            self.packet(body, &mut events)?;
        }
        self.input = rest.to_vec();
        Ok(events)
    }

    fn packet(&mut self, body: &[u8], events: &mut Vec<Event>) -> Result<(), Error> {
        let mut r = Reader(body);
        let (command, tag) = (r.u32()?, r.u32()?);
        match command {
            REPLY => {
                let Some(pending) = self.pending.remove(&tag) else { return Ok(()) };
                self.reply(pending, r, events)?;
            }
            ERROR => {
                let code = r.u32()?;
                match self.pending.remove(&tag) {
                    Some(Pending::Auth | Pending::Name) => return Err(Error::Refused(code)),
                    Some(Pending::Create(id)) => {
                        if self.streams.remove(&id).is_some_and(|s| !s.gone) {
                            events.push(Event::Failed(id, code));
                        }
                    }
                    Some(Pending::Timing(id, _)) => {
                        if let Some(s) = self.streams.get_mut(&id) {
                            s.asking = false;
                        }
                    }
                    // Parar o vaciar un flujo que el servidor ya habia cerrado: nada.
                    None => {}
                }
            }
            DATA_REQUEST => {
                let (channel, n) = (r.u32()?, r.u32()?);
                if let Some((id, s)) = self.on_channel(channel) {
                    s.missing = s.missing.saturating_add(u64::from(n)).min(MAX_MISSING);
                    events.push(Event::Requested(id));
                }
            }
            OVERFLOW | UNDERFLOW | STARTED | STREAM_KILLED => {
                let channel = r.u32()?;
                if let Some((id, _)) = self.on_channel(channel) {
                    events.push(match command {
                        OVERFLOW => Event::Overflow(id),
                        UNDERFLOW => Event::Underflow(id),
                        STARTED => Event::Started(id),
                        _ => {
                            self.streams.remove(&id);
                            Event::Killed(id)
                        }
                    });
                }
            }
            // Los demas avisos (movido, suspendido...) no cambian nada aqui.
            _ => {}
        }
        Ok(())
    }

    fn on_channel(&mut self, channel: u32) -> Option<(StreamId, &mut Stream)> {
        self.streams.iter_mut().find(|(_, s)| s.channel == Some(channel)).map(|(id, s)| (*id, s))
    }

    fn reply(&mut self, pending: Pending, mut r: Reader<'_>, events: &mut Vec<Event>) -> Result<(), Error> {
        match pending {
            Pending::Auth => {
                // Los bytes altos son marcas de memoria compartida.
                if r.u32()? & 0xFFFF < VERSION {
                    return Err(Error::Malformed("servidor demasiado antiguo"));
                }
                let name = self.name.clone();
                let tag = self.request(Request::SetClientName, |w| w.properties(&[("application.name", &name)]));
                self.pending.insert(tag, Pending::Name);
            }
            Pending::Name => {
                self.ready = true;
                events.push(Event::Ready);
                let mut waiting: Vec<StreamId> = self.streams.keys().copied().collect();
                waiting.sort_by_key(|id| id.0);
                for id in waiting {
                    self.send_create(id);
                }
            }
            Pending::Create(id) => {
                let channel = r.u32()?;
                let _sink_input = r.u32()?;
                let missing = r.u32()?;
                if channel == CONTROL || self.on_channel(channel).is_some() {
                    return Err(Error::Malformed("numero de flujo repetido"));
                }
                let Some(s) = self.streams.get_mut(&id) else { return Ok(()) };
                if s.gone {
                    self.streams.remove(&id);
                    self.request(Request::DeletePlaybackStream, |w| w.u32(channel));
                    return Ok(());
                }
                s.channel = Some(channel);
                s.missing = u64::from(missing).min(MAX_MISSING);
                if !s.corked {
                    self.send_cork(channel, false);
                }
                events.push(Event::Created(id));
            }
            Pending::Timing(id, serial) => {
                let sink_usec = r.usec()?;
                let _source_usec = r.usec()?;
                let playing = r.boolean()?;
                r.timeval()?;
                r.timeval()?;
                let timing = Timing { sink_usec, playing, write_index: r.s64()?, read_index: r.s64()? };
                if let Some(s) = self.streams.get_mut(&id) {
                    s.asking = false;
                    events.push(Event::Timing(id, serial, timing));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
