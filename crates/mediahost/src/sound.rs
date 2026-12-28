//! La salida de sonido de Linux: un flujo del servidor de sonido (PulseAudio o `pipewire-pulse`) por
//! cada salida del mezclador, con la misma forma que la de Windows (`sillar_sys::media::audio`).
//!
//! Todas comparten una conexion (`sillar-pulse`, que solo sabe reproducir) con dos hilos: uno
//! conecta y escribe en el socket y otro lee. El mezclador solo toca colas en memoria: nada de lo que
//! haga o deje de hacer el servidor lo bloquea. Un servidor que no contesta, no avanza o dice algo
//! que no vale se da por perdido: las salidas dan error y el mezclador sigue sin sonido.

use sillar_pulse::{Client, Event, Spec, StreamId, Timing};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

/// Nombre con el que aparece en el mezclador del sistema.
const APP_NAME: &str = "Sillar";
/// Lo que el servidor guarda de cada flujo y lo que pide de una vez: el resto espera aqui.
const SERVER_TARGET: Duration = Duration::from_millis(40);
const SERVER_MINIMUM: Duration = Duration::from_millis(10);
/// Cada cuanto se pregunta la posicion de un flujo en marcha.
const TIMING: Duration = Duration::from_millis(50);
/// Lo que puede tardar el servidor en dar por buena la conexion.
const HANDSHAKE: Duration = Duration::from_secs(5);
/// Lo que un flujo en marcha y con muestras puede estar sin avanzar antes de darlo por perdido.
const STALL: Duration = Duration::from_secs(5);
/// Tras una conexion que no llego a servir, lo que se tarda en probar otra vez.
const COOLDOWN: Duration = Duration::from_secs(5);
/// Sin muestras que mandar y sin avanzar este rato, se pide que suene el resto: el servidor junta
/// una tanda entera antes de sacarla y el final de un video se quedaria dentro.
const DRAIN: Duration = Duration::from_millis(100);
/// Latencia del dispositivo que se cree, como mucho.
const MAX_LATENCY: Duration = Duration::from_secs(2);

/// Cualquier fallo de una salida es que se perdio: hay que abrir otra.
pub fn device_lost(_e: &io::Error) -> bool {
    true
}

fn lost() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "sin servidor de sonido")
}

/// Lo que se sabe de un flujo.
struct Voice {
    stream: StreamId,
    rate: u32,
    frame: usize,
    /// Muestras aceptadas y aun sin enviar.
    queue: VecDeque<u8>,
    /// En marcha (no en pausa).
    running: bool,
    /// El servidor no la quiso o la cerro.
    dead: bool,
    /// Bytes enviados al servidor desde que existe, y los que ya habia al vaciarla.
    sent: u64,
    base: u64,
    /// Lo ultimo que dijo el servidor: lo que habia leido de su bufer, lo que tardaba en sonar,
    /// si estaba sonando y cuando.
    read: u64,
    latency: Duration,
    playing: bool,
    at: Instant,
    /// Pregunta en camino (su numero y lo enviado al hacerla) y si es de antes de vaciar.
    asked: Option<(u32, u64)>,
    stale: bool,
    last_ask: Instant,
    /// La ultima vez que avanzo (o que no tenia por que).
    progress: Instant,
    /// Ya se ha pedido que suene el resto de lo enviado.
    drained: bool,
}

impl Voice {
    fn bytes(&self, time: Duration) -> u64 {
        let bytes = time.as_micros() * u128::from(self.rate) / 1_000_000 * self.frame as u128;
        u64::try_from(bytes).unwrap_or(u64::MAX)
    }

    fn elapsed(&self, now: Instant) -> u64 {
        if self.running && self.playing { self.bytes(now.saturating_duration_since(self.at).min(STALL)) } else { 0 }
    }

    /// Bytes que el servidor ya saco de su bufer, a `now`.
    fn consumed(&self, now: Instant) -> u64 {
        self.read.saturating_add(self.elapsed(now)).clamp(self.base, self.sent)
    }

    /// Bytes que ya han sonado, a `now`: lo consumido menos lo que aun esta de camino al altavoz.
    fn heard(&self, now: Instant) -> u64 {
        self.read.saturating_add(self.elapsed(now)).saturating_sub(self.bytes(self.latency)).clamp(self.base, self.consumed(now))
    }

    /// `sent` es lo enviado antes de la pregunta: el servidor la contesta despues de recibirlo.
    fn report(&mut self, t: Timing, sent: u64, now: Instant) {
        // Sus indices no cuentan como los nuestros (al vaciar retroceden y al quedarse sin datos
        // se pasan): solo vale lo que le queda entre uno y otro, con tope en lo enviado.
        let inside = u64::try_from(t.write_index.saturating_sub(t.read_index)).unwrap_or(0);
        let read = sent.saturating_sub(inside).clamp(self.base, self.sent);
        if read != self.read || !self.running {
            self.progress = now;
        }
        (self.read, self.playing, self.at) = (read, t.playing, now);
        self.latency = Duration::from_micros(t.sink_usec).min(MAX_LATENCY);
    }

    /// Lo consumido pasa a ser el punto de partida (al parar o seguir).
    fn freeze(&mut self, now: Instant) {
        (self.read, self.at, self.progress) = (self.consumed(now), now, now);
    }
}

struct State {
    client: Client,
    voices: HashMap<u64, Voice>,
    next: u64,
    /// La conexion no sirve: no se vuelve a usar.
    dead: bool,
    /// No queda ninguna salida.
    closing: bool,
    /// Es la conexion del navegador: si se pierde, se espera antes de abrir otra.
    browser: bool,
    /// Para cortar la lectura al darla por perdida.
    socket: Option<UnixStream>,
}

impl State {
    fn kill(&mut self) {
        if !std::mem::replace(&mut self.dead, true) && self.browser && !self.closing {
            *failed() = Some(Instant::now());
        }
        if let Some(s) = &self.socket {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }

    fn event(&mut self, e: Event, now: Instant) {
        let of = |voices: &mut HashMap<u64, Voice>, id: StreamId, f: &dyn Fn(&mut Voice)| {
            if let Some(v) = voices.values_mut().find(|v| v.stream == id) {
                f(v);
            }
        };
        match e {
            Event::Failed(id, _) | Event::Killed(id) => of(&mut self.voices, id, &|v| v.dead = true),
            Event::Underflow(id) => of(&mut self.voices, id, &|v| {
                v.freeze(now);
                v.playing = false;
            }),
            Event::Started(id) => of(&mut self.voices, id, &|v| {
                v.freeze(now);
                v.playing = true;
            }),
            Event::Timing(id, serial, t) => of(&mut self.voices, id, &|v| {
                if let Some((asked, sent)) = v.asked
                    && asked == serial
                {
                    v.asked = None;
                    if !std::mem::take(&mut v.stale) {
                        v.report(t, sent, now);
                    }
                }
            }),
            // Lo que se pide lo mira `pump`.
            Event::Ready | Event::Created(_) | Event::Requested(_) | Event::Overflow(_) => {}
        }
    }

    /// Envia lo que el servidor pide y las preguntas que tocan.
    fn pump(&mut self, now: Instant) -> Vec<u8> {
        let mut data = Vec::new();
        let mut stalled = false;
        for v in self.voices.values_mut() {
            let n = self.client.writable(v.stream).min(v.queue.len()) / v.frame * v.frame;
            if n > 0 {
                data.clear();
                data.extend(v.queue.drain(..n));
                v.sent += self.client.write(v.stream, &data) as u64;
                v.drained = false;
            }
            if v.running && !v.drained && v.queue.is_empty() && v.sent > v.read && now.saturating_duration_since(v.progress) > DRAIN {
                self.client.drain(v.stream);
                v.drained = true;
            }
            if v.running
                && now.saturating_duration_since(v.last_ask) >= TIMING
                && let Some(serial) = self.client.timing(v.stream, 0, 0)
            {
                (v.asked, v.last_ask) = (Some((serial, v.sent)), now);
            }
            // En marcha, con muestras y sin avanzar: el servidor no atiende.
            let waiting = v.running && (!v.queue.is_empty() || v.sent > v.read);
            if !waiting {
                v.progress = now;
            } else if now.saturating_duration_since(v.progress) > STALL {
                stalled = true;
            }
        }
        if stalled {
            self.kill();
        }
        self.client.output()
    }
}

struct Server {
    state: Mutex<State>,
    /// Despierta al hilo que escribe.
    work: Condvar,
}

impl Server {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Lo que tienen las salidas: al soltar la ultima se cierra la conexion.
struct Handle(Arc<Server>);

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.lock().closing = true;
        self.0.work.notify_all();
    }
}

type Connect = Box<dyn FnOnce() -> io::Result<UnixStream> + Send>;

/// Una conexion con el servidor de sonido, compartida por sus salidas.
#[derive(Clone)]
pub struct Sound(Arc<Handle>);

/// La conexion en curso del navegador.
static CURRENT: Mutex<Weak<Handle>> = Mutex::new(Weak::new());
/// Cuando se perdio la ultima. Candado hoja: no se toma ningun otro con el.
static FAILED: Mutex<Option<Instant>> = Mutex::new(None);

fn failed() -> MutexGuard<'static, Option<Instant>> {
    FAILED.lock().unwrap_or_else(|p| p.into_inner())
}

impl Sound {
    /// Una conexion por el socket que abra `connect`, que se llama en otro hilo.
    pub fn new(connect: Connect, cookie: &[u8]) -> io::Result<Sound> {
        Sound::start(connect, cookie, false)
    }

    fn start(connect: Connect, cookie: &[u8], browser: bool) -> io::Result<Sound> {
        let client = Client::new(cookie, APP_NAME);
        let state = State { client, voices: HashMap::new(), next: 0, dead: false, closing: false, browser, socket: None };
        let server = Arc::new(Server { state: Mutex::new(state), work: Condvar::new() });
        let s = server.clone();
        std::thread::Builder::new().name("sillar-sonido".into()).stack_size(256 << 10).spawn(move || write_loop(&s, connect))?;
        Ok(Sound(Arc::new(Handle(server))))
    }

    /// La del navegador: la que haya o una nueva si hay servidor.
    fn current() -> io::Result<Sound> {
        let mut current = CURRENT.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(handle) = current.upgrade()
            && !handle.0.lock().dead
        {
            return Ok(Sound(handle));
        }
        if failed().is_some_and(|t| t.elapsed() < COOLDOWN) || sillar_sys::sound::server().is_none() {
            return Err(lost());
        }
        let sound = Sound::start(Box::new(sillar_sys::sound::connect), &sillar_sys::sound::cookie(), true)?;
        *current = Arc::downgrade(&sound.0);
        Ok(sound)
    }

    fn server(&self) -> &Server {
        &self.0.0
    }

    /// Si la conexion esta autenticada y en uso.
    pub fn ready(&self) -> bool {
        let g = self.server().lock();
        !g.dead && g.client.ready()
    }

    /// Como [`AudioOutput::open`], en esta conexion.
    pub fn output(&self, rate: u32, channels: u32, buffer_ms: u32) -> io::Result<AudioOutput> {
        if !(8000..=192_000).contains(&rate) || !(1..=2).contains(&channels) || !(10..=2000).contains(&buffer_ms) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "formato de salida no admitido"));
        }
        let channels8 = channels as u8;
        let frame = channels as usize * 4;
        let bytes = |time: Duration| u32::try_from(time.as_micros() * u128::from(rate) / 1_000_000).unwrap_or(0).max(1) * frame as u32;
        let spec = Spec { rate, channels: channels8, target: bytes(SERVER_TARGET), minimum: bytes(SERVER_MINIMUM) };
        let mut g = self.server().lock();
        if g.dead {
            return Err(lost());
        }
        let stream = g.client.create(spec).map_err(io::Error::other)?;
        g.next += 1;
        let key = g.next;
        let now = Instant::now();
        g.voices.insert(
            key,
            Voice {
                stream,
                rate,
                frame,
                queue: VecDeque::new(),
                running: false,
                dead: false,
                sent: 0,
                base: 0,
                read: 0,
                latency: Duration::ZERO,
                playing: false,
                at: now,
                asked: None,
                stale: false,
                last_ask: now,
                progress: now,
                drained: false,
            },
        );
        drop(g);
        self.server().work.notify_all();
        let buffer_frames = (u64::from(rate) * u64::from(buffer_ms) / 1000) as u32;
        Ok(AudioOutput { sound: self.clone(), key, channels, buffer_frames })
    }
}

/// Un flujo de reproduccion.
pub struct AudioOutput {
    sound: Sound,
    key: u64,
    channels: u32,
    buffer_frames: u32,
}

impl AudioOutput {
    /// Abre un flujo de `rate` Hz y `channels` canales (1 o 2) en coma flotante que admite hasta
    /// `buffer_ms` sin sonar. No espera al servidor; sin ninguno, error.
    pub fn open(rate: u32, channels: u32, buffer_ms: u32, _session: Option<[u8; 16]>) -> io::Result<AudioOutput> {
        Sound::current()?.output(rate, channels, buffer_ms)
    }

    fn with<R>(&self, f: impl FnOnce(&mut State, &mut Voice) -> R) -> io::Result<R> {
        let server = self.sound.server();
        let mut g = server.lock();
        if g.dead {
            return Err(lost());
        }
        let mut voice = g.voices.remove(&self.key).ok_or_else(lost)?;
        let r = if voice.dead { Err(lost()) } else { Ok(f(&mut g, &mut voice)) };
        g.voices.insert(self.key, voice);
        r
    }

    fn frame(&self) -> u64 {
        u64::from(self.channels) * 4
    }

    /// Tramas escritas que el servidor aun no ha sacado de su bufer.
    pub fn queued_frames(&self) -> io::Result<u32> {
        let frame = self.frame();
        self.with(|_, v| {
            let bytes = v.queue.len() as u64 + (v.sent - v.consumed(Instant::now()));
            u32::try_from(bytes / frame).unwrap_or(u32::MAX)
        })
    }

    /// Tramas que ya salieron de su bufer y aun no han sonado (la latencia del dispositivo).
    pub fn pending_frames(&self) -> u32 {
        let frame = self.frame();
        let now = Instant::now();
        self.with(|_, v| u32::try_from((v.consumed(now) - v.heard(now)) / frame).unwrap_or(u32::MAX)).unwrap_or(0)
    }

    /// Escribe muestras entrelazadas; devuelve las tramas aceptadas (las que caben).
    pub fn write(&self, samples: &[f32]) -> io::Result<usize> {
        let (channels, frame, capacity) = (self.channels as usize, self.frame(), u64::from(self.buffer_frames));
        let n = self.with(|_, v| {
            let used = (v.queue.len() as u64 + (v.sent - v.consumed(Instant::now()))) / frame;
            let frames = (samples.len() / channels).min(usize::try_from(capacity.saturating_sub(used)).unwrap_or(0));
            v.queue.extend(samples[..frames * channels].iter().flat_map(|s| s.to_le_bytes()));
            frames
        })?;
        self.sound.server().work.notify_all();
        Ok(n)
    }

    fn set_running(&self, on: bool) -> io::Result<()> {
        self.with(|g, v| {
            if v.running != on {
                let now = Instant::now();
                v.freeze(now);
                v.running = on;
                // Hasta que el servidor diga que suena no se supone que avanza.
                v.playing = false;
                v.last_ask = now.checked_sub(TIMING).unwrap_or(now);
                g.client.cork(v.stream, !on);
            }
        })?;
        self.sound.server().work.notify_all();
        Ok(())
    }

    pub fn start(&self) -> io::Result<()> {
        self.set_running(true)
    }

    pub fn stop(&self) -> io::Result<()> {
        self.set_running(false)
    }

    /// Tira lo que no ha sonado.
    pub fn reset(&self) -> io::Result<()> {
        self.with(|g, v| {
            v.queue.clear();
            (v.base, v.read, v.playing) = (v.sent, v.sent, false);
            v.stale = v.asked.is_some();
            g.client.flush(v.stream);
        })?;
        self.sound.server().work.notify_all();
        Ok(())
    }
}

impl Drop for AudioOutput {
    fn drop(&mut self) {
        let server = self.sound.server();
        let mut g = server.lock();
        if let Some(v) = g.voices.remove(&self.key) {
            g.client.delete(v.stream);
        }
        drop(g);
        server.work.notify_all();
    }
}

fn read_loop(server: &Server, mut socket: UnixStream) {
    let _ = sillar_sys::process::set_audio_thread();
    let mut buf = vec![0u8; 16 << 10];
    loop {
        let n = match socket.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => 0,
        };
        let mut g = server.lock();
        match g.client.receive(&buf[..n]) {
            Ok(events) if n > 0 => {
                let now = Instant::now();
                for e in events {
                    g.event(e, now);
                }
            }
            // Cerrado, o dijo algo que no vale.
            _ => g.kill(),
        }
        let dead = g.dead;
        drop(g);
        server.work.notify_all();
        if dead {
            return;
        }
    }
}

fn write_loop(server: &Arc<Server>, connect: Connect) {
    let _ = sillar_sys::process::set_audio_thread();
    // Conectar puede tardar: sin el candado.
    let connected = connect().and_then(|socket| {
        let (reader, cut) = (socket.try_clone()?, socket.try_clone()?);
        let s = server.clone();
        server.lock().socket = Some(cut);
        std::thread::Builder::new().name("sillar-sonido-lee".into()).stack_size(256 << 10).spawn(move || read_loop(&s, reader))?;
        Ok(socket)
    });
    let Ok(mut socket) = connected else {
        server.lock().kill();
        return;
    };
    let start = Instant::now();
    let mut g = server.lock();
    loop {
        let now = Instant::now();
        if !g.client.ready() && now.saturating_duration_since(start) > HANDSHAKE {
            g.kill();
        }
        if g.dead {
            break;
        }
        let out = g.pump(now);
        if g.dead {
            break;
        }
        if !out.is_empty() {
            drop(g);
            let written = socket.write_all(&out);
            g = server.lock();
            if written.is_err() {
                g.kill();
            }
            continue;
        }
        if g.closing {
            // Todo lo suyo (los borrados) esta enviado.
            g.kill();
            break;
        }
        let running = g.voices.values().any(|v| v.running);
        let wait = if running { Duration::from_millis(10) } else { Duration::from_millis(500) };
        g = server.work.wait_timeout(g, wait).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
    }
}

#[cfg(test)]
mod tests;
