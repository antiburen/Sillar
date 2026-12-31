//! Reloj de reproduccion y salida de audio de todos los reproductores.
//!
//! Vive en el navegador porque un proceso aislado no puede abrir el dispositivo de audio. Lo
//! unico que recibe del proceso de medios son muestras ya decodificadas, que se sanean al leer.
//!
//! Con sonido, el reloj es el del dispositivo: tiempo de lo ultimo escrito menos lo que aun
//! esta en cola. Sin sonido (video mudo, elemento o pestana en silencio) el dispositivo ni se
//! abre: un sumidero nulo consume las muestras al mismo ritmo.

#[cfg(target_os = "linux")]
use crate::sound::{AudioOutput, device_lost};
use sillar_media::audio::{Resampler, Stretcher, apply_gain, energy};
use sillar_media::shared::{Control, MEDIA_AUDIO_DONE, MEDIA_FINISHED, MEDIA_STARVING, RingReader, RingWriter};
use sillar_media::{TICKS, to_ticks};
use sillar_mediaproc::media::Shm;
#[cfg(not(target_os = "linux"))]
use sillar_sys::media::audio::{AudioOutput, device_lost};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Paso del hilo y audio que se mantiene en cola.
const STEP: Duration = Duration::from_millis(10);
const QUEUE_SECONDS: f64 = 0.12;
/// Cada cuanto cuenta el dispositivo de sonido lo que ya sono: su posicion va a saltos de esto.
const DEVICE_PERIOD: f64 = 0.01;
/// Parte de la diferencia con el dispositivo que el reloj corrige en cada paso.
const PULL: f64 = 0.05;
const DEVICE_BUFFER_MS: u32 = 300;
/// Audio que debe haber para reanudar tras quedarse sin datos.
const RESUME_SECONDS: f64 = 0.2;
/// Lo que el estirado (`preservesPitch`) lee y produce de mas para tener donde buscar.
const STRETCH_AHEAD: f64 = 0.05;
/// Silencio tras el cual deja de indicarse que suena.
const QUIET: Duration = Duration::from_secs(2);
/// Espera antes de volver a intentar abrir un dispositivo que fallo.
const RETRY: Duration = Duration::from_secs(5);
/// Lo que avanza el reloj de pared en un paso como mucho. Un hilo que se retrasa (equipo
/// cargado) no frena el video: el reloj recupera todo el tiempo real. Solo una parada mucho
/// mayor (el equipo suspendido) no se cuenta entera, para no saltar de golpe todo ese tramo.
const MAX_STEP: f64 = 5.0;

/// Lo que el reloj cuenta hacia fuera.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Notice {
    /// Se quedo sin datos (`false`) o los recupero (`true`).
    Data { player: u32, enough: bool },
    /// Empezo o dejo de sonar algo audible.
    Audible { player: u32, audible: bool },
}

pub type Listener = Arc<dyn Fn(Notice) + Send + Sync>;

/// Si hay datos se lo dicen dos a la pagina: el mezclador (suena, o se quedo sin ellos) y el
/// proceso de medios, que solo sube (2 la primera vez, 4 con todo listo). Con el sonido ya en
/// marcha ese 2 llega atrasado, y pasarlo pararia con `waiting` lo que reproduce. Se avisa con el
/// candado tomado para que no se crucen.
#[derive(Default)]
pub(crate) struct Readiness(Mutex<bool>);

impl Readiness {
    pub(crate) fn mixer(&self, enough: bool, tell: impl FnOnce(u8)) {
        let mut sounding = self.0.lock().unwrap_or_else(|p| p.into_inner());
        *sounding = enough;
        tell(if enough { 4 } else { 2 });
    }

    pub(crate) fn process(&self, state: u8, tell: impl FnOnce(u8)) {
        let sounding = self.0.lock().unwrap_or_else(|p| p.into_inner());
        tell(if *sounding && state == 2 { 4 } else { state });
    }
}

/// El sonido de un elemento que va a su pagina (`MediaElementAudioSourceNode`): el mezclador lo
/// escribe en un anillo como si fuera un dispositivo, y el reloj avanza con lo que la pagina lee.
struct Captured {
    ring: RingWriter<Shm>,
    /// Frecuencia del tramo abierto en el anillo (0: hay que abrir uno).
    rate: u32,
    /// Si consta que la respuesta no es de otro origen. Sin constar, van ceros: la pagina no recibe
    /// esas muestras.
    clean: Box<dyn Fn() -> bool + Send>,
}

impl Captured {
    /// Lo escrito y sin leer no llega a sonar (salto, otro tramo).
    fn discard(&mut self) {
        self.ring.begin(self.rate, 0);
        self.rate = 0;
    }

    fn write(&mut self, samples: &[f32], rate: u32) {
        if self.rate != rate {
            self.rate = rate;
            self.ring.begin(rate, 0);
        }
        self.ring.write(samples);
    }
}

enum Sink {
    Closed,
    /// Consume al ritmo del reloj de pared. `queued` en tramas.
    Null {
        queued: f64,
    },
    Device(AudioOutput),
    Page(Captured),
}

struct Voice {
    control: Control<Arc<Shm>>,
    ring: RingReader<Arc<Shm>>,
    has_audio: bool,
    has_video: bool,
    /// La pagina esta oculta.
    hidden: bool,
    /// Ya hay algun tramo de audio.
    begun: bool,
    playing: bool,
    seeking: bool,
    starved: bool,
    rate: f64,
    volume: f32,
    muted: bool,
    tab_muted: bool,
    /// Tiempo del medio, en segundos: el reloj y lo ultimo entregado al sumidero.
    clock: f64,
    fed: f64,
    /// Lo ultimo que consta que sono, y si ya avanza: hasta entonces el reloj espera.
    heard_to: f64,
    moving: bool,
    sample_rate: u32,
    /// Salida de un `AudioContext` (ver [`Mixer::set_stream`]): su frecuencia, fija al abrirla.
    stream: Option<u32>,
    sink: Sink,
    started: bool,
    gain: f32,
    resampler: Resampler,
    /// `preservesPitch`: a otra velocidad, el tono no cambia. Lo ya estirado espera en `stretched`
    /// a pasar a la frecuencia del sumidero.
    preserve_pitch: bool,
    stretcher: Stretcher,
    stretched: Vec<f32>,
    input: Vec<f32>,
    last: Instant,
    heard: Option<Instant>,
    audible: bool,
    retry: Option<Instant>,
    /// Energia entregada a un dispositivo real y a cualquier sumidero, para las pruebas.
    device_energy: f64,
    total_energy: f64,
    total_samples: u64,
}

impl Voice {
    fn new(control: Arc<Shm>, ring: impl Into<Arc<Shm>>, now: Instant) -> Option<Voice> {
        let ring = RingReader::new(ring.into())?;
        Some(Voice {
            control: Control(control),
            ring,
            has_audio: false,
            has_video: false,
            hidden: false,
            begun: false,
            playing: false,
            seeking: false,
            starved: false,
            rate: 1.0,
            volume: 1.0,
            muted: false,
            tab_muted: false,
            clock: 0.0,
            fed: 0.0,
            heard_to: f64::INFINITY,
            moving: false,
            sample_rate: 48_000,
            stream: None,
            sink: Sink::Closed,
            started: false,
            gain: 0.0,
            resampler: Resampler::default(),
            preserve_pitch: true,
            stretcher: Stretcher::default(),
            stretched: Vec::new(),
            input: Vec::new(),
            last: now,
            heard: None,
            audible: false,
            retry: None,
            device_energy: 0.0,
            total_energy: 0.0,
            total_samples: 0,
        })
    }

    fn gain(&self) -> f32 {
        // El volumen de la pagina es lineal, como en los demas navegadores. Con la pestana en
        // silencio, lo capturado llega igual al grafo: calla la salida del contexto.
        if self.muted || (self.tab_muted && !matches!(self.sink, Sink::Page(_))) { 0.0 } else { self.volume }
    }

    /// Frecuencia del sumidero: la de las muestras, dentro de lo que admite el dispositivo (una
    /// salida de Web Audio puede ir de 3000 a 768000 Hz; fuera de eso se convierte).
    fn out_rate(&self) -> u32 {
        self.sample_rate.clamp(8000, 192_000)
    }

    fn queued(&self) -> f64 {
        match &self.sink {
            Sink::Closed => 0.0,
            Sink::Null { queued } => *queued,
            Sink::Device(d) => f64::from(d.queued_frames().unwrap_or(0)),
            Sink::Page(c) => c.ring.queued() as f64,
        }
    }

    /// Tramas que ya no estan en cola y aun no han sonado. WASAPI no las cuenta; el servidor de
    /// sonido de Linux dice la latencia del dispositivo.
    fn behind(&self) -> f64 {
        #[cfg(target_os = "linux")]
        if let Sink::Device(d) = &self.sink {
            return f64::from(d.pending_frames());
        }
        0.0
    }

    /// Para el sumidero y olvida lo que tenia en cola.
    fn stop(&mut self, close: bool) {
        (self.heard_to, self.moving) = (f64::INFINITY, false);
        match &mut self.sink {
            Sink::Device(d) => {
                let _ = d.stop();
                let _ = d.reset();
            }
            // El anillo de la pagina no se cierra: se vacia.
            Sink::Page(c) => return c.discard(),
            _ => {}
        }
        self.started = false;
        if close || matches!(self.sink, Sink::Null { .. }) {
            self.sink = Sink::Closed;
        }
    }

    /// Abre el sumidero que corresponde: el dispositivo solo si se va a oir algo.
    fn ready(&mut self, null_audio: bool, now: Instant) {
        let silent = null_audio || self.gain() == 0.0 || self.retry.is_some_and(|t| now < t);
        match (&self.sink, silent) {
            (Sink::Page(_), _) | (Sink::Null { .. }, true) | (Sink::Device(_), false) => return,
            // Al silenciar a medias se deja el dispositivo: la ganancia ya es cero.
            (Sink::Device(_), true) => return,
            _ => {}
        }
        self.started = false;
        self.sink = if silent {
            Sink::Null { queued: 0.0 }
        } else {
            match AudioOutput::open(self.out_rate(), 2, DEVICE_BUFFER_MS, None) {
                Ok(d) => {
                    self.retry = None;
                    Sink::Device(d)
                }
                Err(_) => {
                    // Sin dispositivo se sigue reproduciendo, pero sin sonido.
                    self.retry = Some(now + RETRY);
                    Sink::Null { queued: 0.0 }
                }
            }
        };
    }

    /// Avanza hasta `now`. Devuelve si cambio el estado de datos.
    fn tick(&mut self, null_audio: bool, now: Instant) -> Option<bool> {
        let dt = now.saturating_duration_since(self.last).as_secs_f64().min(MAX_STEP);
        self.last = now;
        // Tambien en pausa: un tramo nuevo libera en el anillo lo que ya no va a sonar, y sin
        // eso el proceso de medios no tiene donde escribir lo que sigue al salto.
        let fresh = self.has_audio && self.segment();
        if !self.playing || self.seeking {
            return None;
        }
        // Un video que nadie ve ni oye no avanza, aunque su renderer (que al ocultarse pasa a
        // prioridad minima) tarde en pedirlo.
        if self.hidden && self.has_video && (self.gain() == 0.0 || !self.has_audio) {
            if self.control.running() {
                self.stop(false);
                self.control.set_clock(to_ticks(self.clock), false);
            }
            return None;
        }
        let flags = self.control.media_flags();
        let finished = flags & MEDIA_FINISHED != 0;
        let was = self.starved;
        // El proceso de medios no tiene imagen para este instante (falta video por anadir).
        let no_video = flags & MEDIA_STARVING != 0 && !finished;
        // Hasta donde hay imagen (Media Source Extensions con la pagina aun anadiendo): el reloj no
        // pasa de ahi. Es un tope, no un aviso: no depende de cuanto tarde nadie en darse cuenta.
        let limit = self.control.video_limit().filter(|_| !finished).map(|l| l as f64 / TICKS as f64);
        if self.has_audio && no_video {
            // Con el sonido parado: el reloj espera a la imagen.
            self.starved = true;
        } else if self.has_audio {
            self.audio(null_audio, now, dt, finished || flags & MEDIA_AUDIO_DONE != 0, fresh, limit);
        } else {
            let at_limit = limit.is_some_and(|l| self.clock >= l);
            self.starved = (self.control.blocked() || no_video || at_limit) && !finished;
            if !self.starved {
                self.clock += dt * self.rate;
                if let Some(l) = limit {
                    self.clock = self.clock.min(l);
                }
            }
        }
        // Lo que se calculo con `now` y lo que haya pasado desde entonces, en el mismo instante.
        let stamp = sillar_sys::time::monotonic() - to_ticks(now.elapsed().as_secs_f64());
        self.control.set_moving_clock(to_ticks(self.clock), !self.starved, stamp, self.rate);
        // Sin el primer tramo de sonido no hay nada que contar: el elemento sigue en lo que diga
        // el reproductor (con datos que empiezan lejos, solo los metadatos).
        (was != self.starved && (!self.has_audio || self.begun)).then_some(!self.starved)
    }

    /// Olvida lo leido y sin sonar (cambio de tramo).
    fn forget_input(&mut self) {
        (self.heard_to, self.moving) = (f64::INFINITY, false);
        self.resampler.reset();
        self.stretcher.reset();
        self.stretched.clear();
        self.input.clear();
    }

    /// Pasa la entrada por el estirado y despues a la frecuencia del sumidero. Devuelve las
    /// tramas del medio consumidas.
    fn stretch(&mut self, hz: f64, ohz: f64, room: usize, cap: Option<usize>, out: &mut Vec<f32>) -> usize {
        let need = (room as f64 * hz / ohz) as usize + 8;
        let missing = need.saturating_sub(self.stretched.len() / 2);
        let mut used = 0;
        if missing > 0 {
            // Lo que se va a consumir y el margen en el que el estirado busca.
            let want = (missing as f64 * self.rate + hz * STRETCH_AHEAD * self.rate.max(1.0)) as usize;
            let have = self.input.len() / 2;
            self.ring.read(&mut self.input, want.saturating_sub(have));
            let usable = cap.map_or(self.input.len(), |c| self.input.len().min(c * 2));
            used = self.stretcher.process(&self.input[..usable], self.sample_rate, self.rate, &mut self.stretched, missing + (hz * STRETCH_AHEAD) as usize);
            self.input.drain(..used * 2);
        }
        let taken = self.resampler.process(&self.stretched, hz / ohz, out, room);
        self.stretched.drain(..taken * 2);
        used
    }

    /// Adopta el tramo de audio actual. `true` si es nuevo.
    fn segment(&mut self) -> bool {
        let (seg, changed) = self.ring.segment();
        if changed && self.stream.is_some() {
            // La cabecera la escribe la pagina: de ella solo vale donde empieza a leer (que el
            // lector ya acota). La frecuencia es la de la apertura y el reloj no salta; tampoco
            // se reabre el dispositivo, por muchos tramos nuevos que se anuncien.
            self.forget_input();
        } else if changed {
            self.stop(false);
            self.forget_input();
            self.sample_rate = if (8000..=192_000).contains(&seg.rate) { seg.rate } else { 48_000 };
            if matches!(self.sink, Sink::Device(_)) {
                self.sink = Sink::Closed;
            }
            self.fed = (seg.start.max(0) as f64 / TICKS as f64).min(1e9);
            self.clock = self.fed;
        }
        self.begun = seg.generation != 0;
        changed
    }

    /// `limit`: hasta donde hay imagen; no se entrega sonido de mas alla, asi que el reloj (que
    /// sale de lo entregado) tampoco pasa.
    fn audio(&mut self, null_audio: bool, now: Instant, dt: f64, finished: bool, fresh: bool, limit: Option<f64>) {
        if !self.begun {
            self.starved = true;
            return;
        }
        // Recien llegado el tramo, el anillo aun puede estar vacio: no es falta de datos.
        if fresh && self.ring.available() == 0 && !finished {
            return;
        }
        self.ready(null_audio, now);
        // Tramas por segundo de las muestras y del sumidero.
        let hz = f64::from(self.sample_rate);
        let ohz = f64::from(self.out_rate());
        if let Sink::Null { queued } = &mut self.sink
            && self.started
        {
            *queued = (*queued - dt * ohz).max(0.0);
        }
        // Una salida de Web Audio calcula poco por delante del reloj (que sale de lo que sono): si
        // esperase a tener mucho, no llegaria nunca. Suena lo que haya.
        if self.starved && self.stream.is_none() && !finished && (self.ring.available() as f64) < RESUME_SECONDS * hz {
            return;
        }
        self.starved = false;
        let queued = self.queued();
        let room = (QUEUE_SECONDS * ohz - queued).max(0.0) as usize;
        let mut out = Vec::new();
        // Tramas de entrada que caben antes del tope.
        let cap = limit.map(|l| ((l - self.fed) * hz).max(0.0) as usize);
        if room > 0 && cap != Some(0) {
            let used = if self.preserve_pitch && (self.rate - 1.0).abs() > 1e-9 {
                self.stretch(hz, ohz, room, cap, &mut out)
            } else {
                let speed = self.rate * hz / ohz;
                let need = (room as f64 * speed) as usize + 8;
                let have = self.input.len() / 2;
                self.ring.read(&mut self.input, need.saturating_sub(have));
                let usable = cap.map_or(self.input.len(), |c| self.input.len().min(c * 2));
                let used = self.resampler.process(&self.input[..usable], speed, &mut out, room);
                self.input.drain(..used * 2);
                // Lo que quedo estirado al dejar de estirar no llega a sonar.
                self.stretcher.reset();
                self.stretched.clear();
                used
            };
            self.fed += used as f64 / hz;
        }
        let made = out.len() / 2;
        if made > 0 {
            let to = self.gain();
            apply_gain(&mut out, self.gain, to);
            self.gain = to;
            if let Sink::Page(c) = &self.sink
                && !(c.clean)()
            {
                out.fill(0.0);
            }
            let e = energy(&out);
            self.total_energy += e;
            self.total_samples += out.len() as u64;
            let level = (e / out.len() as f64) as f32;
            self.control.set_level(level);
            // Lo que va a la pagina suena, si suena, por la salida de su contexto.
            if level > 1e-9 && !matches!(self.sink, Sink::Page(_)) {
                self.heard = Some(now);
            }
            match &mut self.sink {
                Sink::Null { queued } => *queued += made as f64,
                Sink::Device(d) => {
                    self.device_energy += e;
                    let r = d.write(&out);
                    if r.as_ref().is_err_and(device_lost) || r.is_err() {
                        self.sink = Sink::Closed;
                        self.retry = Some(now + Duration::from_millis(500));
                        self.started = false;
                    }
                }
                Sink::Page(c) => c.write(&out, ohz as u32),
                Sink::Closed => {}
            }
            if !self.started {
                self.started = true;
                if let Sink::Device(d) = &self.sink {
                    let _ = d.start();
                }
            }
        }
        let (queued, behind) = (self.queued(), self.behind());
        if made == 0 && queued + behind <= 1.0 {
            if finished && self.ring.available() == 0 {
                // El audio acabo antes que la imagen: sigue el reloj de pared.
                self.clock += dt * self.rate;
                self.fed = self.clock;
                return;
            }
            self.starved = !finished;
        }
        // Nunca hacia atras: un cambio de velocidad o de sumidero no rebobina.
        let waiting = (queued + behind) / ohz + (self.stretched.len() / 2) as f64 / hz;
        let heard = self.fed - waiting * self.rate;
        self.moving |= heard > self.heard_to + 0.001;
        self.heard_to = heard;
        let now = match self.sink {
            Sink::Device(_) | Sink::Page(_) if self.moving => steady(self.clock, heard, dt * self.rate, DEVICE_PERIOD * self.rate).min(self.fed),
            _ => heard,
        };
        self.clock = self.clock.max(now);
    }
}

/// El reloj que sigue a lo que ha sonado sin heredar sus saltos. La posicion del dispositivo avanza
/// de `period` en `period` y se mira a un paso parecido: cada pocas vueltas caen dos saltos juntos,
/// mas de lo que dura un fotograma a 60 por segundo, y el que quedaba en medio se perdia. El reloj
/// avanza con el tiempo real (`passed`), se acerca poco a poco al dispositivo y nunca sale de lo
/// que este puede haber tocado desde la ultima vez que conto: entre `heard` y un periodo mas.
fn steady(clock: f64, heard: f64, passed: f64, period: f64) -> f64 {
    let expected = clock + passed;
    (expected + (heard + period / 2.0 - expected) * PULL).clamp(heard, heard + period)
}

struct Inner {
    voices: Mutex<HashMap<u32, Voice>>,
    /// Hay un hilo del reloj (se lee y escribe con `voices` tomado): el que sale lo apaga, y
    /// `add` solo arranca otro si esta apagado. Asi nunca hay dos.
    running: AtomicBool,
    /// Hilos del reloj vivos (pruebas).
    alive: AtomicUsize,
    cv: Condvar,
    null_audio: bool,
    listener: Listener,
}

/// Cifras de un reproductor para pruebas y diagnostico.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Meter {
    pub clock: f64,
    /// Energia media por muestra de lo que salio, y energia entregada a un dispositivo real.
    pub mean_energy: f64,
    pub device_energy: f64,
    pub samples: u64,
    pub device_open: bool,
    /// Contadores del bucle del reproductor ([`sillar_media::shared::Control::stats`]).
    pub stats: [u32; sillar_media::shared::STATS],
}

pub struct Mixer {
    inner: Arc<Inner>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, HashMap<u32, Voice>> {
        self.voices.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Mixer {
    /// `null_audio`: nunca se abre un dispositivo de audio (modo de prueba).
    pub fn new(null_audio: bool, listener: Listener) -> Mixer {
        let inner = Arc::new(Inner {
            voices: Mutex::new(HashMap::new()),
            running: AtomicBool::new(false),
            alive: AtomicUsize::new(0),
            cv: Condvar::new(),
            null_audio,
            listener,
        });
        Mixer { inner }
    }

    /// Anade un reproductor. El hilo se arranca con el primero.
    /// Un numero que ya tiene voz no se reemplaza (`false`).
    pub fn add(&self, player: u32, control: Arc<Shm>, ring: impl Into<Arc<Shm>>) -> bool {
        let Some(v) = Voice::new(control, ring, Instant::now()) else { return false };
        let mut g = self.inner.lock();
        if g.contains_key(&player) {
            return false;
        }
        g.insert(player, v);
        if self.inner.running.load(Ordering::Acquire) {
            drop(g);
            self.inner.cv.notify_all();
            return true;
        }
        let weak = Arc::downgrade(&self.inner);
        let ok = std::thread::Builder::new().name("sillar-reloj-medios".into()).spawn(move || run(&weak)).is_ok();
        if ok {
            self.inner.running.store(true, Ordering::Release);
            self.inner.alive.fetch_add(1, Ordering::AcqRel);
        } else {
            g.remove(&player);
        }
        ok
    }

    /// Hilos del reloj vivos (pruebas y diagnostico): nunca mas de uno.
    pub fn clock_threads(&self) -> usize {
        self.inner.alive.load(Ordering::Acquire)
    }

    fn with(&self, player: u32, f: impl FnOnce(&mut Voice)) {
        if let Some(v) = self.inner.lock().get_mut(&player) {
            f(v);
        }
        self.inner.cv.notify_all();
    }

    pub fn remove(&self, player: u32) {
        let gone = self.inner.lock().remove(&player);
        if gone.is_some_and(|v| v.audible) {
            (self.inner.listener)(Notice::Audible { player, audible: false });
        }
        self.inner.cv.notify_all();
    }

    pub fn set_tracks(&self, player: u32, audio: bool, video: bool) {
        self.with(player, |v| (v.has_audio, v.has_video) = (audio, video));
    }

    /// El sonido de `player` deja de ir al dispositivo y pasa al anillo `ring`, que lee su pagina;
    /// mientras `clean` no diga que si, ceros. Devuelve su bloque de control; `None` si no hay
    /// reproductor o ya estaba capturado.
    pub(crate) fn capture(&self, player: u32, ring: Shm, clean: Box<dyn Fn() -> bool + Send>) -> Option<Arc<Shm>> {
        let mut g = self.inner.lock();
        let v = g.get_mut(&player)?;
        if v.stream.is_some() || matches!(v.sink, Sink::Page(_)) {
            return None;
        }
        let ring = RingWriter::new(ring)?;
        v.stop(true);
        v.sink = Sink::Page(Captured { ring, rate: 0, clean });
        let control = v.control.0.clone();
        drop(g);
        self.inner.cv.notify_all();
        Some(control)
    }

    /// Hace de `player` la salida de un `AudioContext` a `rate` muestras por segundo: solo audio,
    /// sin umbral para reanudar tras quedarse sin datos y sin fiarse de la frecuencia ni del
    /// tiempo que la pagina escriba en la cabecera del anillo.
    pub fn set_stream(&self, player: u32, rate: u32) {
        self.with(player, |v| {
            (v.has_audio, v.has_video, v.stream, v.sample_rate) = (true, false, Some(rate), rate);
        });
    }

    pub fn set_hidden(&self, player: u32, hidden: bool) {
        self.with(player, |v| (v.hidden, v.last) = (hidden, Instant::now()));
    }

    pub fn play(&self, player: u32, on: bool) {
        self.with(player, |v| {
            if v.playing == on {
                return;
            }
            (v.playing, v.last) = (on, Instant::now());
            if !on {
                // Lo que quedaba en cola no llego a sonar: se vuelve a leer desde el reloj.
                if let Sink::Device(d) = &v.sink {
                    let _ = d.stop();
                }
                v.started = false;
                v.control.set_clock(to_ticks(v.clock), false);
            } else if let Sink::Device(d) = &v.sink {
                v.started = d.start().is_ok();
            } else {
                v.started = matches!(v.sink, Sink::Null { .. });
            }
        });
    }

    /// Si el reproductor esta reproduciendo (no en pausa).
    pub(super) fn playing(&self, player: u32) -> bool {
        self.inner.lock().get(&player).is_some_and(|v| v.playing)
    }

    /// Reloj del reproductor (ticks).
    pub fn clock(&self, player: u32) -> Option<i64> {
        self.inner.lock().get(&player).map(|v| to_ticks(v.clock))
    }

    /// Si `player` tiene imagen.
    pub(crate) fn has_video(&self, player: u32) -> bool {
        self.inner.lock().get(&player).is_some_and(|v| v.has_video)
    }

    /// Si `player` tiene sonido y no esta callado por su pagina.
    pub(crate) fn audible(&self, player: u32) -> bool {
        self.inner.lock().get(&player).is_some_and(|v| v.has_audio && !v.muted && v.volume > 0.0)
    }

    /// Si el video `player` tiene sonido.
    pub(crate) fn has_audio(&self, player: u32) -> bool {
        self.inner.lock().get(&player).is_some_and(|v| v.has_audio)
    }

    /// Algun reproductor esta en mitad de un salto (pruebas).
    pub fn seeking(&self) -> bool {
        self.inner.lock().values().any(|v| v.seeking)
    }

    /// Congela el reloj en `ticks` hasta que termine el salto.
    pub fn seek(&self, player: u32, ticks: i64) {
        self.with(player, |v| {
            v.stop(false);
            v.seeking = true;
            v.starved = false;
            v.clock = ticks as f64 / TICKS as f64;
            v.fed = v.clock;
            v.control.set_clock(ticks, false);
        });
    }

    pub fn seeked(&self, player: u32) {
        self.with(player, |v| (v.seeking, v.last) = (false, Instant::now()));
    }

    pub fn set_rate(&self, player: u32, rate: f32) {
        self.with(player, |v| v.rate = f64::from(rate).clamp(0.0625, 16.0));
    }

    pub fn set_preserves_pitch(&self, player: u32, on: bool) {
        self.with(player, |v| v.preserve_pitch = on);
    }

    pub fn set_volume(&self, player: u32, volume: f32, muted: bool) {
        self.with(player, |v| (v.volume, v.muted) = (volume.clamp(0.0, 1.0), muted));
    }

    pub fn set_tab_muted(&self, player: u32, muted: bool) {
        self.with(player, |v| v.tab_muted = muted);
    }

    pub fn meter(&self, player: u32) -> Option<Meter> {
        let g = self.inner.lock();
        let v = g.get(&player)?;
        Some(Meter {
            clock: v.clock,
            mean_energy: if v.total_samples == 0 { 0.0 } else { v.total_energy / v.total_samples as f64 },
            device_energy: v.device_energy,
            samples: v.total_samples,
            device_open: matches!(v.sink, Sink::Device(_)),
            stats: v.control.stats(),
        })
    }
}

impl Drop for Mixer {
    fn drop(&mut self) {
        self.inner.lock().clear();
        self.inner.cv.notify_all();
    }
}

fn run(weak: &std::sync::Weak<Inner>) {
    let _ = sillar_sys::process::set_audio_thread();
    loop {
        // Sin mezclador, el contador ya no lo lee nadie.
        let Some(inner) = weak.upgrade() else { return };
        let mut notices = Vec::new();
        let mut g = inner.lock();
        if g.is_empty() {
            // Con el candado: un `add` que llegue despues ve el hilo apagado y arranca otro.
            inner.running.store(false, Ordering::Release);
            inner.alive.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        let now = Instant::now();
        let (mut active, mut on_screen) = (false, false);
        for (&player, v) in g.iter_mut() {
            if let Some(enough) = v.tick(inner.null_audio, now) {
                notices.push(Notice::Data { player, enough });
            }
            active |= v.playing;
            on_screen |= v.playing && v.has_video && !v.hidden;
            let audible = v.playing && v.heard.is_some_and(|t| now.duration_since(t) < QUIET);
            if audible != v.audible {
                v.audible = audible;
                notices.push(Notice::Audible { player, audible });
            }
        }
        if notices.is_empty() && on_screen {
            // Con un video a la vista el reloj avanza a su paso: la espera con plazo de la
            // variable de condicion va a saltos de unos 15,6 ms y los fotogramas con el.
            drop(g);
            std::thread::sleep(STEP);
        } else if notices.is_empty() {
            // Sin nada en marcha se duerme hasta que cambie algo.
            let wait = if active { STEP } else { Duration::from_millis(250) };
            drop(inner.cv.wait_timeout(g, wait));
        } else {
            drop(g);
            for n in notices {
                (inner.listener)(n);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_media::shared::{CONTROL_LEN, RingWriter, SharedBytes, ring_len};
    use sillar_sys::ipc::SharedMemory;

    /// El primer aviso del proceso de medios puede llegar con el sonido ya en marcha.
    #[test]
    fn a_late_first_report_does_not_stop_what_already_plays() {
        let (r, mut told) = (Readiness::default(), Vec::new());
        r.process(2, |s| told.push(s));
        r.mixer(true, |s| told.push(s));
        r.process(2, |s| told.push(s));
        r.mixer(false, |s| told.push(s));
        r.process(2, |s| told.push(s));
        assert_eq!(told, [2, 4, 4, 2, 2]);
    }

    /// Un video sin audio sigue al reloj de pared aunque el hilo del reloj se retrase: con pasos
    /// de 700 ms (equipo cargado) avanza lo mismo que con pasos de 10 ms.
    #[test]
    fn a_late_clock_thread_does_not_slow_down_a_silent_video() {
        let t0 = Instant::now();
        let shm = |len| Shm(SharedMemory::create(len).unwrap());
        let mut v = Voice::new(Arc::new(shm(CONTROL_LEN)), shm(ring_len(4800)), t0).unwrap();
        (v.has_video, v.playing) = (true, true);
        for i in 1..=10u32 {
            v.tick(true, t0 + Duration::from_millis(700) * i);
        }
        assert!((v.clock - 7.0).abs() < 1e-6, "reloj {} tras 7 s de pared", v.clock);
        // Una parada enorme (suspension) no salta todo el tramo.
        v.tick(true, t0 + Duration::from_secs(3600));
        assert!(v.clock < 7.0 + MAX_STEP + 1e-6, "reloj {}", v.clock);
    }

    /// Quitar y anadir voces sin parar (cerrar un `AudioContext` y abrir otro) nunca deja mas de
    /// un hilo del reloj; un numero que ya tiene voz no se reemplaza.
    /// Un dispositivo que cuenta de 10 en 10 ms, mirado cada 10 y pico: el reloj no da nunca un
    /// salto en el que quepan dos fotogramas a 60 por segundo, no se aparta de lo que suena y se
    /// para con el.
    #[test]
    fn the_clock_follows_the_device_without_its_jumps() {
        let period = DEVICE_PERIOD;
        let (mut at, mut clock, mut widest, mut raw, mut before) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for i in 0..9000u32 {
            let passed = 0.0101 + f64::from(i.wrapping_mul(2_654_435_761) >> 22) * 1e-6;
            at += passed;
            let heard = (at / period).floor() * period;
            let next = steady(clock, heard, passed, period).max(clock);
            assert!(next >= heard && next <= heard + period + 1e-9, "{next} con {heard}");
            if i > 10 {
                (widest, raw) = (widest.max(next - clock), raw.max(heard - before));
            }
            (clock, before) = (next, heard);
        }
        assert!(raw > 1.0 / 60.0, "el dispositivo si salta: {raw}");
        assert!(widest < 0.013, "salto de {widest}");
        let stopped = before;
        for _ in 0..100 {
            clock = steady(clock, stopped, 0.0101, period).max(clock);
        }
        assert!(clock <= stopped + period, "parado, espera: {clock} con {stopped}");
    }

    #[test]
    fn there_is_never_more_than_one_clock_thread() {
        let m = Mixer::new(true, Arc::new(|_| {}));
        let shm = |len| Shm(SharedMemory::create(len).unwrap());
        assert!(m.add(1, Arc::new(shm(CONTROL_LEN)), shm(ring_len(4096))));
        assert!(!m.add(1, Arc::new(shm(CONTROL_LEN)), shm(ring_len(4096))));
        for k in 2..202 {
            m.remove(k - 1);
            assert!(m.add(k, Arc::new(shm(CONTROL_LEN)), shm(ring_len(4096))));
            assert_eq!(m.clock_threads(), 1, "vuelta {k}");
        }
    }

    /// Sin voces el hilo del reloj se apaga, y una voz nueva arranca otro.
    #[test]
    fn the_clock_thread_stops_when_empty_and_starts_again() {
        let m = Mixer::new(true, Arc::new(|_| {}));
        let shm = |len| Shm(SharedMemory::create(len).unwrap());
        assert!(m.add(1, Arc::new(shm(CONTROL_LEN)), shm(ring_len(4096))));
        assert_eq!(m.clock_threads(), 1);
        m.remove(1);
        // Se espera a que se apague (sin plazo fijo: cuando pueda el planificador).
        let start = Instant::now();
        while m.clock_threads() != 0 {
            assert!(start.elapsed() < Duration::from_secs(60), "el hilo sigue vivo");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(m.add(2, Arc::new(shm(CONTROL_LEN)), shm(ring_len(4096))));
        assert_eq!(m.clock_threads(), 1);
    }

    /// Otra vista de la memoria compartida de `m`.
    fn twin_of(m: &Shm) -> Shm {
        twin(&m.0)
    }

    /// Otra vista de la misma memoria compartida (lo que escribe el proceso de medios).
    fn twin(m: &SharedMemory) -> Shm {
        let h = m.share_with(sillar_sys::ipc::Peer::this_process(), sillar_sys::ipc::SharedAccess::ReadWrite).unwrap();
        Shm(SharedMemory::open_received(h, m.len(), sillar_sys::ipc::SharedAccess::ReadWrite).unwrap())
    }

    /// Antes del primer tramo de sonido la voz espera sin avisar; cuando llega, avisa de que hay.
    #[test]
    fn no_notice_before_the_first_audio_segment() {
        let t0 = Instant::now();
        let control = SharedMemory::create(CONTROL_LEN).unwrap();
        let ring = SharedMemory::create(ring_len(48_000 * 4)).unwrap();
        let writer = twin(&ring);
        let mut v = Voice::new(Arc::new(Shm(control)), Shm(ring), t0).unwrap();
        (v.has_audio, v.playing) = (true, true);
        assert_eq!(v.tick(true, t0 + Duration::from_millis(20)), None);
        assert!(v.starved);
        let mut w = RingWriter::new(writer).unwrap();
        w.begin(48_000, 0);
        assert!(w.write(&vec![0.0; 48_000 * 2]) > 0);
        let notices: Vec<bool> = (2..20).filter_map(|i| v.tick(true, t0 + Duration::from_millis(20 * i))).collect();
        assert_eq!(notices, [true]);
    }

    /// Sin imagen para el instante actual (Media Source Extensions con el video por detras del
    /// audio), el reloj espera aunque quede sonido; con o sin pista de audio. Al llegar la
    /// imagen, sigue.
    #[test]
    fn the_clock_waits_for_missing_video_even_with_audio() {
        for audio in [false, true] {
            let t0 = Instant::now();
            let control = SharedMemory::create(CONTROL_LEN).unwrap();
            let ring = SharedMemory::create(ring_len(48_000 * 4)).unwrap();
            let (media, writer) = (Control(twin(&control)), twin(&ring));
            let mut v = Voice::new(Arc::new(Shm(control)), Shm(ring), t0).unwrap();
            (v.has_video, v.has_audio, v.playing) = (true, audio, true);
            if audio {
                let mut w = RingWriter::new(writer).unwrap();
                w.begin(48_000, 0);
                assert!(w.write(&vec![0.0; 48_000 * 2 * 3]) > 48_000 * 2);
            }
            let mut at = t0;
            let mut step = |v: &mut Voice, ms: u64| {
                at += Duration::from_millis(ms);
                v.tick(true, at);
            };
            for _ in 0..50 {
                step(&mut v, 20);
            }
            let before = v.clock;
            assert!(before > 0.5, "audio {audio}: con imagen avanza: {before}");
            media.set_media_flags(MEDIA_STARVING);
            for _ in 0..50 {
                step(&mut v, 20);
            }
            assert!(v.starved && v.clock - before < 0.2, "audio {audio}: sin imagen espera: {before} -> {}", v.clock);
            let waiting = v.clock;
            media.set_media_flags(0);
            for _ in 0..50 {
                step(&mut v, 20);
            }
            assert!(!v.starved && v.clock > waiting + 0.5, "audio {audio}: con imagen sigue: {waiting} -> {}", v.clock);
        }
    }

    /// Un reproductor capturado sobre `media` (48 kHz, una rampa creciente de `seconds` s) y el
    /// lector de la pagina.
    fn captured(seconds: usize, clean: Arc<AtomicBool>, t0: Instant) -> (Voice, RingReader<Shm>, Control<Shm>) {
        let (control, media) = (SharedMemory::create(CONTROL_LEN).unwrap(), SharedMemory::create(ring_len(48_000 * seconds + 64)).unwrap());
        let page = SharedMemory::create(ring_len(1 << 15)).unwrap();
        let mut w = RingWriter::new(twin(&media)).unwrap();
        let reader = RingReader::new(twin(&page)).unwrap();
        let control_twin = Control(twin(&control));
        let mut v = Voice::new(Arc::new(Shm(control)), Shm(media), t0).unwrap();
        (v.has_audio, v.playing) = (true, true);
        v.sink = Sink::Page(Captured { ring: RingWriter::new(Shm(page)).unwrap(), rate: 0, clean: Box::new(move || clean.load(Ordering::Relaxed)) });
        w.begin(48_000, 0);
        let ramp: Vec<f32> = (0..48_000 * seconds).flat_map(|i| [i as f32 * 1e-6, i as f32 * 1e-6]).collect();
        assert_eq!(w.write(&ramp), 48_000 * seconds);
        (v, reader, control_twin)
    }

    /// Pasos de 20 ms en los que la pagina lee lo que sonaria en ellos; devuelve lo leido.
    fn read_along(v: &mut Voice, page: &mut RingReader<Shm>, control: &Control<Shm>, at: &mut Instant, steps: usize) -> Vec<f32> {
        let mut got = Vec::new();
        for _ in 0..steps {
            *at += Duration::from_millis(20);
            v.tick(false, *at);
            page.segment();
            if control.running() {
                page.read(&mut got, 960);
            }
        }
        got.into_iter().step_by(2).collect()
    }

    /// El sonido de un elemento capturado va al anillo de su pagina y el reloj avanza con lo que
    /// ella lee: sin leer, el elemento espera. No se abre ningun dispositivo (`null_audio` no
    /// cuenta) y el silencio de la pestana no lo calla.
    #[test]
    fn a_captured_element_advances_only_as_the_page_reads() {
        let t0 = Instant::now();
        let (mut v, mut page, control) = captured(3, Arc::new(AtomicBool::new(true)), t0);
        v.tab_muted = true;
        let mut at = t0;
        for _ in 0..50 {
            at += Duration::from_millis(20);
            v.tick(false, at);
        }
        assert!(v.clock < 0.01 && !v.starved, "sin lector espera: {}", v.clock);
        assert!(matches!(v.sink, Sink::Page(_)) && v.device_energy == 0.0 && v.heard.is_none());
        let heard = read_along(&mut v, &mut page, &control, &mut at, 50);
        assert!((0.9..=1.0).contains(&v.clock), "lee un segundo: {}", v.clock);
        assert!(heard.len() >= 47_000 && heard.iter().any(|&s| s > 0.04), "{} {:?}", heard.len(), heard.last());
    }

    /// Sin constar que la respuesta es del mismo origen (o permitida), la pagina solo recibe ceros,
    /// y el elemento avanza igual.
    #[test]
    fn a_captured_element_of_another_origin_is_zeros() {
        let t0 = Instant::now();
        let clean = Arc::new(AtomicBool::new(false));
        let (mut v, mut page, control) = captured(3, clean.clone(), t0);
        let mut at = t0;
        let heard = read_along(&mut v, &mut page, &control, &mut at, 50);
        assert!(heard.len() >= 47_000 && heard.iter().all(|&s| s == 0.0), "{}", heard.len());
        assert!(v.clock > 0.9 && v.total_energy == 0.0, "{}", v.clock);
        clean.store(true, Ordering::Relaxed);
        let heard = read_along(&mut v, &mut page, &control, &mut at, 20);
        assert!(heard.iter().any(|&s| s > 0.0));
    }

    /// Esperando imagen (`MEDIA_STARVING`) o en pausa la pagina no lee: calla, y al seguir sigue
    /// justo donde iba, sin saltos ni rafagas. Un salto descarta lo que no llego a leerse.
    #[test]
    fn a_captured_element_waits_without_skipping_and_drops_on_a_seek() {
        let t0 = Instant::now();
        let (mut v, mut page, control) = captured(3, Arc::new(AtomicBool::new(true)), t0);
        v.has_video = true;
        let media = Control(twin_of(&v.control.0));
        let mut at = t0;
        let mut heard = read_along(&mut v, &mut page, &control, &mut at, 25);
        media.set_media_flags(MEDIA_STARVING);
        let waiting = read_along(&mut v, &mut page, &control, &mut at, 25);
        assert!(waiting.is_empty() && !control.running(), "{} {}", waiting.len(), v.clock);
        media.set_media_flags(0);
        heard.extend(read_along(&mut v, &mut page, &control, &mut at, 25));
        // Tras la rampa de ganancia del principio, cada muestra sigue a la anterior.
        let steady = &heard[5760..];
        assert!(steady.windows(2).all(|w| w[1] > w[0] && w[1] - w[0] < 1.5e-6), "sin huecos ni repeticiones");
        assert!(heard.len() <= 48_000 + 960);
        // El salto: lo que habia en cola no sale.
        let last = *heard.last().unwrap();
        let queued = match &v.sink {
            Sink::Page(c) => c.ring.queued(),
            _ => 0,
        };
        assert!(queued > 2000, "{queued}");
        v.stop(false);
        page.segment();
        assert_eq!(page.available(), 0);
        let after = read_along(&mut v, &mut page, &control, &mut at, 10);
        assert!(after.first().is_some_and(|&s| s > last + 0.002), "{last} {:?}", after.first());
    }

    /// Una salida de Web Audio suena en cuanto tiene algo, aunque sea poco (el contexto calcula
    /// solo 50 ms por delante del reloj), y su reloj cuenta lo que sono a la frecuencia con que se
    /// abrio, tambien fuera de la que admite el dispositivo. Lo que la pagina escriba en la
    /// cabecera del anillo (otra frecuencia, otro tiempo, tramos nuevos sin parar) no lo cambia.
    #[test]
    fn a_web_audio_stream_plays_what_it_has_at_its_own_rate() {
        for rate in [3000u32, 44_100, 768_000] {
            let t0 = Instant::now();
            let (control, ring) = (SharedMemory::create(CONTROL_LEN).unwrap(), SharedMemory::create(ring_len(1 << 18)).unwrap());
            let page = twin(&ring);
            let mut w = RingWriter::new(twin(&ring)).unwrap();
            let mut v = Voice::new(Arc::new(Shm(control)), Shm(ring), t0).unwrap();
            v.stream = Some(rate);
            (v.has_audio, v.sample_rate, v.playing) = (true, rate, true);
            // El mezclador empieza antes de que la pagina escriba nada.
            let mut at = t0;
            for _ in 0..3 {
                at += Duration::from_millis(10);
                v.tick(true, at);
            }
            assert!(v.starved);
            w.begin(rate, 0);
            let hz = f64::from(rate);
            let mut written = 0.0;
            for i in 0..100 {
                // Como el contexto: 50 ms por delante del reloj.
                let want = ((v.clock + 0.05) * hz - written).max(0.0) as usize;
                written += w.write(&vec![0.25; want * 2]) as f64;
                if i % 10 == 5 {
                    // La pagina reescribe la cabecera: otro tramo, otra frecuencia, otro tiempo.
                    // (Generacion en el byte 16, frecuencia en el 20 y tiempo en el 32.)
                    page.store_u32(16, page.load_u32(16).wrapping_add(1));
                    page.store_u32(20, 8000);
                    page.store_u64(32, 1 << 40);
                }
                at += Duration::from_millis(10);
                v.tick(true, at);
            }
            assert_eq!(v.sample_rate, rate);
            // El dispositivo se abre dentro de lo que admite (8000 a 192 000 Hz).
            assert_eq!(v.out_rate(), rate.clamp(8000, 192_000));
            assert!(v.total_energy > 0.0, "{rate} Hz: suena");
            // 1 s de pared: el reloj sigue lo que sono, como mucho 0,12 s por detras.
            assert!(v.clock > 0.75 && v.clock <= 1.0 + 1e-9, "{rate} Hz: reloj {}", v.clock);
            assert!(v.clock <= written / hz + 1e-9, "{rate} Hz: no pasa de lo escrito: {} {}", v.clock, written / hz);
        }
    }

    /// Al doble de velocidad se consume el doble de medio y se entrega una vez el tiempo de pared,
    /// conservando el tono o no; al volver a 1 no queda nada estirado.
    #[test]
    fn preserving_the_pitch_keeps_the_clock_and_the_output_rate() {
        for preserve in [true, false] {
            let t0 = Instant::now();
            let (control, ring) = (SharedMemory::create(CONTROL_LEN).unwrap(), SharedMemory::create(ring_len(48_000 * 4)).unwrap());
            let mut w = RingWriter::new(twin(&ring)).unwrap();
            let mut v = Voice::new(Arc::new(Shm(control)), Shm(ring), t0).unwrap();
            (v.has_audio, v.playing, v.rate, v.preserve_pitch) = (true, true, 2.0, preserve);
            w.begin(48_000, 0);
            let sound: Vec<f32> = (0..48_000 * 2 * 3).map(|i| ((i / 2) as f32 * 0.0576).sin() * 0.5).collect();
            assert_eq!(w.write(&sound), 48_000 * 3);
            let mut at = t0;
            for _ in 0..100 {
                at += Duration::from_millis(10);
                v.tick(true, at);
            }
            let made = v.total_samples as f64 / 2.0 / 48_000.0;
            assert!((0.9..=1.4).contains(&made), "conserva {preserve}: entregados {made} s");
            assert!((1.8..=2.05).contains(&v.clock), "conserva {preserve}: reloj {}", v.clock);
            assert_eq!(v.stretched.is_empty(), !preserve);
            v.rate = 1.0;
            at += Duration::from_millis(200);
            v.tick(true, at);
            assert!(v.stretched.is_empty());
        }
    }

    /// Con tope de imagen el reloj no pasa de el, con o sin audio y con pasos cortos o largos (un
    /// equipo cargado da pocos turnos y largos); al subir el tope, sigue; sin tope, tambien.
    #[test]
    fn the_clock_never_passes_the_video_limit() {
        for (audio, step_ms) in [(false, 20u64), (false, 700), (true, 10), (true, 100)] {
            let t0 = Instant::now();
            let (control, ring) = (SharedMemory::create(CONTROL_LEN).unwrap(), SharedMemory::create(ring_len(48_000 * 4)).unwrap());
            let (media, mut w) = (Control(twin(&control)), RingWriter::new(twin(&ring)).unwrap());
            let mut v = Voice::new(Arc::new(Shm(control)), Shm(ring), t0).unwrap();
            (v.has_video, v.has_audio, v.playing) = (true, audio, true);
            if audio {
                w.begin(48_000, 0);
                assert!(w.write(&vec![0.0; 48_000 * 2 * 3]) > 48_000 * 2);
            }
            let mut at = t0;
            for (limit, steps, reach) in [(Some(1), 4000 / step_ms, 0.85), (Some(2), 4000 / step_ms, 1.85), (None, 1000 / step_ms + 2, 2.0)] {
                media.set_video_limit(limit.map(|l| l * TICKS));
                for _ in 0..steps {
                    at += Duration::from_millis(step_ms);
                    v.tick(true, at);
                    assert!(limit.is_none_or(|l| v.clock <= l as f64 + 1e-9), "audio {audio}, pasos de {step_ms} ms: {} pasa de {limit:?}", v.clock);
                }
                assert!(v.clock > reach && (limit.is_none() || v.starved), "audio {audio}, pasos de {step_ms} ms, tope {limit:?}: llega y espera: {}", v.clock);
            }
        }
    }
}
