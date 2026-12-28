//! Un reproductor dentro del proceso de medios: demultiplexa, decodifica un poco por delante
//! del reloj y publica cada fotograma cuando le toca.
//!
//! El reloj lo lleva el navegador (es quien tiene el dispositivo de audio) y se lee de la
//! memoria de control. El audio se adelanta hasta llenar el anillo; la imagen, unos pocos
//! fotogramas. Con las colas llenas el hilo duerme.

use super::Shm;
use super::cache::Cache;
use super::mse::Store;
use super::opus::ADec;
#[cfg(not(target_os = "linux"))]
use super::opus::SoftFlac;
use super::remote::{self, GpuFrame, Pulled, Remote};
#[cfg(target_os = "linux")]
use crate::own::Demuxer;
use crate::soft::{SoftFrame, SoftVideo};
use sillar_media::audio::to_stereo;
use sillar_media::shared::{Control, FrameLayout, FrameWriter, MEDIA_AUDIO_DONE, MEDIA_FINISHED, MEDIA_STARVING, RingWriter, SharedBytes};
use sillar_protocol::gpu::{VIDEO_CODEC_H264, VIDEO_CODEC_HEVC, VIDEO_CODEC_VP9};
use sillar_protocol::media::FromMedia;
use sillar_protocol::{MAX_MEDIA_TICKS, MAX_VIDEO_SIDE};
use sillar_sys::ipc::Channel;
#[cfg(not(target_os = "linux"))]
use sillar_sys::media::Demuxer;
use sillar_sys::media::{ColorMatrix, Container, Demuxed, Packet, PixelLayout, StreamKind, TICKS_PER_SECOND, VideoDecoder, VideoFrame};
use sillar_sys::wait;
use std::collections::VecDeque;
use std::io;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// Fotogramas decodificados por delante del reloj.
pub(super) const VIDEO_AHEAD: usize = sillar_protocol::gpu::VIDEO_AHEAD;
/// Espera cuando un decodificador no admite mas entrada y aun no tiene salida: sus hilos estan
/// trabajando, y volver a preguntar sin parar les quita la CPU que necesitan.
const DECODER_WAIT: Duration = Duration::from_millis(2);
/// Bytes comprimidos aparcados (flujos mal entrelazados, video oculto).
const MAX_PARKED: usize = 48 << 20;
/// Retraso a partir del cual se salta al siguiente fotograma clave.
const LATE: i64 = TICKS_PER_SECOND / 2;
/// Fotogramas muy atrasados seguidos que no se muestran como mucho (ver [`too_late`]).
const MAX_LATE_RUN: u8 = 30;
/// Hueco de audio que se rellena con silencio como maximo.
const MAX_SILENCE: i64 = 10 * TICKS_PER_SECOND;
/// Veces que un video sin decodificador aqui (HEVC, VP9 grande) se vuelve a pedir a la GPU tras
/// perderla.
const MAX_RECOVERIES: u8 = 2;
/// La cabecera puede tardar lo que tarde la red; de un analizador atascado se ocupa [`Pulse`].
const HEADER_TIMEOUT: Duration = Duration::from_secs(600);

pub enum Cmd {
    Frames(Shm, u32, u32),
    Seek(i64, u32),
    Visible(bool),
}

/// Senal de vida de un reproductor. Un archivo malicioso puede dejar atascado para siempre el
/// analizador o el decodificador del sistema, y a ese hilo no se le puede interrumpir: un
/// vigilante lo detecta y avisa a la pagina.
#[derive(Default)]
pub struct Pulse {
    /// Pasos empezados; impar mientras uno esta en curso.
    steps: AtomicU32,
}

impl Pulse {
    fn enter(&self) {
        self.steps.fetch_or(1, Ordering::AcqRel);
    }
    fn leave(&self) {
        let s = self.steps.load(Ordering::Acquire);
        if s & 1 == 1 {
            self.steps.store(s.wrapping_add(1), Ordering::Release);
        }
    }
    /// Paso en curso, si lo hay.
    pub fn current(&self) -> Option<u32> {
        Some(self.steps.load(Ordering::Acquire)).filter(|s| s & 1 == 1)
    }
}

pub struct Opened {
    pub player: u32,
    pub container: Container,
    /// Reproductor de Media Source Extensions: las muestras vienen de aqui y no de `cache`.
    pub mse: Option<Arc<Store>>,
    pub cache: Arc<Cache>,
    pub control: Arc<Control<Arc<Shm>>>,
    pub audio: Shm,
    pub chan: Arc<Channel>,
    pub rx: wait::Receiver<Cmd>,
    pub pulse: Arc<Pulse>,
    /// El navegador permite decodificar el video en el proceso de GPU; sus respuestas llegan aqui.
    pub gpu: Option<Arc<remote::Shared>>,
}

pub fn run(o: Opened) {
    let (player, chan, cache) = (o.player, o.chan.clone(), o.cache.clone());
    let r = Player::open(o).and_then(|mut p| p.run());
    if let Err((code, e)) = r
        && !cache.closed()
    {
        let code = if cache.failed() { 2 } else { code };
        let message: String = e.to_string().chars().take(100).collect();
        let _ = chan.send(&FromMedia::Error { player, code, message }.encode());
    }
}

/// Codigo de `MediaError` y causa.
type Failure = (u8, io::Error);

fn decode_error(e: io::Error) -> Failure {
    (3, e)
}

/// De donde salen las muestras comprimidas.
enum Source {
    /// Un archivo, con el demultiplexador del sistema.
    File(Demuxer),
    /// Lo que la pagina anadio a su `MediaSource`.
    Mse(Arc<Store>),
}

impl Source {
    fn streams(&self) -> Vec<(u32, StreamKind)> {
        match self {
            Source::File(d) => d.streams().iter().map(|s| (s.index, s.kind)).collect(),
            Source::Mse(s) => s.streams(),
        }
    }
    fn video_decoder(&self, i: u32) -> io::Result<VideoDecoder> {
        match self {
            Source::File(d) => d.video_decoder(i),
            Source::Mse(s) => s.video_decoder(i),
        }
    }
    /// Codec (`VIDEO_CODEC_*`), tamano y conjuntos de parametros de un flujo que se puede
    /// decodificar en el proceso de GPU.
    fn gpu_config(&self, i: u32) -> Option<(u8, u32, u32, Vec<u8>)> {
        match self {
            Source::File(d) => match d.video_config(i).ok()? {
                (sillar_sys::media::Codec::H264, w, h, seq) => Some((VIDEO_CODEC_H264, w, h, seq)),
                (sillar_sys::media::Codec::Hevc, w, h, seq) => Some((VIDEO_CODEC_HEVC, w, h, seq)),
                // VP9 no necesita cabeceras aparte: van en cada fotograma clave.
                (sillar_sys::media::Codec::Vp9, w, h, _) => Some((VIDEO_CODEC_VP9, w, h, Vec::new())),
                _ => None,
            },
            Source::Mse(s) => s
                .video_config(i)
                .map(|(hevc, w, h, c)| (if hevc { VIDEO_CODEC_HEVC } else { VIDEO_CODEC_H264 }, w, h, c))
                .or_else(|| s.vp9_config(i).map(|(w, h)| (VIDEO_CODEC_VP9, w, h, Vec::new()))),
        }
    }

    /// Proporcion de los pixeles de la imagen. Se decide solo aqui, la misma por software y por la
    /// GPU: cuenta la del contenedor. La del flujo (la VUI del SPS) no, como en Chrome, donde un
    /// video que solo la dice ahi tiene de ancho el codificado; los decodificadores no la dan, para
    /// que nadie la aplique otra vez.
    fn video_par(&self, i: u32) -> (u32, u32) {
        match self {
            Source::File(d) => d.video_par(i),
            Source::Mse(s) => s.video_par(i).unwrap_or((1, 1)),
        }
    }

    /// Decodificador en este proceso: VP8 y VP9 con los propios (hasta 1080p; el del sistema es
    /// una extension que este proceso no siempre puede cargar); lo demas con el del sistema.
    fn local_video(&self, i: u32) -> io::Result<VDec> {
        use sillar_sys::media::Codec;
        let own = match self {
            Source::Mse(s) => s.vp8_config(i).map(|d| (Codec::Vp8, d)).or_else(|| s.vp9_config(i).map(|d| (Codec::Vp9, d))),
            Source::File(d) => {
                let stream = d.streams().iter().find(|s| s.index == i && matches!(s.codec, Codec::Vp8 | Codec::Vp9));
                // Uno de un archivo mayor de lo que se decodifica por software, con el del sistema.
                stream.filter(|s| sillar_media::vp9::software_ok(s.width, s.height)).map(|s| (s.codec, (s.width, s.height)))
            }
        };
        match own {
            Some((codec, (w, h))) => SoftVideo::new(codec == Codec::Vp8, w, h).map(VDec::Soft),
            None => self.video_decoder(i).map(VDec::Local),
        }
    }
    fn audio_decoder(&self, i: u32) -> io::Result<ADec> {
        match self {
            #[cfg(target_os = "linux")]
            Source::File(d) => d.audio_decoder(i),
            #[cfg(not(target_os = "linux"))]
            Source::File(d) => d.audio_decoder(i).map(ADec::System).or_else(|e| {
                // FLAC dentro de MP4: Windows lo demultiplexa pero no lo decodifica.
                let flac = d.streams().iter().find(|s| s.index == i && s.codec == sillar_sys::media::Codec::Flac);
                flac.map_or(Err(e), |s| SoftFlac::headerless(s.sample_rate, s.channels).map(|d| ADec::Flac(Box::new(d))))
            }),
            Source::Mse(s) => s.audio_decoder(i),
        }
    }
    fn select(&self, i: u32) -> io::Result<()> {
        match self {
            Source::File(d) => d.select(i, true),
            Source::Mse(_) => Ok(()),
        }
    }
    fn duration(&self) -> Option<i64> {
        match self {
            Source::File(d) => d.duration(),
            // La lleva la pagina (`MediaSource.duration`).
            Source::Mse(_) => None,
        }
    }
    fn seek(&self, ticks: i64) -> io::Result<()> {
        match self {
            Source::File(d) => seek_file(d, ticks),
            Source::Mse(s) => {
                s.seek(ticks);
                Ok(())
            }
        }
    }
}

/// El demultiplexador de Windows no deja saltar al final de un archivo ni mas alla
/// (`MF_E_INVALID_POSITION`): se salta justo antes, y lo que quede hasta `ticks` se descarta al
/// decodificar, como en cualquier salto.
fn seek_file(d: &Demuxer, ticks: i64) -> io::Result<()> {
    d.seek(d.duration().map_or(ticks, |end| ticks.min((end - 1).max(0))))
}

/// Donde se decodifica el video.
enum VDec {
    Local(VideoDecoder),
    /// En el proceso de GPU: los fotogramas se quedan alli.
    Gpu(Remote),
    /// VP8 o VP9 con el decodificador propio.
    Soft(SoftVideo),
}

impl VDec {
    /// `queued`: fotogramas suyos que el reproductor tiene sin mostrar.
    fn push(&mut self, p: &Packet, queued: usize) -> io::Result<bool> {
        match self {
            VDec::Local(d) => d.push(p),
            VDec::Gpu(r) => r.push(p, queued),
            VDec::Soft(d) => d.push(p),
        }
    }
    fn pull(&mut self) -> io::Result<Pulled<Ready>> {
        let ready = match self {
            VDec::Local(d) => d.pull()?.map(|f| Ready::new(f.time, f.duration, Decoded::Local(f))),
            VDec::Gpu(r) => {
                return Ok(match r.pull()? {
                    Pulled::Frame(f) => Pulled::Frame(Ready::new(f.time, f.duration, Decoded::Gpu(f))),
                    Pulled::Input => Pulled::Input,
                    Pulled::Waiting => Pulled::Waiting,
                });
            }
            VDec::Soft(d) => d.pull().map(|f| Ready::new(f.time, f.duration, Decoded::Soft(f))),
        };
        Ok(ready.map_or(Pulled::Input, Pulled::Frame))
    }
    /// Si puede esperar un momento a su proceso (solo el de GPU), o hay otra cosa que hacer.
    fn set_patient(&mut self, patient: bool) {
        if let VDec::Gpu(r) = self {
            r.patient = patient;
        }
    }
    /// Descarta lo pendiente por ir por detras del reloj (ver [`Remote::skip`]).
    fn skip(&mut self) {
        match self {
            VDec::Gpu(r) => r.skip(),
            _ => self.flush(),
        }
    }
    fn drain(&mut self) {
        match self {
            VDec::Local(d) => d.drain(),
            VDec::Gpu(r) => r.drain(),
            // No retiene nada.
            VDec::Soft(_) => {}
        }
    }
    fn flush(&mut self) {
        match self {
            VDec::Local(d) => d.flush(),
            VDec::Gpu(r) => r.flush(),
            VDec::Soft(d) => d.flush(),
        }
    }
    fn size(&self) -> Option<(u32, u32)> {
        match self {
            VDec::Local(d) => d.format().map(|f| (f.width, f.height)),
            VDec::Gpu(r) => Some((r.width, r.height)),
            VDec::Soft(d) => Some(d.size()),
        }
    }
    fn is_gpu(&self) -> bool {
        matches!(self, VDec::Gpu(_))
    }
}

enum Decoded {
    Local(VideoFrame),
    Gpu(GpuFrame),
    Soft(SoftFrame),
}

/// Fotograma listo para mostrarse cuando le toque.
struct Ready {
    time: i64,
    duration: i64,
    frame: Decoded,
    /// La proporcion de pixel de la configuracion con la que se decodifico.
    par: (u32, u32),
}

impl Ready {
    fn new(time: i64, duration: i64, frame: Decoded) -> Ready {
        Ready { time, duration, frame, par: (1, 1) }
    }
    fn size(&self) -> (u32, u32) {
        match &self.frame {
            Decoded::Local(f) => (f.format.width, f.format.height),
            Decoded::Gpu(f) => (f.width, f.height),
            Decoded::Soft(f) => f.size(),
        }
    }
    /// El tamano natural (con la proporcion de sus pixeles).
    fn natural(&self) -> (u32, u32) {
        let (w, h) = self.size();
        sillar_media::natural_size(w, h, self.par)
    }
    fn gpu_id(&self) -> Option<u32> {
        match &self.frame {
            Decoded::Gpu(f) => Some(f.frame),
            Decoded::Local(_) | Decoded::Soft(_) => None,
        }
    }
}

struct Video {
    stream: u32,
    dec: VDec,
    /// La proporcion de pixel de la configuracion del decodificador.
    par: (u32, u32),
    parked: VecDeque<Packet>,
    parked_bytes: usize,
    ready: VecDeque<Ready>,
    /// El ultimo decodificado de antes del punto de salto, por si el salto acaba sin ninguno
    /// posterior.
    before: Option<Ready>,
    writer: Option<FrameWriter<Shm>>,
    /// Tamano pedido al navegador y aun sin respuesta.
    asked: Option<(u32, u32)>,
    /// El contenedor ya no tiene mas muestras de este flujo.
    finished: bool,
    /// Se aviso al decodificador de que no hay mas entrada, y ya salio todo.
    draining: bool,
    drained: bool,
    /// Fin del ultimo fotograma publicado.
    end: i64,
    /// Lo que acaba antes solo sirve de referencia: se sustituyo lo de detras de lo que ya se
    /// veia ([`Store::catch_up`]) y ensenarlo seria ir hacia atras.
    floor: i64,
    /// Cambio de configuracion pendiente (otra calidad en Media Source Extensions): cuantas
    /// muestras aparcadas son aun de la anterior. Mientras, no se leen mas; cuando entran todas
    /// se vacia el decodificador y se abre otro con la configuracion nueva.
    switch: Option<usize>,
    /// Media Source Extensions: la ultima vez que se pidio, no habia mas video que leer.
    no_data: bool,
    /// Vuelta a la GPU pedida y aun sin respuesta (ver `back_to_gpu`).
    next_gpu: Option<Remote>,
    /// Muy atrasados seguidos sin mostrar.
    late_run: u8,
    lag: Lag,
    /// El tamano al abrir y el del ultimo fotograma mostrado: la pagina sabe cuando cambia.
    opened: (u32, u32),
    shown: Option<(u32, u32)>,
    /// Hubo un cambio de configuracion: el primero que se muestre puede ser ya de otro tamano.
    reconfigured: bool,
}

/// Si el fotograma que se va a mostrar, de tamano natural `size`, cambia el del video, se dice.
fn show_size(v: &mut Video, size: (u32, u32), o: &Shared) {
    let changed = match v.shown.replace(size) {
        Some(before) => before != size,
        None => v.reconfigured && size != v.opened,
    };
    if changed && size.0.max(size.1) <= MAX_VIDEO_SIDE {
        let _ = o.chan.send(&FromMedia::Resize { player: o.player, width: size.0, height: size.1 }.encode());
    }
}

/// Lo ultimo contado de la descarga: cuando, que tramos hay y si esta suspendida.
type Told = (Instant, Vec<(u64, u64)>, bool);

struct Audio {
    stream: u32,
    dec: ADec,
    parked: VecDeque<Packet>,
    parked_bytes: usize,
    /// Estereo listo para el anillo.
    pcm: Vec<f32>,
    ring: RingWriter<Shm>,
    started: bool,
    finished: bool,
    draining: bool,
    drained: bool,
    /// Fin de lo leido del contenedor.
    read_to: i64,
    /// Con Media Source Extensions: la pagina aun no ha anadido mas.
    no_data: bool,
    /// Al volver atras solo el video en un archivo, lo que se relee de antes de aqui ya se tiene.
    resume: i64,
}

struct Player {
    o: Shared,
    demux: Source,
    video: Option<Video>,
    audio: Option<Audio>,
    /// Los flujos que aun no han llegado a su fin.
    open_streams: usize,
    visible: bool,
    /// Descarta lo anterior a este instante (tras un salto).
    from: i64,
    /// Publica el primer fotograma sin esperar al reloj.
    preview: bool,
    seeking: Option<u32>,
    state: u8,
    ended: bool,
    last_ranges: Option<Told>,
    /// En la mirada anterior la descarga ya no traia nada.
    quiet: bool,
    /// En la ultima vuelta un decodificador rechazo entrada sin tener salida.
    decoder_full: bool,
    /// Ver [`MAX_RECOVERIES`].
    recoveries: u8,
}

struct Shared {
    gpu: Option<Arc<remote::Shared>>,
    player: u32,
    cache: Arc<Cache>,
    control: Arc<Control<Arc<Shm>>>,
    chan: Arc<Channel>,
    rx: wait::Receiver<Cmd>,
    pulse: Arc<Pulse>,
}

impl Player {
    fn open(o: Opened) -> Result<Player, Failure> {
        let Opened { player, container, mse, cache, control, audio, chan, rx, pulse, gpu } = o;
        pulse.enter();
        let demux = match mse {
            Some(store) => {
                if !store.wait_tracks() {
                    return Err((4, io::Error::other("sin pistas")));
                }
                Source::Mse(store)
            }
            None => Source::File(Demuxer::open(cache.clone(), container, HEADER_TIMEOUT).map_err(|e| (4, e))?),
        };
        let mut failed: Option<io::Error> = None;
        let mut video = None;
        let mut sound = None;
        // Primer flujo de cada clase que se pueda decodificar.
        for (index, kind) in demux.streams() {
            match kind {
                StreamKind::Video if video.is_none() => {
                    match open_video(&demux, index, player, &chan, gpu.as_ref(), gpu.as_ref().is_some_and(|g| g.take_ready()), &control) {
                        Ok(dec) => {
                            video = Some(Video {
                                stream: index,
                                dec,
                                par: demux.video_par(index),
                                parked: VecDeque::new(),
                                parked_bytes: 0,
                                ready: VecDeque::new(),
                                before: None,
                                writer: None,
                                asked: None,
                                finished: false,
                                draining: false,
                                drained: false,
                                end: 0,
                                floor: 0,
                                switch: None,
                                no_data: false,
                                next_gpu: None,
                                late_run: 0,
                                lag: Lag::Synced,
                                opened: (0, 0),
                                shown: None,
                                reconfigured: false,
                            })
                        }
                        Err(e) => failed = Some(e),
                    }
                }
                StreamKind::Audio if sound.is_none() => match demux.audio_decoder(index) {
                    Ok(dec) => sound = Some((index, dec)),
                    Err(e) => failed = Some(e),
                },
                _ => {}
            }
        }
        let audio = match sound {
            Some((stream, dec)) => {
                let ring = RingWriter::new(audio).ok_or_else(|| decode_error(io::Error::other("anillo de audio")))?;
                Some(Audio {
                    stream,
                    dec,
                    parked: VecDeque::new(),
                    parked_bytes: 0,
                    pcm: Vec::new(),
                    ring,
                    started: false,
                    no_data: false,
                    finished: false,
                    draining: false,
                    drained: false,
                    read_to: i64::MIN,
                    resume: i64::MIN,
                })
            }
            None => None,
        };
        // Un video sin imagen decodificable no se reproduce a medias: la pagina probara otra fuente.
        let wanted_video = demux.streams().iter().any(|s| s.1 == StreamKind::Video);
        if (video.is_none() && audio.is_none()) || (wanted_video && video.is_none()) {
            return Err((4, failed.unwrap_or_else(|| io::Error::other("sin flujos reproducibles"))));
        }
        for s in [video.as_ref().map(|v| v.stream), audio.as_ref().map(|a| a.stream)].into_iter().flatten() {
            demux.select(s).map_err(|e| (4, e))?;
        }
        let (w, h) = match &video {
            Some(v) => {
                let (w, h) = v.dec.size().ok_or_else(|| decode_error(io::Error::other("video sin formato")))?;
                sillar_media::natural_size(w, h, v.par)
            }
            None => (0, 0),
        };
        let duration = demux.duration().map_or(-1, |d| d.min(MAX_MEDIA_TICKS));
        if let Some(v) = &mut video {
            v.opened = (w, h);
        }
        let meta = FromMedia::Metadata { player, duration, width: w, height: h, has_audio: audio.is_some(), has_video: video.is_some() };
        let _ = chan.send(&meta.encode());
        let open_streams = usize::from(video.is_some()) + usize::from(audio.is_some());
        let o = Shared { gpu, player, cache, control, chan, rx, pulse };
        Ok(Player {
            o,
            demux,
            video,
            audio,
            open_streams,
            visible: true,
            from: 0,
            preview: true,
            seeking: None,
            state: 1,
            ended: false,
            last_ranges: None,
            quiet: false,
            decoder_full: false,
            recoveries: 0,
        })
    }

    fn send(&self, m: FromMedia) {
        let _ = self.o.chan.send(&m.encode());
    }

    fn run(&mut self) -> Result<(), Failure> {
        loop {
            if self.o.cache.closed() {
                return Ok(());
            }
            if self.o.control.running() {
                self.o.cache.set_playing();
            }
            self.o.pulse.enter();
            let t = Instant::now();
            self.present();
            self.o.control.add(7, t.elapsed().as_micros() as u32);
            self.feed_ring();
            let busy = self.advance()?;
            self.report();
            self.o.pulse.leave();
            // Un decodificador lleno sin salida cuenta como trabajo pendiente, pero no se le
            // pregunta en bucle: con el equipo saturado ese giro llego a gastar un nucleo entero.
            let wait = match (busy, std::mem::take(&mut self.decoder_full)) {
                (true, _) => Duration::ZERO,
                (false, true) => self.idle_time().min(DECODER_WAIT),
                (false, false) => self.idle_time(),
            };
            self.o.control.count(0);
            if wait.is_zero() {
                self.o.control.count(1);
            }
            // Con video en marcha y a la vista, cada fotograma sale a su hora.
            let precise = wait < wait::SOON && self.visible && self.o.control.running() && self.video.as_ref().is_some_and(|v| !v.ready.is_empty());
            match self.o.rx.recv_timeout(wait, precise) {
                Ok(c) => {
                    self.command(c)?;
                    while let Ok(c) = self.o.rx.try_recv() {
                        self.command(c)?;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    /// Cuanto dormir cuando las colas estan llenas.
    fn idle_time(&self) -> Duration {
        // Con audio esperando sitio en el anillo se vuelve pronto, tambien en pausa.
        let audio = self.audio.as_ref().is_some_and(|a| a.started && !a.pcm.is_empty());
        let most = Duration::from_millis(if audio { 10 } else { 250 });
        if !self.o.control.running() {
            return most;
        }
        let next = self.video.as_ref().and_then(|v| v.ready.front()).map(|f| f.time - self.o.control.clock_at(sillar_sys::time::monotonic()));
        let ms = next.map_or(40, |t| (t / (TICKS_PER_SECOND / 1000)).clamp(1, 40));
        // Tambien entonces cada fotograma sale a su hora.
        Duration::from_millis(ms as u64).min(most)
    }

    fn command(&mut self, c: Cmd) -> Result<(), Failure> {
        match c {
            Cmd::Frames(shm, w, h) => {
                if let Some(v) = &mut self.video {
                    v.writer = FrameLayout::new(w, h).and_then(|l| FrameWriter::new(shm, l));
                    v.asked = None;
                }
            }
            Cmd::Visible(visible) => self.visible = visible,
            Cmd::Seek(ticks, seq) => {
                // La pagina vuelve a dar por hecho que se descarga: hay que volver a contarlo.
                (self.quiet, self.last_ranges) = (false, None);
                self.restart_at(ticks)?;
                self.seeking = Some(seq);
                // La pagina baja a solo metadatos al saltar: se le vuelve a contar lo que haya.
                self.state = 1;
            }
        }
        Ok(())
    }

    /// Vuelve a leer y decodificar desde `ticks` (el fotograma clave anterior y, sin mostrarlo,
    /// lo que hay hasta alli).
    fn restart_at(&mut self, ticks: i64) -> Result<(), Failure> {
        self.demux.seek(ticks).map_err(decode_error)?;
        let flags = self.o.control.media_flags();
        self.o.control.set_media_flags(flags & !(MEDIA_FINISHED | MEDIA_AUDIO_DONE));
        self.open_streams = 0;
        if let Some(v) = &mut self.video {
            v.dec.flush();
            v.parked.clear();
            v.ready.clear();
            (v.before, v.lag) = (None, Lag::Synced);
            (v.parked_bytes, v.finished, v.draining, v.drained, v.end, v.no_data) = (0, false, false, false, ticks, false);
            v.floor = 0;
            if v.switch.is_some() {
                // No queda nada de la configuracion anterior que decodificar.
                reopen(v, &self.demux, &self.o)?;
            }
            self.open_streams += 1;
        }
        if let Some(a) = &mut self.audio {
            a.dec.flush();
            a.parked.clear();
            a.pcm.clear();
            (a.parked_bytes, a.finished, a.draining, a.drained, a.started) = (0, false, false, false, false);
            (a.read_to, a.resume) = (i64::MIN, i64::MIN);
            self.open_streams += 1;
        }
        (self.from, self.preview, self.ended) = (ticks, true, false);
        Ok(())
    }

    /// El proceso de GPU fallo o dejo de componer este video: se sigue por software desde el
    /// siguiente fotograma clave aparcado o, si no lo hay (un video con un solo fotograma clave),
    /// desde el anterior al instante actual, como un salto que la pagina no ve. Los fotogramas que
    /// estaban en la GPU se pierden. El sonido que ya suena no se toca (ver [`Self::restart_video`]).
    fn fall_back(&mut self, why: io::Error) -> Result<bool, Failure> {
        let v = self.video.as_mut().expect("hay video");
        if let Some(n) = v.switch.take() {
            // El decodificador nuevo es ya de la configuracion siguiente: lo anterior no le sirve.
            v.parked_bytes -= v.parked.drain(..n.min(v.parked.len())).map(|p| p.size()).sum::<usize>();
            v.draining = false;
        }
        v.par = self.demux.video_par(v.stream);
        // Sin decodificador aqui (VP9 de mas de 1080p), el error que cuenta es el de la GPU.
        v.dec = match self.demux.local_video(v.stream) {
            Ok(d) => d,
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                // Si lo que se perdio fue el proceso de GPU, se relanza: se le vuelve a pedir.
                let lost = why.kind() == io::ErrorKind::BrokenPipe && self.recoveries < MAX_RECOVERIES;
                if let VDec::Gpu(r) = &mut v.dec
                    && lost
                {
                    // Sin avisar: cerrar ahora cerraria el que se pide a continuacion.
                    r.abandon();
                }
                let Some(r) = lost.then(|| begin_gpu(&self.demux, v.stream, &self.o)).flatten() else { return Err(decode_error(why)) };
                self.recoveries += 1;
                VDec::Gpu(r)
            }
            Err(e) => return Err(decode_error(e)),
        };
        v.ready.clear();
        (v.before, v.lag) = (None, Lag::Catching);
        if let Some(k) = v.parked.iter().position(|p| p.keyframe) {
            v.parked_bytes -= v.parked.drain(..k).map(|p| p.size()).sum::<usize>();
            return Ok(true);
        }
        // Con un salto a medias se quiere la imagen de su destino (la de un video parado en su
        // final es la del ultimo fotograma, algo antes que el reloj).
        let clock = if self.preview { self.from } else { self.o.control.clock() };
        // Sonando, solo se vuelve atras la imagen.
        let sounding = self.o.control.running() && !self.preview && self.seeking.is_none() && self.audio.as_ref().is_some_and(|a| a.started);
        if sounding { self.restart_video(clock) } else { self.restart_at(clock) }?;
        Ok(true)
    }

    /// Como [`Self::restart_at`], solo para la imagen: vuelve al fotograma clave anterior a `clock`
    /// y decodifica sin mostrar hasta alli, con el sonido siguiendo sin tocar (el navegador lo esta
    /// oyendo y el reloj no se para).
    fn restart_video(&mut self, clock: i64) -> Result<(), Failure> {
        let v = self.video.as_mut().expect("hay video");
        match &self.demux {
            Source::Mse(store) => store.seek_track(v.stream, clock),
            Source::File(d) => {
                seek_file(d, clock).map_err(decode_error)?;
                // Se releera tambien el sonido: lo ya leido no se repite.
                if let Some(a) = &mut self.audio {
                    a.resume = a.read_to;
                }
            }
        }
        v.parked.clear();
        v.ready.clear();
        (v.before, v.lag) = (None, Lag::Catching);
        (v.parked_bytes, v.finished, v.draining, v.drained, v.end, v.no_data) = (0, false, false, false, clock, false);
        v.floor = 0;
        self.open_streams = 1 + usize::from(self.audio.as_ref().is_some_and(|a| !a.finished));
        let flags = self.o.control.media_flags();
        self.o.control.set_media_flags(flags & !MEDIA_FINISHED);
        (self.from, self.ended) = (clock, false);
        Ok(())
    }

    /// Publica el fotograma que toca y descarta los que ya pasaron.
    fn present(&mut self) {
        let clock = self.o.control.clock_at(sillar_sys::time::monotonic());
        let Some(v) = &mut self.video else { return };
        if !self.visible && !self.preview {
            // Nadie mira: ni se copian (ni se muestran los que estan en la GPU, que se sueltan).
            let mut released = None;
            while v.ready.front().is_some_and(|f| f.time <= clock) {
                let f = v.ready.pop_front().expect("hay fotograma");
                v.end = v.end.max(f.time + f.duration);
                released = f.gpu_id().or(released);
            }
            if let (Some(id), VDec::Gpu(r)) = (released, &v.dec) {
                r.release(id);
            }
            return;
        }
        let Some(front) = v.ready.front() else { return };
        let (w, h) = front.size();
        if front.gpu_id().is_some() {
            // En la GPU: nada que copiar; se dice cual toca y el navegador lo compone.
            let dec = &v.dec;
            let due = take_due(
                &self.o.control,
                &mut v.ready,
                self.preview,
                clock,
                |f| (f.time, (0, 0)),
                (0, 0),
                |skipped| {
                    if let (Some(id), VDec::Gpu(r)) = (skipped.gpu_id(), dec) {
                        r.release(id);
                    }
                },
            );
            let Some(f) = due else { return };
            v.end = v.end.max(f.time + f.duration);
            if too_late(v, self.preview, &f, clock) {
                self.o.control.frames_dropped(1);
                if let (Some(id), VDec::Gpu(r)) = (f.gpu_id(), &v.dec) {
                    r.release(id);
                }
                return;
            }
            self.preview = false;
            show_size(v, f.natural(), &self.o);
            if let (Some(id), VDec::Gpu(r)) = (f.gpu_id(), &v.dec) {
                r.show(id);
                let (w, h) = f.size();
                self.o.control.set_frame_size(w, h);
                self.o.control.set_frame_time(f.time);
                // Que la pagina sepa que ya hay imagen y abra el hueco donde la GPU la pone.
                self.o.control.bump_frame_seq();
            }
            return;
        }
        if v.writer.as_ref().is_none_or(|x| (x.layout().width, x.layout().height) != (w, h)) {
            if v.asked != Some((w, h)) && w <= MAX_VIDEO_SIDE && h <= MAX_VIDEO_SIDE {
                v.asked = Some((w, h));
                let _ = self.o.chan.send(&FromMedia::VideoConfig { player: self.o.player, width: w, height: h }.encode());
            }
            return;
        }
        let Some(f) = take_due(&self.o.control, &mut v.ready, self.preview, clock, |f| (f.time, f.size()), (w, h), drop) else { return };
        v.end = v.end.max(f.time + f.duration);
        if too_late(v, self.preview, &f, clock) {
            self.o.control.frames_dropped(1);
            return;
        }
        self.preview = false;
        let natural = f.natural();
        self.o.control.set_frame_size(w, h);
        self.o.control.set_frame_time(f.time);
        if let Some(x) = &mut v.writer {
            x.set_natural(natural.0, natural.1);
        }
        match (&mut v.writer, &f.frame) {
            (Some(w), Decoded::Local(frame)) => publish(w, &self.o.control, frame),
            (Some(w), Decoded::Soft(s)) => {
                let (matrix, full) = s.color();
                let mut line = Vec::new();
                w.publish(&self.o.control, s.time, matrix, full, |chroma, r, put| s.rows(chroma, r, &mut line, put));
            }
            _ => return,
        }
        // Ya publicado: quien reciba el tamano nuevo tiene el fotograma al que corresponde.
        show_size(v, natural, &self.o);
        let _ = self.o.chan.send(&FromMedia::Frame { player: self.o.player }.encode());
    }

    /// Lleva al anillo lo que quepa del audio decodificado.
    fn feed_ring(&mut self) {
        if let Some(a) = &mut self.audio
            && a.started
            && !a.pcm.is_empty()
        {
            let n = a.ring.write(&a.pcm);
            a.pcm.drain(..n * 2);
        }
    }

    /// Decodifica un paso mas si hace falta. `false` si no hay nada que hacer por ahora.
    fn advance(&mut self) -> Result<bool, Failure> {
        // Sin la GPU se pasa a software aunque no falte decodificar nada (en pausa con la cola
        // llena): los fotogramas, tambien el que se veia, se fueron con ella.
        if (self.visible || self.preview)
            && let Some(Video { dec: VDec::Gpu(r), .. }) = &self.video
            && let Some(why) = r.lost()
        {
            return self.fall_back(why);
        }
        let (mut want_video, mut want_audio) = (false, false);
        if let Some(v) = &mut self.video {
            if self.visible || self.preview {
                want_video = v.ready.len() < VIDEO_AHEAD && !v.drained;
            } else {
                // Sin verse solo se guarda lo que hara falta para volver: desde el ultimo
                // fotograma clave que ya paso.
                let clock = self.o.control.clock();
                if let Some(n) = v.switch {
                    // Nadie lo ve: lo que queda de la configuracion anterior se tira y se cambia ya.
                    v.parked_bytes -= v.parked.drain(..n.min(v.parked.len())).map(|p| p.size()).sum::<usize>();
                    reopen(v, &self.demux, &self.o)?;
                }
                let keep = v.parked.iter().rposition(|p| p.keyframe && p.time <= clock).unwrap_or(0);
                if keep > 0 {
                    v.parked_bytes -= v.parked.drain(..keep).map(|p| p.size()).sum::<usize>();
                    v.dec.flush();
                }
                // Sin audio que marque el paso (no hay o ya se leyo entero), se lee hasta el reloj:
                // si no, nadie llega al final de una imagen mas larga que el sonido y no hay `ended`.
                let alone = self.audio.as_ref().is_none_or(|a| a.finished);
                want_video = alone && self.open_streams > 0 && v.parked.back().is_none_or(|p| p.time < clock);
            }
        }
        if let Some(a) = &self.audio {
            want_audio = a.pcm.len() < 8192 && !a.drained;
        }
        if want_audio {
            let a = self.audio.as_mut().expect("hay audio");
            let start = a.pcm.len();
            let mut raw = Vec::new();
            match a.dec.pull(&mut raw).map_err(decode_error)? {
                Some(c) => {
                    let ch = a.dec.channels() as usize;
                    let rate = a.dec.sample_rate();
                    to_stereo(&raw, ch, &mut a.pcm);
                    align(a, start, c.time, rate, self.from);
                    return Ok(true);
                }
                None => {
                    if let Some(p) = a.parked.front() {
                        if a.dec.push(p).map_err(decode_error)? {
                            self.o.control.bytes_decoded(false, p.size());
                            a.parked_bytes -= a.parked.pop_front().map_or(0, |p| p.size());
                            return Ok(true);
                        }
                        // Lleno y sin salida: el video aun puede avanzar, pero no se lee mas.
                        self.decoder_full = true;
                    } else if a.finished {
                        if !std::mem::replace(&mut a.draining, true) {
                            a.dec.drain();
                            return Ok(true);
                        }
                        a.drained = true;
                        if !a.started {
                            // Nada que sonar desde aqui: un tramo vacio para que el reloj siga.
                            a.ring.begin(a.dec.sample_rate(), self.from);
                            a.started = true;
                        }
                        return Ok(true);
                    }
                }
            }
        }
        // El sonido necesita leer mas y puede sin aparcar demasiado video por delante.
        let audio_hungry = want_audio && self.audio.as_ref().is_some_and(|a| a.parked.is_empty() && !a.finished) && self.room_ahead();
        // La GPU aun no admite o no contesta: solo se sigue con el sonido.
        let mut video_waits = false;
        if want_video && (self.visible || self.preview) {
            let clock = self.o.control.clock();
            let v = self.video.as_mut().expect("hay video");
            // Muy por detras del reloj: se salta al ultimo fotograma clave que ya paso.
            if v.ready.is_empty()
                && v.parked.front().is_some_and(|p| p.time < clock - LATE)
                && let Some(k) = v.parked.iter().rposition(|p| p.keyframe && p.time <= clock).filter(|k| *k > 0)
            {
                v.parked_bytes -= v.parked.drain(..k).map(|p| p.size()).sum::<usize>();
                if let Some(n) = &mut v.switch {
                    *n = n.saturating_sub(k);
                }
                v.dec.skip();
            }
            let held = !v.dec.is_gpu() && v.switch.is_none() && back_to_gpu(v, &self.demux, &self.o);
            v.dec.set_patient(!audio_hungry);
            let t = Instant::now();
            let pulled = v.dec.pull();
            self.o.control.add(6, t.elapsed().as_micros() as u32);
            let pulled = match pulled {
                Err(e) if v.dec.is_gpu() => return self.fall_back(e),
                r => r.map_err(decode_error)?,
            };
            match pulled {
                Pulled::Frame(mut f) => {
                    f.par = v.par;
                    self.o.control.count(3);
                    self.o.control.frame_decoded();
                    // Anterior al punto de salto: solo servia de referencia.
                    if f.time + f.duration.max(1) > self.from.max(v.floor) {
                        v.before = None;
                        v.ready.push_back(f);
                    } else {
                        v.before = Some(f);
                    }
                    return Ok(true);
                }
                Pulled::Waiting => video_waits = true,
                Pulled::Input => {
                    if v.switch == Some(0) {
                        // Ya entro todo lo de la configuracion anterior: primero sale lo que el
                        // decodificador retiene y luego se cambia. Los fotogramas de la GPU viven en
                        // su flujo: se cambia cuando ya se han mostrado (mientras, el audio sigue).
                        if !std::mem::replace(&mut v.draining, true) {
                            v.dec.drain();
                            return Ok(true);
                        }
                        if !v.dec.is_gpu() || v.ready.is_empty() {
                            reopen(v, &self.demux, &self.o)?;
                            return Ok(true);
                        }
                    } else if held {
                        video_waits = true;
                    } else if let Some(p) = v.parked.front() {
                        let t = Instant::now();
                        let pushed = v.dec.push(p, v.ready.len());
                        self.o.control.add(5, t.elapsed().as_micros() as u32);
                        let pushed = match pushed {
                            Err(e) if v.dec.is_gpu() => return self.fall_back(e),
                            r => r.map_err(decode_error)?,
                        };
                        if pushed {
                            self.o.control.bytes_decoded(true, p.size());
                            v.parked_bytes -= v.parked.pop_front().map_or(0, |p| p.size());
                            if let Some(n) = &mut v.switch {
                                *n = n.saturating_sub(1);
                            }
                            return Ok(true);
                        }
                        video_waits = true;
                    } else if v.finished {
                        if !std::mem::replace(&mut v.draining, true) {
                            v.dec.drain();
                            return Ok(true);
                        }
                        v.drained = true;
                        // El salto quedo detras del ultimo fotograma (con Media Source Extensions el
                        // navegador no sabe la duracion y salta al reloj final; o el audio es mas largo
                        // que la imagen): se ve ese ultimo, como en Chrome. Tambien al volver atras
                        // solo la imagen con el sonido ya mas alla de ella.
                        if v.ready.is_empty() {
                            v.ready.extend(v.before.take());
                        }
                        return Ok(true);
                    }
                }
            }
        }
        if video_waits {
            self.decoder_full = true;
            // El sonido no espera a la imagen: se sigue leyendo lo suyo.
            return if audio_hungry && self.open_streams > 0 { self.read_packet(true, false) } else { Ok(false) };
        }
        if (want_audio || want_video) && self.open_streams > 0 && !self.decoder_full {
            return self.read_packet(want_audio, want_video);
        }
        Ok(false)
    }

    /// Si se puede leer un archivo para el sonido sin video que lo reciba: hasta la mitad de lo
    /// que se admite aparcado (con Media Source Extensions el video no se lee).
    fn room_ahead(&self) -> bool {
        matches!(self.demux, Source::Mse(_)) || self.video.as_ref().is_none_or(|v| v.parked_bytes < MAX_PARKED / 2)
    }

    /// Lee una muestra comprimida y la aparca en su flujo. Puede esperar a la red (o, con Media
    /// Source Extensions, a que la pagina anada datos del flujo que hace falta). `false` si no
    /// habia nada que leer (un cambio de configuracion pendiente sin audio que pedir).
    fn read_packet(&mut self, want_audio: bool, want_video: bool) -> Result<bool, Failure> {
        self.o.control.count(2);
        let next = match &self.demux {
            Source::File(d) => {
                let t = Instant::now();
                let r = d.read();
                self.o.control.add(4, t.elapsed().as_micros() as u32);
                r.map_err(decode_error)?
            }
            Source::Mse(store) => {
                let audio = self.audio.as_ref().filter(|a| want_audio && !a.finished).map(|a| a.stream);
                let video = self.video.as_ref().filter(|v| want_video && !v.finished && v.switch.is_none()).map(|v| v.stream);
                if let Some(v) = self.video.as_mut().filter(|v| Some(v.stream) == video)
                    && store.catch_up(v.stream, v.end)
                {
                    v.floor = v.end;
                }
                if audio.is_none() && video.is_none() {
                    return Ok(false);
                }
                // Primero sin esperar a ninguno: el sonido agotado no puede retener la imagen que si
                // esta (con `WAIT` por fotograma, un decodificador que pide varios antes de dar el
                // primero tardaba lo que dura el tramo).
                let mut got = Demuxed::Gap;
                for s in [audio, video].into_iter().flatten() {
                    got = store.try_read(s).map_err(decode_error)?;
                    if !matches!(got, Demuxed::Gap) {
                        break;
                    }
                    if let Some(a) = self.audio.as_mut().filter(|a| a.stream == s) {
                        a.no_data = true;
                    }
                    if let Some(v) = self.video.as_mut().filter(|v| v.stream == s) {
                        v.no_data = true;
                    }
                }
                if let (Demuxed::Gap, Some(s)) = (&got, video.or(audio)) {
                    // Con imagen por presentar no se espera aqui: se retrasarian sus fotogramas.
                    if self.o.control.running() && self.video.as_ref().is_some_and(|v| !v.ready.is_empty()) {
                        return Ok(false);
                    }
                    got = store.read(s).map_err(decode_error)?;
                }
                got
            }
        };
        match next {
            Demuxed::Packet(p) => {
                let (q, bytes) = match (&mut self.video, &mut self.audio) {
                    (Some(v), _) if v.stream == p.stream => {
                        v.no_data = false;
                        (&mut v.parked, &mut v.parked_bytes)
                    }
                    (_, Some(a)) if a.stream == p.stream => {
                        a.no_data = false;
                        // Releido tras volver atras solo la imagen: ya se oyo o esta en cola.
                        if p.time.saturating_add(p.duration() / 2) < a.resume {
                            return Ok(true);
                        }
                        a.read_to = a.read_to.max(p.time.saturating_add(p.duration()));
                        (&mut a.parked, &mut a.parked_bytes)
                    }
                    _ => return Ok(true),
                };
                *bytes += p.size();
                q.push_back(p);
                if *bytes > MAX_PARKED {
                    return Err(decode_error(io::Error::other("flujos demasiado separados en el archivo")));
                }
            }
            Demuxed::StreamEnd(i) => {
                // Uno que ya habia acabado puede repetirlo al volver atras solo la imagen.
                if let Some(v) = self.video.as_mut().filter(|v| v.stream == i && !v.finished) {
                    v.finished = true;
                    self.open_streams = self.open_streams.saturating_sub(1);
                }
                if let Some(a) = self.audio.as_mut().filter(|a| a.stream == i && !a.finished) {
                    a.finished = true;
                    self.open_streams = self.open_streams.saturating_sub(1);
                }
            }
            Demuxed::FormatChanged(i) => {
                if let Some(v) = self.video.as_mut().filter(|v| v.stream == i) {
                    // Lo aparcado aun es de la configuracion anterior: se cambia tras decodificarlo.
                    match &self.demux {
                        Source::Mse(_) => (v.switch, v.reconfigured) = (Some(v.parked.len()), true),
                        // El demultiplexador del sistema avisa cuando ya toca: por software.
                        Source::File(_) => {
                            forget_next_gpu(v, &self.o);
                            v.reconfigured = true;
                            v.par = self.demux.video_par(i);
                            v.dec = VDec::Local(self.demux.video_decoder(i).map_err(decode_error)?);
                        }
                    }
                }
                if let Some(a) = self.audio.as_mut().filter(|a| a.stream == i) {
                    a.dec = self.demux.audio_decoder(i).map_err(decode_error)?;
                }
            }
            Demuxed::Gap => {}
        }
        Ok(true)
    }

    /// Si el reloj tiene que esperar al decodificador (ver [`Lag`]). Solo se le espera si puede
    /// avanzar con el reloj parado: si lo que le falta depende del reloj (sitio en la cola, que se
    /// hace al mostrar), de la pagina (datos por anadir) o del audio, la espera no acaba nunca,
    /// cada uno aguardando al otro.
    fn waits_for_decoder(&mut self, clock: i64) -> bool {
        let (hidden, settling) = (!self.visible, self.preview || self.seeking.is_some());
        let Some(v) = &mut self.video else { return false };
        // Sin verse, o con la GPU aun sin contestar para volver a ella: lo que se atrase lo
        // alcanza despues sin parar nada.
        if hidden || v.next_gpu.is_some() {
            v.lag = Lag::Catching;
            return false;
        }
        // Otra calidad en la GPU: se cambia cuando se ha mostrado lo que queda de la anterior. El
        // nuevo decodificador lo alcanza despues sin parar nada.
        if v.switch == Some(0) && v.dec.is_gpu() && !v.ready.is_empty() {
            v.lag = Lag::Catching;
            return false;
        }
        // Con la imagen de un salto aun por poner, la cola llena o nada mas que decodificar (el
        // final, o falta por anadir), no es el decodificador quien va detras.
        if settling || v.drained || v.ready.len() >= VIDEO_AHEAD || (v.parked.is_empty() && (v.finished || v.no_data)) {
            v.lag = Lag::Synced;
            return false;
        }
        let decoded = decoded_to(v.end, v.ready.iter().map(|f| (f.time, f.duration)));
        v.lag = v.lag.next(decoded, clock, v.ready.len() >= VIDEO_AHEAD - 1);
        v.lag == Lag::Waiting
    }

    /// Con Media Source Extensions, el video puede acabarse antes que el audio (la pagina aun no
    /// ha anadido mas): como en Chrome, el reloj se para al llegar al final de lo que hay de
    /// imagen, en vez de seguir solo con el sonido mas alla de `buffered`. Y en cualquier video,
    /// si el decodificador se queda atras.
    fn report_starving(&mut self) {
        let clock = self.o.control.clock();
        let slow = self.waits_for_decoder(clock);
        let starving = self.visible
            && !self.preview
            && self.seeking.is_none()
            && self
                .video
                .as_ref()
                .is_some_and(|v| v.no_data && !v.finished && v.switch.is_none() && v.ready.is_empty() && v.parked.is_empty() && clock >= v.end);
        let flags = self.o.control.media_flags();
        let want = if starving || slow { flags | MEDIA_STARVING } else { flags & !MEDIA_STARVING };
        if want != flags {
            self.o.control.set_media_flags(want);
        }
        // Lo de arriba llega cuando este bucle mira, y para entonces el reloj puede haber pasado del
        // final de la imagen (en un equipo cargado, decimas de segundo). El tope se publica en cuanto
        // la pagina anade, mucho antes de que el reloj llegue: el navegador no lo pasa.
        let limit = match &self.demux {
            Source::Mse(store) if self.visible && !self.preview && self.seeking.is_none() && self.video.as_ref().is_some_and(|v| !v.finished) => {
                store.video_limit(clock)
            }
            _ => None,
        };
        if self.o.control.video_limit() != limit {
            self.o.control.set_video_limit(limit);
        }
    }

    /// Cuenta al navegador lo que cambio.
    fn report(&mut self) {
        self.report_starving();
        let video_first = self.video.is_none() || !self.preview || self.video.as_ref().is_some_and(|v| v.drained && v.ready.is_empty());
        // Con audio ya en el anillo: quien reproduzca nada mas acabar el salto no se queda sin datos.
        let audio_first = self.audio.as_ref().is_none_or(|a| a.started && (a.ring.queued() > 0 || a.drained));
        if !(video_first && audio_first) {
            return;
        }
        let video_done = self.video.as_ref().is_none_or(|v| v.drained && v.ready.is_empty());
        let audio_done = self.audio.as_ref().is_none_or(|a| a.drained && a.pcm.is_empty());
        // Sin verse, el video no llega a drenarse: manda el fin de los flujos.
        let hidden_done = !self.visible && self.open_streams == 0;
        // Con Media Source Extensions puede no haber mas que un tramo corto: con todo lo anadido ya
        // listo se puede reproducir, como en Chrome.
        let filled = self
            .video
            .as_ref()
            .is_none_or(|v| v.drained || !self.visible || v.ready.len() >= VIDEO_AHEAD - 1 || (v.no_data && v.parked.is_empty() && !v.ready.is_empty()))
            && self.audio.as_ref().is_none_or(|a| {
                // Al menos una decima de segundo: con menos se pararia nada mas empezar.
                a.drained || a.ring.free() < a.ring.queued() || (a.no_data && a.parked.is_empty() && a.ring.queued() * 10 >= a.dec.sample_rate() as usize)
            });
        // Un salto acaba con el destino listo y lo siguiente decodificandose: Chrome da entonces
        // `HAVE_ENOUGH_DATA` ya en `seeked`, este todo lo que sigue decodificado o no.
        for m in readiness(self.o.player, &mut self.state, filled, &mut self.seeking, self.from) {
            self.send(m);
        }
        if audio_done && self.audio.is_some() {
            let flags = self.o.control.media_flags();
            if flags & MEDIA_AUDIO_DONE == 0 {
                self.o.control.set_media_flags(flags | MEDIA_AUDIO_DONE);
            }
        }
        if (video_done || hidden_done) && audio_done && !self.ended {
            let flags = self.o.control.media_flags();
            if flags & MEDIA_FINISHED == 0 {
                self.o.control.set_media_flags(flags | MEDIA_FINISHED);
            }
            let end = self.video.as_ref().map_or(0, |v| v.end.max(v.parked.back().map_or(0, |p| p.time.saturating_add(p.duration()))));
            let quiet = self.audio.as_ref().is_none_or(|a| a.ring.queued() == 0);
            if quiet && self.o.control.running() && self.o.control.clock() >= end {
                self.ended = true;
                self.send(FromMedia::Ended { player: self.o.player });
            }
        }
        let now = Instant::now();
        if self.last_ranges.as_ref().is_none_or(|(t, ..)| now.duration_since(*t) >= Duration::from_millis(250)) {
            let r = self.o.cache.ranges();
            // En pausa y sin nada en camino en dos miradas seguidas: la descarga esta suspendida.
            let quiet = !matches!(self.demux, Source::Mse(_)) && !self.o.control.running() && self.o.cache.quiet();
            let suspended = quiet && self.quiet;
            self.quiet = quiet;
            if self.last_ranges.as_ref().is_none_or(|(_, old, was)| *old != r || *was != suspended) {
                self.send(FromMedia::Buffered { player: self.o.player, ranges: r.clone(), suspended });
            }
            self.last_ranges = Some((now, r, suspended));
        }
    }
}

/// Coloca en el tiempo lo que se acaba de decodificar: al empezar un tramo recorta lo anterior
/// al destino o rellena el hueco con silencio, y abre el anillo.
fn align(a: &mut Audio, start: usize, time: i64, rate: u32, from: i64) {
    if a.started {
        return;
    }
    let frames = (a.pcm.len() - start) / 2;
    let per = |t: i64| (i128::from(t) * i128::from(rate) / i128::from(TICKS_PER_SECOND)) as usize;
    if time < from {
        let cut = per(from - time).min(frames);
        a.pcm.drain(start..start + cut * 2);
        if cut == frames {
            return;
        }
    } else if time > from {
        let silence = per((time - from).min(MAX_SILENCE));
        a.pcm.splice(start..start, std::iter::repeat_n(0.0, silence * 2));
    }
    a.ring.begin(rate, from);
    a.started = true;
}

/// Decodificador del flujo `index`: en el proceso de GPU si el navegador lo permite y es H.264,
/// y si no (o si falla al abrirlo) por software.
/// Lo que puede esperar un video HEVC a que el proceso de GPU este listo. En frio (primera
/// ejecucion de un binario, comprobacion de firmas de lo que el controlador inyecta) se han
/// visto mas de 10 s.
const HEVC_READY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(45);

fn hevc_unsupported() -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, "HEVC solo se decodifica por hardware")
}

/// Abre un decodificador HEVC con `open` hasta `deadline`. Un rechazo (`Unsupported`: el
/// navegador aun no tiene proceso de GPU con HEVC) espera con `wait` su aviso y lo reintenta;
/// cualquier otro error termina. No depende del orden de los avisos: si el aviso llego antes de
/// este intento (y se perdio), el intento ya sale bien.
fn open_hevc<R>(deadline: Instant, mut open: impl FnMut() -> io::Result<R>, mut wait: impl FnMut(Duration) -> bool) -> io::Result<R> {
    loop {
        match open() {
            Err(e) if e.kind() == io::ErrorKind::Unsupported => {}
            other => return other,
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() || !wait(left) {
            return Err(hevc_unsupported());
        }
    }
}

/// Abre en el proceso de GPU un video sin otra via (HEVC, VP9 por encima de lo que va por
/// software). Se intenta aunque el navegador no haya avisado (`ready` es de H.264: dice si alguna
/// ventana compone por GPU, y estos no lo necesitan). Quien decide es el navegador; si aun no hay
/// proceso de GPU que lo decodifique, lo rechaza y avisa cuando lo haya ([`open_hevc`]).
/// Esperar al proceso de GPU no es un decodificador atascado: como la red, no cuenta para el
/// vigilante.
#[allow(clippy::too_many_arguments)]
fn open_hardware_only(
    player: u32,
    chan: &Arc<Channel>,
    shared: &Arc<remote::Shared>,
    codec: u8,
    width: u32,
    height: u32,
    config: &[u8],
    control: &Control<Arc<Shm>>,
) -> io::Result<Remote> {
    let open = || {
        control.set_blocked(true);
        let r = Remote::open(player, chan.clone(), shared.clone(), codec, width, height, config.to_vec());
        control.set_blocked(false);
        r
    };
    open_hevc(Instant::now() + HEVC_READY_TIMEOUT, open, |left| wait_gpu(shared, control, left))
}

/// Decodificador del flujo `index`. H.264: en el proceso de GPU si el navegador lo permite
/// (`ready`) y si no (o si falla al abrirlo) por software. HEVC y el VP9 grande: solo en el
/// proceso de GPU (nunca por software), ver [`open_hardware_only`]; si el proceso de GPU esta
/// arrancando, el navegador contesta cuando acaba (que si o que no).
fn open_video(
    demux: &Source,
    index: u32,
    player: u32,
    chan: &Arc<Channel>,
    gpu: Option<&Arc<remote::Shared>>,
    ready: bool,
    control: &Control<Arc<Shm>>,
) -> io::Result<VDec> {
    match (gpu, demux.gpu_config(index)) {
        (shared, Some((VIDEO_CODEC_HEVC, w, h, config))) => {
            let shared = shared.ok_or_else(hevc_unsupported)?;
            open_hardware_only(player, chan, shared, VIDEO_CODEC_HEVC, w, h, &config, control).map(VDec::Gpu)
        }
        // VP9 mayor de lo que se decodifica por software: como HEVC, solo en la GPU.
        (Some(shared), Some((VIDEO_CODEC_VP9, w, h, config))) if !sillar_media::vp9::software_ok(w, h) => {
            open_hardware_only(player, chan, shared, VIDEO_CODEC_VP9, w, h, &config, control).map(VDec::Gpu)
        }
        (Some(shared), Some((codec, w, h, config))) if ready => {
            control.set_blocked(true);
            let r = Remote::open(player, chan.clone(), shared.clone(), codec, w, h, config);
            control.set_blocked(false);
            match r {
                Ok(r) => Ok(VDec::Gpu(r)),
                Err(_) => demux.local_video(index),
            }
        }
        _ => demux.local_video(index),
    }
}

/// Espera como mucho `left` a que el navegador permita el proceso de GPU.
fn wait_gpu(shared: &remote::Shared, control: &Control<Arc<Shm>>, left: Duration) -> bool {
    control.set_blocked(true);
    let ok = shared.wait_ready(left);
    control.set_blocked(false);
    ok
}

/// Cambio de configuracion: un decodificador nuevo con la de las muestras que siguen, en la GPU si
/// el anterior estaba alli (se cierra antes su flujo, que es el mismo) y si no por software.
fn reopen(v: &mut Video, demux: &Source, o: &Shared) -> Result<(), Failure> {
    (v.switch, v.draining) = (None, false);
    v.par = demux.video_par(v.stream);
    forget_next_gpu(v, o);
    if let VDec::Gpu(r) = &mut v.dec {
        r.close();
        // Sus fotogramas se iban con su flujo.
        v.ready.clear();
        v.before = None;
        // Sin esperar la respuesta, que el sonido sigue: si no lo abre, `advance` pasa a software.
        if let Some(r) = begin_gpu(demux, v.stream, o) {
            v.dec = VDec::Gpu(r);
            return Ok(());
        }
    }
    v.dec = demux.local_video(v.stream).map_err(decode_error)?;
    Ok(())
}

/// Pide el decodificador en la GPU para la configuracion actual de `stream`, sin esperar.
fn begin_gpu(demux: &Source, stream: u32, o: &Shared) -> Option<Remote> {
    let (codec, w, h, config) = demux.gpu_config(stream)?;
    Remote::begin(o.player, o.chan.clone(), o.gpu.as_ref()?.clone(), codec, w, h, config).ok()
}

/// Vuelta a la GPU en un fotograma clave cuando el navegador avisa de que se puede (tambien tras
/// relanzar su proceso). Se pide sin esperar, que el sonido sigue: `true` mientras no contesta, y
/// ese fotograma clave espera (lo ya decodificado por software se sigue mostrando).
fn back_to_gpu(v: &mut Video, demux: &Source, o: &Shared) -> bool {
    let Some(shared) = &o.gpu else { return false };
    if !v.parked.front().is_some_and(|p| p.keyframe) {
        return false;
    }
    if v.next_gpu.is_none() && shared.take_ready() {
        v.next_gpu = begin_gpu(demux, v.stream, o);
    }
    let Some(r) = &mut v.next_gpu else { return false };
    match r.poll_open() {
        Ok(false) => return true,
        Ok(true) => {
            if let Some(r) = v.next_gpu.take() {
                v.dec = VDec::Gpu(r);
            }
        }
        // Se perdio antes de contestar: se sigue por software.
        Err(_) => v.next_gpu = None,
    }
    false
}

/// Lo pedido para volver a la GPU ya no sirve (otra configuracion): se pedira con la nueva.
fn forget_next_gpu(v: &mut Video, o: &Shared) {
    if v.next_gpu.take().is_some()
        && let Some(shared) = &o.gpu
    {
        shared.ready();
    }
}

/// Como va el decodificador respecto al reloj. Atrasado, primero se tiran fotogramas para
/// alcanzarlo; si ni asi (mas de [`LATE`]), tambien al empezar y tras un salto, el reloj y el
/// sonido lo esperan hasta que vuelve a tener preparados los siguientes. Al volver a verse o al
/// cambiar de decodificador a mitad, primero lo alcanza sin parar nada.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lag {
    Catching,
    Synced,
    Waiting,
}

impl Lag {
    /// `decoded`: hasta donde hay imagen decodificada; `ready`: preparados los siguientes.
    fn next(self, decoded: i64, clock: i64, ready: bool) -> Lag {
        match self {
            Lag::Waiting if ready && decoded >= clock => Lag::Synced,
            Lag::Waiting => Lag::Waiting,
            _ if decoded >= clock => Lag::Synced,
            Lag::Synced if clock - decoded > LATE => Lag::Waiting,
            lag => lag,
        }
    }
}

/// Hasta donde hay imagen: el fotograma preparado mas adelantado (tiempo y duracion), que no es
/// por fuerza el ultimo en llegar, o `end`, el final de lo ya publicado.
fn decoded_to(end: i64, ready: impl Iterator<Item = (i64, i64)>) -> i64 {
    ready.fold(end, |to, (time, duration)| to.max(time.saturating_add(duration)))
}

/// Alcanzando al reloj tras un paron (la GPU ocupada), como en Chrome lo muy atrasado no se
/// muestra y cuenta como perdido. Uno de cada [`MAX_LATE_RUN`] si se muestra, o un decodificador
/// mas lento que el video dejaria la imagen quieta; y el final, siempre.
fn too_late(v: &mut Video, preview: bool, f: &Ready, clock: i64) -> bool {
    let late = !preview && f.time.saturating_add(f.duration) < clock - LATE && !(v.finished && v.parked.is_empty()) && v.late_run < MAX_LATE_RUN;
    v.late_run = if late { v.late_run + 1 } else { 0 };
    late
}

/// Saca de `ready` lo que ya toca segun `clock` y devuelve el que se muestra (con `preview`, al
/// menos el primero: la imagen previa a reproducir); los que se saltaron por llegar tarde se suman
/// a los perdidos de `control`: de los que ya tocaban solo se ve el ultimo, y Chrome cuenta los
/// demas como perdidos. La imagen previa no cuenta. `skip` recibe cada uno que no se muestra.
/// Solo los de tamano `size`, el de la memoria compartida actual: tras un cambio de calidad, el
/// primero del tamano nuevo se queda delante hasta que llegue su memoria (se pide al verlo
/// primero). Publicarlo en la del tamano anterior lo recortaba. En la GPU no hay memoria que
/// recortar: `key` y `size` dan lo mismo para todos.
fn take_due<T, M: SharedBytes>(
    control: &Control<M>,
    ready: &mut VecDeque<T>,
    preview: bool,
    clock: i64,
    key: impl Fn(&T) -> (i64, (u32, u32)),
    size: (u32, u32),
    mut skip: impl FnMut(T),
) -> Option<T> {
    let mut due = None;
    if preview && ready.front().is_some_and(|f| key(f).1 == size) {
        due = ready.pop_front();
    }
    let mut popped = 0u32;
    while ready.front().is_some_and(|f| key(f).0 <= clock && key(f).1 == size) {
        if let Some(old) = due.take() {
            skip(old);
        }
        due = ready.pop_front();
        popped += 1;
    }
    control.frames_dropped(popped.saturating_sub(1));
    due
}

/// Copia la zona visible a la memoria compartida como NV12.
fn publish(w: &mut FrameWriter<Shm>, control: &Control<Arc<Shm>>, f: &VideoFrame) {
    let fmt = f.format;
    let matrix = match fmt.matrix {
        ColorMatrix::Bt601 => 0,
        ColorMatrix::Bt709 => 1,
        ColorMatrix::Bt2020 => 2,
    };
    let (stride, ch) = (fmt.stride as usize, fmt.coded_height as usize);
    let (cx, cy) = (fmt.crop_x as usize & !1, fmt.crop_y as usize & !1);
    let width = fmt.width as usize;
    let pairs = width.div_ceil(2);
    let mut line = vec![0u8; pairs * 2];
    let _ = f.with_data(|d| {
        w.publish(control, f.time, matrix, fmt.full_range, |chroma, r, put| {
            if !chroma {
                let at = (cy + r) * stride + cx;
                if let Some(s) = d.get(at..at + width) {
                    put(s);
                }
                return;
            }
            let row = cy / 2 + r;
            let base = stride * ch;
            match fmt.layout {
                PixelLayout::Nv12 => {
                    let at = base + row * stride + cx;
                    if let Some(s) = d.get(at..at + pairs * 2) {
                        put(s);
                    }
                }
                PixelLayout::I420 | PixelLayout::Yv12 => {
                    let half = stride / 2;
                    let plane = half * (ch / 2);
                    let (a, b) = (base + row * half + cx / 2, base + plane + row * half + cx / 2);
                    if let (Some(a), Some(b)) = (d.get(a..a + pairs), d.get(b..b + pairs)) {
                        let (u, v) = if fmt.layout == PixelLayout::I420 { (a, b) } else { (b, a) };
                        sillar_media::yuv::interleave(u, v, &mut line);
                        put(&line);
                    }
                }
            }
        });
    });
}

/// Lo que se cuenta al navegador cuando hay datos para seguir, en orden: el estado si sube y,
/// despues, el fin del salto en curso (`seeked` llega con los datos ya contados). Un salto acaba
/// con `HAVE_ENOUGH_DATA` aunque no este todo decodificado, como en Chrome.
fn readiness(player: u32, state: &mut u8, filled: bool, seeking: &mut Option<u32>, from: i64) -> Vec<FromMedia> {
    let mut out = Vec::new();
    let now = if filled || seeking.is_some() { 4 } else { 2 };
    if now > *state {
        *state = now;
        out.push(FromMedia::Ready { player, state: now });
    }
    if let Some(seq) = seeking.take() {
        out.push(FromMedia::Seeked { player, seq, ticks: from });
    }
    out
}

#[cfg(test)]
#[path = "player_tests.rs"]
mod tests;
