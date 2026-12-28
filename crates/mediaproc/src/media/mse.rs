//! Pistas de un reproductor de Media Source Extensions dentro del proceso de medios.
//!
//! El renderer ya demultiplexo lo que la pagina anadio y decidio que se queda (marcas de tiempo,
//! ventanas de anadido, sustituciones, expulsion por cuota); aqui solo se guardan las muestras
//! en orden de decodificacion y se entregan al reproductor desde donde toque tras cada salto.
//! Lo que llega se valida igual: el navegador lo reenvia, pero viene de una pagina.

use super::opus::{ADec, SoftFlac, SoftMp3, SoftOpus, SoftVorbis};
use sillar_media::fmp4;
use sillar_protocol::{MseFrame, MseOp, MseTrack};
use sillar_sys::ipc::{SharedAccess, SharedHandle, SharedMemory};
#[cfg(not(target_os = "linux"))]
use sillar_sys::media::AudioDecoder;
use sillar_sys::media::{Demuxed, Packet, StreamKind, VideoDecoder};
use std::collections::HashMap;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Bytes de muestras guardados como mucho (la pagina tiene su cuota; esto es el tope duro).
const MAX_BYTES: usize = 512 << 20;
/// Bytes recibidos que aun no forman muestra.
const MAX_PENDING: usize = 64 << 20;
/// Muestras por pista.
const MAX_FRAMES: usize = 1 << 20;
/// Hueco que la imagen cruza sin parar el reloj ([`Store::video_limit`]).
const SNAP: i64 = 5_000_000;
/// Como Chrome: datos que empiezan a menos de un segundo del principio valen como principio.
const START_FUDGE: i64 = 10_000_000;
/// Espera por datos antes de devolver el control al reproductor.
const WAIT: Duration = Duration::from_millis(50);
/// Configuraciones guardadas por pista: la actual, la del decodificador y las que aun usa alguna
/// muestra (una por cada cambio de calidad que siga en el bufer).
const MAX_CONFIGS: usize = 32;
/// Opus tras un salto: se decodifica desde 80 ms antes (el `SeekPreRoll` de WebM que pone todo
/// codificador, RFC 7845) para que el decodificador converja; el reproductor descarta lo
/// anterior al punto pedido. Chrome hace lo mismo.
const OPUS_PREROLL: i64 = 800_000;

struct Stored {
    pts: i64,
    dts: i64,
    duration: i64,
    key: bool,
    /// Lo que sobra al final de la muestra decodificada (100 ns).
    discard: i64,
    /// Configuracion con la que se anadio (segmento de inicializacion vigente entonces).
    config: u32,
    data: Piece,
}

/// Los bytes de una muestra: un trozo de lo recibido, sin copiar.
struct Piece {
    chunk: Arc<Vec<u8>>,
    at: u32,
    len: u32,
}

impl std::ops::Deref for Piece {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.chunk[self.at as usize..][..self.len as usize]
    }
}

/// Si de un trozo recibido queda en uso menos de 7/8, junta en otro las muestras que quedan, para
/// que el viejo se suelte.
fn compact(frames: &mut [Stored]) {
    let key = |f: &Stored| Arc::as_ptr(&f.data.chunk) as usize;
    let mut live = HashMap::<usize, usize>::new();
    for f in frames.iter() {
        *live.entry(key(f)).or_default() += f.data.len();
    }
    let mut new = HashMap::<usize, Vec<u8>>::new();
    let mut moved = Vec::new();
    for (i, f) in frames.iter().enumerate() {
        let used = live.get(&key(f)).copied().unwrap_or(0);
        if used >= f.data.chunk.len() - f.data.chunk.len() / 8 {
            continue;
        }
        let into = new.entry(key(f)).or_insert_with(|| Vec::with_capacity(used));
        moved.push((i, key(f), into.len() as u32));
        into.extend_from_slice(&f.data);
    }
    let new: HashMap<usize, Arc<Vec<u8>>> = new.into_iter().map(|(k, v)| (k, Arc::new(v))).collect();
    for (i, k, at) in moved {
        if let (Some(f), Some(chunk)) = (frames.get_mut(i), new.get(&k)) {
            (f.data.chunk, f.data.at) = (chunk.clone(), at);
        }
    }
}

/// Una orden con sus bytes en memoria compartida, como una `Data` propia: se copian una vez (quien la
/// creo puede seguir escribiendo en ella) y la seccion se suelta.
pub(super) fn unshare(op: MseOp) -> Result<MseOp, &'static str> {
    let MseOp::Shared { track, section, len } = op else { return Ok(op) };
    let len = len as usize;
    let memory = SharedMemory::open_received(SharedHandle(section), len, SharedAccess::ReadOnly).map_err(|_| "seccion de datos invalida")?;
    let mut data = vec![0; len];
    memory.read(0, &mut data).map_err(|_| "seccion de datos invalida")?;
    Ok(MseOp::Data { track, data: sillar_protocol::Bytes(data) })
}

/// Lo que dice un segmento de inicializacion de una pista.
struct Config {
    serial: u32,
    cfg: MseTrack,
    /// Longitud de las NAL y conjuntos de parametros: SPS/PPS (H.264) o VPS/SPS/PPS (HEVC).
    avc: Option<(usize, Vec<Vec<u8>>)>,
}

/// Hasta donde se ha entregado una pista, para saber si lo siguiente deja un hueco.
#[derive(Clone, Copy, Default)]
enum Reach {
    /// Nada aun: se reproduce desde el principio.
    #[default]
    Start,
    /// Tras un salto resuelto: vale la muestra elegida.
    Any,
    /// Fin de presentacion de lo entregado.
    To(i64),
}

struct Track {
    id: u32,
    video: bool,
    /// Configuraciones que aun hacen falta, de la mas antigua a la mas nueva.
    configs: Vec<Config>,
    /// La de las muestras que se anaden ahora.
    current: u32,
    /// La del decodificador del reproductor: la de las ultimas muestras entregadas.
    given: u32,
    /// En orden de decodificacion.
    frames: Vec<Stored>,
    /// Siguiente muestra que se entrega.
    next: usize,
    pending: Vec<u8>,
    /// Salto pendiente de resolver cuando haya datos.
    seek: Option<i64>,
    /// Tras un salto ya resuelto: hasta este instante no se entregan las muestras H.264 que no son
    /// de referencia (el reproductor las decodificaria solo para tirarlas). Con las muestras ya
    /// entregadas desde el salto.
    skip: Option<(i64, u32)>,
    end_sent: bool,
    reach: Reach,
    /// La muestra mas larga anadida.
    longest: i64,
}

impl Track {
    /// Como Chrome al saltar: hasta dos muestras entre dos no es un hueco.
    fn fudge(&self) -> i64 {
        (2 * self.longest).clamp(100_000, 2 * START_FUDGE)
    }

    /// Si entregar `f` pasaria por encima de un hueco en el que hay que esperar: al principio,
    /// datos que empiezan lejos; reproduciendo, solo el sonido (la imagen cruza, como en Chrome).
    fn gap_before(&self, f: &Stored) -> bool {
        match self.reach {
            Reach::Start => f.pts >= START_FUDGE,
            Reach::Any => false,
            Reach::To(end) => !self.video && f.pts > end.saturating_add(self.fudge()),
        }
    }

    /// Si desde la muestra `i` los datos llegan seguidos hasta `at`. Un hueco solo puede empezar
    /// delante de una muestra clave (quitar se lleva lo que dependia, y tras el se anade desde una).
    fn reaches(&self, i: usize, at: i64) -> bool {
        let mut end = self.frames[i].pts;
        for f in &self.frames[i..] {
            if f.key && f.pts > end.saturating_add(self.fudge()) {
                return false;
            }
            end = end.max(f.pts.saturating_add(f.duration.max(0)));
            if end >= at {
                return true;
            }
        }
        false
    }

    fn config(&self, serial: u32) -> Option<&Config> {
        self.configs.iter().find(|c| c.serial == serial)
    }

    /// Configuracion del decodificador.
    fn given(&self) -> Option<&Config> {
        self.config(self.given)
    }

    /// Longitud de las NAL de una muestra H.264 (`None` con HEVC, cuyas NAL son otras).
    fn nal_length(&self, f: &Stored) -> Option<usize> {
        self.config(f.config).filter(|c| c.cfg.codec != sillar_protocol::MSE_CODEC_HEVC)?.avc.as_ref().map(|a| a.0)
    }
}

#[derive(Default)]
struct State {
    tracks: Vec<Track>,
    ended: bool,
    closed: bool,
    bytes: usize,
    /// Tramos seguidos de imagen ([`video_runs`]); `None` si cambio algo desde que se calcularon.
    runs: Option<Vec<(i64, i64)>>,
}

/// Lo que la pagina anadio, compartido entre el hilo del canal y el del reproductor.
#[derive(Default)]
pub struct Store {
    st: Mutex<State>,
    cv: Condvar,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn invalid(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

/// Frecuencia y canales de un AudioSpecificConfig (los de la caja `mp4a` suelen mentir con
/// HE-AAC).
fn aac_format(asc: &[u8]) -> Option<(u32, u32)> {
    const RATES: [u32; 13] = [96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350];
    let bits = (u32::from(*asc.first()?) << 8) | u32::from(*asc.get(1)?);
    let index = ((bits >> 7) & 0xF) as usize;
    let channels = (bits >> 3) & 0xF;
    Some((*RATES.get(index)?, channels)).filter(|f| f.1 > 0)
}

impl Store {
    pub fn close(&self) {
        lock(&self.st).closed = true;
        self.cv.notify_all();
    }

    /// Aplica lo que manda la pagina. Un error deja el reproductor en error de decodificacion.
    pub fn apply(&self, op: MseOp) -> Result<(), &'static str> {
        let mut g = lock(&self.st);
        let st = &mut *g;
        st.runs = None;
        match op {
            MseOp::Tracks { tracks } => {
                for t in tracks {
                    if t.codec == sillar_protocol::MSE_CODEC_VP9
                        && (t.a == 0 || t.b == 0 || t.a > sillar_media::vp9::MAX_SIDE || t.b > sillar_media::vp9::MAX_SIDE)
                    {
                        return Err("tamano de VP9 invalido");
                    }
                    // El de la cabecera de VP8 son 14 bits.
                    if t.codec == sillar_protocol::MSE_CODEC_VP8 && (t.a == 0 || t.b == 0 || t.a >= 1 << 14 || t.b >= 1 << 14) {
                        return Err("tamano de VP8 invalido");
                    }
                    let avc = match (t.video, t.codec) {
                        (true, sillar_protocol::MSE_CODEC_H264) => Some(fmp4::avc_parameter_sets(&t.config.0).ok_or("avcC invalido")?),
                        (true, sillar_protocol::MSE_CODEC_HEVC) => Some(fmp4::hevc_parameter_sets(&t.config.0).ok_or("hvcC invalido")?),
                        (false, sillar_protocol::MSE_CODEC_HEVC) => return Err("audio HEVC"),
                        _ => None,
                    };
                    match st.tracks.iter_mut().find(|x| x.id == t.id) {
                        Some(x) if x.video != t.video => return Err("una pista cambio de clase"),
                        Some(x) => {
                            if x.config(x.current).is_none_or(|c| c.cfg != t) {
                                // Las muestras ya anadidas conservan la suya: el decodificador cambia
                                // justo antes de la primera muestra con esta.
                                let serial = x.current.wrapping_add(1);
                                x.configs.push(Config { serial, cfg: t, avc });
                                x.current = serial;
                                prune_configs(x);
                                if x.configs.len() > MAX_CONFIGS {
                                    return Err("demasiadas configuraciones");
                                }
                            }
                        }
                        None => {
                            if st.tracks.len() >= sillar_protocol::MAX_MSE_TRACKS {
                                return Err("demasiadas pistas");
                            }
                            let (id, video) = (t.id, t.video);
                            st.tracks.push(Track {
                                id,
                                video,
                                configs: vec![Config { serial: 0, cfg: t, avc }],
                                current: 0,
                                given: 0,
                                frames: Vec::new(),
                                next: 0,
                                pending: Vec::new(),
                                seek: None,
                                skip: None,
                                end_sent: false,
                                reach: Reach::Start,
                                longest: 0,
                            })
                        }
                    }
                }
            }
            MseOp::Data { track, data } => {
                let t = st.tracks.iter_mut().find(|x| x.id == track).ok_or("pista desconocida")?;
                if t.pending.len() + data.0.len() > MAX_PENDING {
                    return Err("demasiados datos sin muestra");
                }
                if t.pending.is_empty() {
                    t.pending = data.0;
                } else {
                    t.pending.extend_from_slice(&data.0);
                }
            }
            MseOp::Frames { track, frames } => {
                let t = st.tracks.iter_mut().find(|x| x.id == track).ok_or("pista desconocida")?;
                // Todo se comprueba antes de tocar nada: un error no deja muestras sin contar.
                let total =
                    frames.iter().try_fold(0usize, |n, f| n.checked_add(f.size as usize)).filter(|&n| n <= t.pending.len()).ok_or("muestra sin datos")?;
                if frames.len() > MAX_FRAMES - t.frames.len() {
                    return Err("demasiadas muestras");
                }
                if total > MAX_BYTES - st.bytes {
                    return Err("demasiados datos guardados");
                }
                // Lo de estas muestras pasa a ser un trozo, que se reparten sin copiarlo. Lo que sobre se
                // aparta: ninguna muestra retiene bytes que no sean de muestras.
                let mut chunk = std::mem::take(&mut t.pending);
                if total < chunk.len() {
                    t.pending = chunk.split_off(total);
                }
                if chunk.capacity() > chunk.len() + chunk.len() / 8 {
                    chunk.shrink_to_fit();
                }
                let chunk = Arc::new(chunk);
                let mut at = 0;
                for MseFrame { pts, dts, duration, size, key, discard } in frames {
                    let data = Piece { chunk: chunk.clone(), at: at as u32, len: size };
                    at += size as usize;
                    let place = t.frames.partition_point(|f| f.dts <= dts);
                    if place < t.next && t.seek.is_none() {
                        t.next += 1;
                    }
                    t.longest = t.longest.max(duration.clamp(0, START_FUDGE));
                    t.frames.insert(place, Stored { pts, dts, duration, key: key || !t.video, discard, config: t.current, data });
                    t.end_sent = false;
                }
                st.bytes += total;
            }
            MseOp::Remove { track, start, end } => {
                let t = st.tracks.iter_mut().find(|x| x.id == track).ok_or("pista desconocida")?;
                // Como decidio el renderer (y Chrome): en orden de decodificacion, desde la primera
                // que se presenta desde `start` hasta el primer fotograma clave desde `end`.
                let mut gone = vec![false; t.frames.len()];
                if t.frames.iter().any(|f| f.pts >= start && f.pts < end)
                    && let Some(first) = t.frames.iter().position(|f| f.pts >= start)
                {
                    for (i, f) in t.frames.iter().enumerate().skip(first) {
                        if f.key && f.pts >= end {
                            break;
                        }
                        gone[i] = true;
                    }
                }
                let before = gone[..t.next.min(gone.len())].iter().filter(|g| **g).count();
                let mut i = 0;
                let mut freed = 0;
                t.frames.retain(|f| {
                    let keep = !gone[i];
                    i += 1;
                    if !keep {
                        freed += f.data.len();
                    }
                    keep
                });
                t.next -= before;
                if freed > 0 {
                    compact(&mut t.frames);
                }
                prune_configs(t);
                st.bytes -= freed.min(st.bytes);
            }
            // `unshare` la convierte antes en `Data`.
            MseOp::Shared { .. } => return Err("seccion sin leer"),
            MseOp::End { ended } => {
                st.ended = ended;
                for t in &mut st.tracks {
                    t.end_sent = false;
                }
            }
        }
        drop(g);
        self.cv.notify_all();
        Ok(())
    }

    /// Fin del tramo de imagen en el que esta `at` mientras la pagina aun pueda anadir mas: el
    /// reloj no debe pasar de ahi ([`sillar_media::shared::Control::video_limit`]). `None` si ya no
    /// llegara nada, si no hay video o si `at` no cae en ningun tramo.
    pub fn video_limit(&self, at: i64) -> Option<i64> {
        let mut g = lock(&self.st);
        let State { tracks, ended, closed, runs, .. } = &mut *g;
        if *ended || *closed {
            return None;
        }
        let t = tracks.iter().find(|t| t.video)?;
        runs.get_or_insert_with(|| video_runs(t)).iter().find(|r| r.0 <= at + SNAP && at <= r.1).map(|r| r.1)
    }

    /// Espera a conocer las pistas (llegan justo detras de la apertura). `false` si se cerro.
    pub fn wait_tracks(&self) -> bool {
        let mut g = lock(&self.st);
        for _ in 0..200 {
            if g.closed {
                return false;
            }
            if !g.tracks.is_empty() {
                return true;
            }
            g = self.cv.wait_timeout(g, WAIT).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
        }
        false
    }

    /// Flujos: numero y clase.
    pub fn streams(&self) -> Vec<(u32, StreamKind)> {
        lock(&self.st).tracks.iter().map(|t| (t.id, if t.video { StreamKind::Video } else { StreamKind::Audio })).collect()
    }

    /// Decodificador por software: solo H.264 (HEVC solo en el proceso de GPU). Con baja latencia:
    /// lo que la pagina ha anadido sale entero sin esperar a mas entrada, y el reloj llega al final
    /// de la imagen como en Chrome (tambien en directo).
    pub fn video_decoder(&self, id: u32) -> io::Result<VideoDecoder> {
        match self.video_config(id).ok_or_else(|| invalid("pista de video sin configuracion"))? {
            (false, w, h, header) => VideoDecoder::h264(w, h, &header, true),
            (true, ..) => Err(io::Error::new(io::ErrorKind::Unsupported, "HEVC solo se decodifica por hardware")),
        }
    }

    /// Si es HEVC, tamano y conjuntos de parametros con codigos de inicio de una pista de video:
    /// los de las muestras que se entregan ahora (tras cada [`Demuxed::FormatChanged`], los de
    /// las siguientes).
    pub fn video_config(&self, id: u32) -> Option<(bool, u32, u32, Vec<u8>)> {
        let g = lock(&self.st);
        let c = g.tracks.iter().find(|t| t.id == id && t.video)?.given()?;
        if !matches!(c.cfg.codec, sillar_protocol::MSE_CODEC_H264 | sillar_protocol::MSE_CODEC_HEVC) {
            return None;
        }
        let mut header = Vec::new();
        if let Some((_, sets)) = &c.avc {
            fmp4::avc_to_annexb(&[], 4, c.cfg.codec == sillar_protocol::MSE_CODEC_HEVC, sets, &mut header)?;
        }
        Some((c.cfg.codec == sillar_protocol::MSE_CODEC_HEVC, c.cfg.a, c.cfg.b, header))
    }

    /// Proporcion de los pixeles de una pista de video (la configuracion de las muestras que se
    /// entregan ahora).
    pub fn video_par(&self, id: u32) -> Option<(u32, u32)> {
        let g = lock(&self.st);
        let c = g.tracks.iter().find(|t| t.id == id && t.video)?.given()?;
        Some((c.cfg.par_h, c.cfg.par_v))
    }

    /// Tamano de una pista VP8 (la configuracion de las muestras que se entregan ahora); `None`
    /// si no es VP8.
    pub fn vp8_config(&self, id: u32) -> Option<(u32, u32)> {
        self.size_of(id, sillar_protocol::MSE_CODEC_VP8)
    }

    /// Como [`Self::vp8_config`], para VP9.
    pub fn vp9_config(&self, id: u32) -> Option<(u32, u32)> {
        self.size_of(id, sillar_protocol::MSE_CODEC_VP9)
    }

    fn size_of(&self, id: u32, codec: u8) -> Option<(u32, u32)> {
        let g = lock(&self.st);
        let c = g.tracks.iter().find(|t| t.id == id && t.video)?.given()?;
        (c.cfg.codec == codec).then_some((c.cfg.a, c.cfg.b))
    }

    /// AAC con el decodificador del sistema (en Linux, el propio); lo demas, con los propios.
    pub fn audio_decoder(&self, id: u32) -> io::Result<ADec> {
        let (codec, rate, channels, config) = {
            let g = lock(&self.st);
            let c = g.tracks.iter().find(|t| t.id == id && !t.video).and_then(Track::given).ok_or_else(|| invalid("pista de audio inexistente"))?;
            let (rate, channels) = aac_format(&c.cfg.config.0).unwrap_or((c.cfg.a, c.cfg.b));
            (c.cfg.codec, rate, channels, c.cfg.config.0.clone())
        };
        if codec == sillar_protocol::MSE_CODEC_OPUS {
            return SoftOpus::new(&config).map(|d| ADec::Opus(Box::new(d)));
        }
        if codec == sillar_protocol::MSE_CODEC_VORBIS {
            return SoftVorbis::new(&config).map(|d| ADec::Vorbis(Box::new(d)));
        }
        if codec == sillar_protocol::MSE_CODEC_MP3 {
            return SoftMp3::new(rate, channels).map(|d| ADec::Mp3(Box::new(d)));
        }
        if codec == sillar_protocol::MSE_CODEC_FLAC {
            return SoftFlac::new(&config).map(|d| ADec::Flac(Box::new(d)));
        }
        #[cfg(target_os = "linux")]
        {
            let _ = (rate, channels);
            crate::own::OwnAudio::aac(&config).map(|d| ADec::Own(Box::new(d)))
        }
        #[cfg(not(target_os = "linux"))]
        AudioDecoder::aac(rate, channels, &config).map(ADec::System)
    }

    /// Desde donde seguir tras saltar a `ticks`; se resuelve cuando haya datos alli.
    pub fn seek(&self, ticks: i64) {
        let mut g = lock(&self.st);
        for t in &mut g.tracks {
            t.seek = Some(ticks);
            t.skip = None;
            t.end_sent = false;
        }
    }

    /// Como [`Self::seek`], solo para la pista `id`.
    pub fn seek_track(&self, id: u32, ticks: i64) {
        let mut g = lock(&self.st);
        if let Some(t) = g.tracks.iter_mut().find(|t| t.id == id) {
            (t.seek, t.skip, t.end_sent) = (Some(ticks), None, false);
        }
    }

    /// Si lo siguiente de la imagen `id` acaba antes de `at` (lo que ya se ve): se sustituyo lo de
    /// detras (quitar y volver a anadir, como al cambiar de calidad). Se sigue entonces desde el
    /// ultimo fotograma clave que no pasa de `at`, sin decodificar lo anterior, y se dice que si.
    pub fn catch_up(&self, id: u32, at: i64) -> bool {
        let mut g = lock(&self.st);
        let Some(t) = g.tracks.iter_mut().find(|t| t.id == id && t.video && t.seek.is_none()) else { return false };
        let ahead = t.frames.get(t.next..).unwrap_or_default();
        // Con un fotograma de margen: unas duraciones que se solapen un poco no son esto.
        if ahead.first().is_none_or(|f| f.pts.saturating_add(f.duration.max(1).saturating_mul(2)) > at) {
            return false;
        }
        let key = ahead.iter().take_while(|f| f.dts <= at).enumerate().filter(|(_, f)| f.key && f.pts <= at).last();
        if let Some((i, _)) = key.filter(|k| k.0 > 0) {
            t.next += i;
            (t.skip, t.reach) = (Some((at, 0)), Reach::Any);
        }
        true
    }

    /// Siguiente muestra del flujo `id`, esperando un poco si aun no hay.
    ///
    /// No marca el reloj como bloqueado cuando no la hay: el reproductor pide por delante y puede
    /// tener aun fotogramas sin mostrar (en la GPU llegan despues), que con el reloj parado no
    /// tocarian nunca. El reloj para donde acaba la imagen ([`Self::video_limit`]) o al quedarse
    /// sin nada que mostrar; el sonido, al vaciarse su anillo.
    pub fn read(&self, id: u32) -> io::Result<Demuxed> {
        self.read_within(id, false)
    }

    /// Como [`Self::read`], sin esperar a que llegue lo que falta.
    pub fn try_read(&self, id: u32) -> io::Result<Demuxed> {
        self.read_within(id, true)
    }

    fn read_within(&self, id: u32, mut waited: bool) -> io::Result<Demuxed> {
        let mut g = lock(&self.st);
        loop {
            if g.closed {
                return Ok(Demuxed::Gap);
            }
            let ended = g.ended;
            let t = g.tracks.iter_mut().find(|t| t.id == id).ok_or_else(|| invalid("pista inexistente"))?;
            if let Some(next) = next(t, ended)? {
                return Ok(next);
            }
            if waited {
                return Ok(Demuxed::Gap);
            }
            waited = true;
            g = self.cv.wait_timeout(g, WAIT).map(|r| r.0).unwrap_or_else(|p| p.into_inner().0);
        }
    }
}

/// Tramos seguidos de una pista en orden de presentacion. Un hueco de menos de [`SNAP`] no corta
/// el tramo: el reproductor lo cruza entregando la muestra siguiente, como antes de haber tope.
fn video_runs(t: &Track) -> Vec<(i64, i64)> {
    let mut spans: Vec<(i64, i64)> = t.frames.iter().map(|f| (f.pts, f.pts.saturating_add(f.duration.max(0)))).collect();
    spans.sort_unstable();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (start, end) in spans {
        match out.last_mut() {
            Some(l) if start <= l.1.saturating_add(SNAP) => l.1 = l.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out
}

/// Lo siguiente de una pista, si ya lo hay: una muestra, el fin o un cambio de configuracion.
fn next(t: &mut Track, ended: bool) -> io::Result<Option<Demuxed>> {
    let id = t.id;
    if let Some(at) = t.seek
        && let Some(i) = resolve(t, at, ended)
    {
        t.next = preroll(t, i, at);
        t.seek = None;
        t.skip = t.video.then_some((at, 0));
        t.reach = Reach::Any;
    }
    if t.seek.is_some() {
        return Ok(None);
    }
    skip_disposable(t);
    if let Some(f) = t.frames.get(t.next) {
        if t.gap_before(f) {
            return Ok(None);
        }
        // Otra calidad (u otro codec): el reproductor vacia el decodificador que tiene y crea
        // otro con la configuracion de esta muestra antes de pedirla de nuevo.
        if f.config != t.given {
            t.given = f.config;
            return Ok(Some(Demuxed::FormatChanged(id)));
        }
        t.next += 1;
        if let Some((_, n)) = &mut t.skip {
            *n += 1;
        }
        let end = f.pts.saturating_add(f.duration.max(0));
        t.reach = Reach::To(match t.reach {
            Reach::To(before) => before.max(end),
            _ => end,
        });
        let config = t.config(f.config);
        // VP8 y VP9 dicen cuales son clave; el audio, todo.
        let vpx = config.is_some_and(|c| matches!(c.cfg.codec, sillar_protocol::MSE_CODEC_VP8 | sillar_protocol::MSE_CODEC_VP9));
        let packet = match config.and_then(|c| c.avc.as_ref()) {
            Some((length, sets)) => {
                let mut out = Vec::with_capacity(f.data.len() + 64);
                let prefix: &[Vec<u8>] = if f.key { sets } else { &[] };
                let hevc = config.is_some_and(|c| c.cfg.codec == sillar_protocol::MSE_CODEC_HEVC);
                fmp4::avc_to_annexb(&f.data, *length, hevc, prefix, &mut out).ok_or_else(|| invalid("NAL de H.264 mal formada"))?;
                Packet::new(id, &out, f.pts, f.duration, f.key)?
            }
            None => {
                let mut p = Packet::new(id, &f.data, f.pts, f.duration, f.key || !vpx)?;
                p.discard = f.discard;
                p
            }
        };
        return Ok(Some(Demuxed::Packet(packet)));
    }
    if ended && !t.end_sent {
        t.end_sent = true;
        return Ok(Some(Demuxed::StreamEnd(id)));
    }
    Ok(None)
}

/// Olvida las configuraciones que ya no usa nadie: ni las muestras guardadas, ni las que se
/// anaden ahora, ni el decodificador.
fn prune_configs(t: &mut Track) {
    let Track { configs, frames, current, given, .. } = t;
    configs.retain(|c| c.serial == *current || c.serial == *given || frames.iter().any(|f| f.config == c.serial));
}

/// Tras un salto, pasa de largo las muestras que no hace falta decodificar: H.264 que nadie usa
/// de referencia y que acaban antes del punto pedido. Nunca la primera tras el salto (el
/// decodificador necesita algo que sacar) ni nada que no se pueda analizar.
fn skip_disposable(t: &mut Track) {
    let Some((at, given)) = t.skip else { return };
    while let Some(f) = t.frames.get(t.next) {
        // En orden de decodificacion: desde aqui todo se muestra en el punto pedido o despues.
        if f.dts > at {
            t.skip = None;
            return;
        }
        if given == 0 || f.key || f.pts + f.duration.max(1) > at || !t.nal_length(f).is_some_and(|l| disposable_h264(&f.data, l)) {
            return;
        }
        t.next += 1;
    }
}

/// Muestra H.264 (NAL con prefijo de `length` bytes) cuyos cortes no son de referencia
/// (`nal_ref_idc` cero en todos): ningun otro fotograma la necesita para decodificarse. `false`
/// si no hay cortes o algo no se entiende.
fn disposable_h264(data: &[u8], length: usize) -> bool {
    if !(1..=4).contains(&length) {
        return false;
    }
    let mut at = 0usize;
    let mut slices = 0;
    while at < data.len() {
        let Some(head) = data.get(at..at + length) else { return false };
        let n = head.iter().fold(0usize, |a, b| (a << 8) | usize::from(*b));
        at += length;
        let Some(&b) = data.get(at) else { return false };
        if n == 0 || at + n > data.len() {
            return false;
        }
        let (ref_idc, kind) = ((b >> 5) & 3, b & 0x1f);
        if (1..=5).contains(&kind) {
            if ref_idc != 0 || kind == 5 {
                return false;
            }
            slices += 1;
        }
        at += n;
    }
    slices > 0
}

/// Primera muestra que entregar tras resolver un salto a `at` en `i`: en Opus, Vorbis (cada paquete
/// se solapa con el anterior) y MP3 (que toma bits de las tramas anteriores), la que contiene el
/// punto 80 ms antes, sin pasar del principio de lo guardado ni de un cambio de configuracion.
/// Sin cruzar un hueco.
fn preroll(t: &Track, i: usize, at: i64) -> usize {
    let needs = [sillar_protocol::MSE_CODEC_OPUS, sillar_protocol::MSE_CODEC_MP3, sillar_protocol::MSE_CODEC_VORBIS];
    if !t.frames.get(i).and_then(|f| t.config(f.config)).is_some_and(|c| needs.contains(&c.cfg.codec)) {
        return i;
    }
    let mut j = i;
    while j > 0 {
        let (prev, cur) = (&t.frames[j - 1], &t.frames[j]);
        let end = prev.pts + prev.duration.max(0);
        if end <= at - OPUS_PREROLL || prev.config != cur.config || cur.pts > end.saturating_add(t.fudge()) {
            break;
        }
        j -= 1;
    }
    j
}

/// Muestra por la que empezar tras saltar a `at`: el ultimo fotograma clave que no pasa de `at`
/// si los datos llegan seguidos hasta alli; si no, una que empiece a menos de dos muestras, o la
/// primera si todo empieza en el primer segundo. `None`: aun no hay datos alli.
fn resolve(t: &Track, at: i64, ended: bool) -> Option<usize> {
    let keys = || t.frames.iter().enumerate().filter(|(_, f)| f.key);
    let past_the_end = ended && t.frames.iter().all(|f| f.pts <= at);
    let before = keys().filter(|(_, f)| f.pts <= at).max_by_key(|(_, f)| f.pts);
    if let Some((i, _)) = before
        && (past_the_end || t.reaches(i, at))
    {
        return Some(i);
    }
    let next = keys().filter(|(_, f)| f.pts > at).min_by_key(|(_, f)| f.pts);
    if let Some((i, f)) = next
        && (f.pts - at <= t.fudge() || (before.is_none() && f.pts < START_FUDGE))
    {
        return Some(i);
    }
    // Al final del medio, sin nada mas que vaya a llegar.
    past_the_end.then_some(t.frames.len())
}

#[cfg(test)]
#[path = "../mse_tests.rs"]
mod tests;
