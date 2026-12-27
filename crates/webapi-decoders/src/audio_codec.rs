//! Los codecs de `AudioDecoder`: de un trozo comprimido a muestras. No sabe nada de scripts y
//! corre en otro hilo. Los decodificadores son los de `sillar-codecs` y `sillar-opus`; PCM y G.711 van aqui.
//!
//! La entrada es hostil: la salida de un trozo tiene tope (una trama de FLAC constante de unos
//! bytes da megabytes) y entre tramas se pregunta si aun hace falta.

use sillar_codecs::{aac, flac, mp3, vorbis};
use sillar_opus as opus;

/// Bytes de muestras que puede dar un solo trozo.
const MAX_CHUNK_OUT: usize = 64 << 20;
/// Memoria de la configuracion de Vorbis y de sus tablas para ir mas deprisa.
const VORBIS_SETUP: usize = 32 << 20;
const VORBIS_TABLES: usize = 1 << 20;
/// Canales que se admiten en PCM, los de un `AudioData`.
const PCM_CHANNELS: u32 = 32;
const PCM_RATES: std::ops::RangeInclusive<u32> = 3000..=768_000;
/// Orden de canales de Vorbis (y de la familia 1 de Opus) al de WAV: `ORDER[n][i]` es el canal del
/// flujo que va en el `i`.
const ORDER: [&[usize]; 9] =
    [&[], &[0], &[0, 1], &[0, 2, 1], &[0, 1, 2, 3], &[0, 2, 1, 3, 4], &[0, 2, 1, 5, 3, 4], &[0, 2, 1, 6, 5, 3, 4], &[0, 2, 1, 7, 5, 6, 3, 4]];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pcm {
    U8,
    S16,
    S24,
    S32,
    F32,
    ULaw,
    ALaw,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Opus,
    Vorbis,
    Flac,
    Mp3,
    Aac,
    Pcm(Pcm),
}

/// El codec de una cadena de WebCodecs, si se decodifica aqui. HE-AAC (`mp4a.40.5` y `.29`) no.
pub fn kind(codec: &str) -> Option<Kind> {
    Some(match codec {
        "opus" | "Opus" => Kind::Opus,
        "vorbis" => Kind::Vorbis,
        "flac" | "fLaC" => Kind::Flac,
        "mp3" | "mp4a.69" | "mp4a.6B" => Kind::Mp3,
        "mp4a.40.2" | "mp4a.40.02" | "mp4a.67" => Kind::Aac,
        "pcm-u8" => Kind::Pcm(Pcm::U8),
        "pcm-s16" => Kind::Pcm(Pcm::S16),
        "pcm-s24" => Kind::Pcm(Pcm::S24),
        "pcm-s32" => Kind::Pcm(Pcm::S32),
        "pcm-f32" => Kind::Pcm(Pcm::F32),
        "ulaw" => Kind::Pcm(Pcm::ULaw),
        "alaw" => Kind::Pcm(Pcm::ALaw),
        _ => return None,
    })
}

/// Lo que se pide a `configure`.
pub struct Config {
    pub codec: String,
    pub rate: u32,
    pub channels: u32,
    pub description: Option<Vec<u8>>,
}

impl Config {
    /// Se decodifica algo con ese codec, frecuencia y canales. La `description` no se juzga aqui
    /// (como en Chrome): la mira [`Engine::open`].
    pub fn supported(&self) -> bool {
        let Some(kind) = kind(&self.codec) else { return false };
        let channels = match kind {
            Kind::Mp3 => 2,
            Kind::Pcm(_) => PCM_CHANNELS,
            _ => 8,
        };
        self.channels <= channels && (!matches!(kind, Kind::Pcm(_)) || PCM_RATES.contains(&self.rate))
    }
}

/// Por que se cierra el decodificador: el nombre del `DOMException` y su mensaje.
#[derive(Debug, PartialEq, Eq)]
pub struct Fail(pub &'static str, pub &'static str);

const UNKNOWN: Fail = Fail("NotSupportedError", "Unknown or ambiguous codec name.");
const UNSUPPORTED: &str =
    "Unsupported configuration. Check isConfigSupported() and separately verify the description (if required) prior to calling configure().";
const NOT_SUPPORTED: Fail = Fail("NotSupportedError", UNSUPPORTED);
const BAD_CONFIG: Fail = Fail("OperationError", UNSUPPORTED);
const NEEDS_DESCRIPTION: Fail = Fail("NotSupportedError", "Invalid config; description is required.");
const EMPTY_DESCRIPTION: Fail = Fail("NotSupportedError", "Invalid config; description must not be empty.");
const EMPTY_OPUS_DESCRIPTION: Fail = Fail("NotSupportedError", "Invalid config; description must not be empty (omit description if not needed).");
const BROKEN: Fail = Fail("EncodingError", "Decoding error.");
const EMPTY_CHUNK: Fail = Fail("EncodingError", "Null or empty decoder buffer.");
const TOO_MUCH: Fail = Fail("EncodingError", "The chunk decodes to more data than allowed.");

/// Muestras ya en el formato de su `AudioData`; las de un formato `-planar`, un canal tras otro.
#[derive(Debug)]
pub struct Block {
    pub data: Vec<u8>,
    pub format: &'static str,
    pub rate: u32,
    pub channels: u32,
    pub frames: u32,
}

/// Los bloques de un trozo, juntando las tramas seguidas que van igual.
#[derive(Default)]
struct Out {
    /// Cada bloque aun sin datos, con sus tramos: uno por canal (planar) o uno solo (entrelazado).
    blocks: Vec<(Block, Vec<Vec<u8>>)>,
    bytes: usize,
}

impl Out {
    fn add(&mut self, format: &'static str, rate: u32, channels: u32, frames: usize, planes: impl Iterator<Item = Vec<u8>>) -> Result<(), Fail> {
        if frames == 0 || channels == 0 {
            return Ok(());
        }
        let planes: Vec<Vec<u8>> = planes.collect();
        self.bytes = planes.iter().fold(self.bytes, |n, p| n.saturating_add(p.len()));
        if self.bytes > MAX_CHUNK_OUT {
            return Err(TOO_MUCH);
        }
        match self.blocks.last_mut() {
            Some((b, to)) if (b.format, b.rate, b.channels) == (format, rate, channels) => {
                b.frames += frames as u32;
                to.iter_mut().zip(planes).for_each(|(to, more)| to.extend(more));
            }
            _ => self.blocks.push((Block { data: Vec::new(), format, rate, channels, frames: frames as u32 }, planes)),
        }
        Ok(())
    }

    fn finish(self) -> Vec<Block> {
        self.blocks.into_iter().map(|(b, planes)| Block { data: planes.concat(), ..b }).collect()
    }
}

fn floats(samples: &[f32]) -> Vec<u8> {
    samples.iter().flat_map(|v| v.to_le_bytes()).collect()
}

enum Inner {
    Opus {
        dec: Box<opus::MultiDecoder>,
        pcm: Vec<f32>,
        pre_skip: usize,
        skip: usize,
    },
    Vorbis(Box<vorbis::Decoder>),
    Flac(Box<flac::Decoder>),
    Mp3 {
        dec: Box<mp3::Decoder>,
        pcm: Vec<f32>,
    },
    /// Sin `description`, la configuracion sale del primer trozo.
    Aac {
        dec: Option<Box<aac::Decoder>>,
        asc: Option<Vec<u8>>,
    },
    Pcm(Pcm),
}

/// Un decodificador configurado.
pub struct Engine {
    inner: Inner,
    rate: u32,
    channels: u32,
}

impl Engine {
    pub fn open(config: &Config) -> Result<Engine, Fail> {
        let kind = kind(&config.codec).ok_or(UNKNOWN)?;
        if !config.supported() {
            return Err(NOT_SUPPORTED);
        }
        let description = config.description.as_deref();
        let inner = match kind {
            Kind::Opus => open_opus(description, config.channels as usize)?,
            Kind::Vorbis => open_vorbis(match description {
                None => return Err(NEEDS_DESCRIPTION),
                Some([]) => return Err(EMPTY_DESCRIPTION),
                Some(d) => d,
            })?,
            Kind::Flac => {
                let d = match description {
                    None => return Err(NEEDS_DESCRIPTION),
                    Some([]) => return Err(EMPTY_DESCRIPTION),
                    Some(d) => d,
                };
                // Basta `STREAMINFO`, el primer bloque: lo demas puede venir cortado (asi lo dan
                // las pruebas de la web).
                let info = match d.strip_prefix(b"fLaC") {
                    Some([kind, 0, 0, 34, body @ ..]) if kind & 0x7f == 0 => flac::StreamInfo::parse(body),
                    _ => None,
                };
                Inner::Flac(Box::new(flac::Decoder::new(info.ok_or(BAD_CONFIG)?)))
            }
            Kind::Mp3 => Inner::Mp3 { dec: Box::new(mp3::Decoder::new()), pcm: vec![0.0; mp3::MAX_FRAME_SAMPLES * 2] },
            Kind::Aac => {
                let asc = description.filter(|d| !d.is_empty()).map(<[u8]>::to_vec);
                let dec = asc.as_deref().map(open_asc).transpose()?;
                Inner::Aac { dec, asc }
            }
            Kind::Pcm(p) => Inner::Pcm(p),
        };
        Ok(Engine { inner, rate: config.rate, channels: config.channels })
    }

    /// La memoria que retiene, a ojo por arriba.
    pub fn bytes(&self) -> usize {
        match &self.inner {
            Inner::Opus { dec, pcm, .. } => opus::MultiDecoder::bytes_for(dec.head()) + pcm.len() * 4,
            Inner::Vorbis(d) => d.bytes() + VORBIS_TABLES,
            Inner::Flac(d) => flac::Decoder::bytes_for(d.info()),
            Inner::Mp3 { pcm, .. } => (32 << 10) + pcm.len() * 4,
            Inner::Aac { .. } => aac::Decoder::bytes_for(aac::MAX_CHANNELS),
            Inner::Pcm(_) => 0,
        }
    }

    /// Lo que se traga al empezar, en microsegundos: el `pre_skip` de Opus y el primer bloque de
    /// Vorbis, que solo prepara el decodificador.
    pub fn delay(&self) -> i64 {
        let (samples, rate) = match &self.inner {
            Inner::Opus { pre_skip, .. } => (*pre_skip, 48_000),
            Inner::Vorbis(d) => (d.ident().blocksize[0] / 2, d.ident().sample_rate),
            _ => (0, 1),
        };
        ((samples as u64 * 1_000_000 + u64::from(rate) / 2) / u64::from(rate.max(1))) as i64
    }

    /// Como recien configurado (tras `flush()`).
    pub fn reset(&mut self) {
        match &mut self.inner {
            Inner::Opus { dec, pre_skip, skip, .. } => {
                dec.reset();
                *skip = *pre_skip;
            }
            Inner::Vorbis(d) => d.reset(),
            Inner::Mp3 { dec, .. } => dec.reset(),
            // La configuracion ya se leyo una vez.
            Inner::Aac { dec, asc } => *dec = asc.as_deref().and_then(|a| open_asc(a).ok()),
            Inner::Flac(_) | Inner::Pcm(_) => {}
        }
    }

    /// Decodifica un trozo entero. `made` se llama por cada trama hecha y `stopped` se mira antes
    /// de cada una: parado, da lo que haya.
    pub fn decode(&mut self, data: &[u8], stopped: &dyn Fn() -> bool, made: &dyn Fn()) -> Result<Vec<Block>, Fail> {
        if data.is_empty() {
            return Err(EMPTY_CHUNK);
        }
        let mut out = Out::default();
        let (rate, channels) = (self.rate, self.channels);
        match &mut self.inner {
            Inner::Opus { dec, pcm, skip, .. } => {
                let n = dec.decode(data, pcm).map_err(|_| BROKEN)?;
                made();
                let ch = dec.channels();
                let from = (*skip).min(n);
                *skip -= from;
                let order: Vec<usize> = if dec.head().family == 1 { ORDER.get(ch).copied().unwrap_or_default().to_vec() } else { (0..ch).collect() };
                let samples: Vec<f32> = pcm[from * ch..n * ch].chunks_exact(ch).flat_map(|f| order.iter().map(|&c| f[c])).collect();
                out.add("f32", 48_000, ch as u32, n - from, std::iter::once(floats(&samples)))?;
            }
            // Un paquete que no se entiende se salta, como en Chrome.
            Inner::Vorbis(d) => {
                if let Ok(n) = d.decode(data) {
                    made();
                    let ch = d.ident().channels;
                    let order = ORDER.get(ch).copied().unwrap_or_default();
                    out.add("f32-planar", d.ident().sample_rate, ch as u32, n, order.iter().map(|&c| floats(&d.channel(c)[..n])))?;
                }
            }
            Inner::Flac(d) => {
                let mut at = 0;
                while at < data.len() && !stopped() {
                    let Ok((used, n)) = d.decode(&data[at..], true) else { break };
                    made();
                    at += used.max(1);
                    let (ch, up) = (d.info().channels, 32u32.saturating_sub(d.info().bits_per_sample));
                    if n.saturating_mul(ch * 4).saturating_add(out.bytes) > MAX_CHUNK_OUT {
                        return Err(TOO_MUCH);
                    }
                    let samples: Vec<u8> =
                        (0..n).flat_map(|i| (0..ch).map(move |c| (c, i))).flat_map(|(c, i)| ((d.channel(c)[i] << up) as i32).to_le_bytes()).collect();
                    out.add("s32", d.info().sample_rate, ch as u32, n, std::iter::once(samples))?;
                }
            }
            Inner::Mp3 { dec, pcm } => {
                let mut at = 0;
                while at < data.len() && !stopped() {
                    let Some(h) = mp3::Header::parse(&data[at..]).filter(|h| h.len <= data.len() - at) else { break };
                    let frame = &data[at..at + h.len];
                    at += h.len.max(1);
                    let Ok(n) = dec.decode(frame, pcm) else { continue };
                    made();
                    let ch = h.channels();
                    out.add(
                        "f32-planar",
                        h.sample_rate,
                        ch as u32,
                        n,
                        (0..ch).map(|c| pcm[..n * ch].iter().skip(c).step_by(ch).flat_map(|v| v.to_le_bytes()).collect()),
                    )?;
                }
            }
            Inner::Aac { dec, .. } => {
                let mut at = 0;
                while at < data.len() && !stopped() {
                    let adts = adts_header(&data[at..]);
                    let (block, end) = match &adts {
                        Some(h) => (data.get(at + h.header..at + h.len).ok_or(BROKEN)?, at + h.len),
                        None if at == 0 => (data, data.len()),
                        None => break,
                    };
                    at = end;
                    if dec.is_none() {
                        *dec = Some(first_aac(adts.as_ref(), block, rate, channels)?);
                    }
                    let Some(d) = dec else { break };
                    d.decode(block).map_err(|e| if e == aac::Error::Invalid { BROKEN } else { NOT_SUPPORTED })?;
                    made();
                    let (n, ch) = (d.samples(), d.channels());
                    out.add("f32-planar", d.sample_rate(), ch as u32, n, (0..ch).map(|c| floats(d.channel(c))))?;
                }
            }
            Inner::Pcm(p) => {
                pcm_block(*p, data, rate, channels, &mut out)?;
                made();
            }
        }
        Ok(out.finish())
    }
}

fn open_opus(description: Option<&[u8]>, channels: usize) -> Result<Inner, Fail> {
    let head = match description {
        None if (1..=2).contains(&channels) => {
            opus::Head { channels, pre_skip: 0, output_gain_q8: 0, family: 0, streams: 1, coupled: channels - 1, mapping: (0..channels as u8).collect() }
        }
        None => return Err(NEEDS_DESCRIPTION),
        Some([]) => return Err(EMPTY_OPUS_DESCRIPTION),
        // Con mas de dos canales la cabecera hace falta: mala es como si faltara.
        Some(d) => {
            opus::Head::parse(d).filter(|h| h.channels == channels && h.streams <= channels).ok_or(if channels > 2 { NOT_SUPPORTED } else { BAD_CONFIG })?
        }
    };
    let pcm = vec![0.0; opus::MAX_PACKET_SAMPLES * head.channels];
    let pre_skip = head.pre_skip;
    Ok(Inner::Opus { dec: Box::new(opus::MultiDecoder::new(head)), pcm, pre_skip, skip: pre_skip })
}

/// La `description` de Vorbis son sus tres cabeceras con la medida de las dos primeras delante
/// (como en Matroska).
fn open_vorbis(d: &[u8]) -> Result<Inner, Fail> {
    let (&count, mut rest) = d.split_first().ok_or(BAD_CONFIG)?;
    if count != 2 {
        return Err(BAD_CONFIG);
    }
    let mut lengths = [0usize; 2];
    for len in &mut lengths {
        loop {
            let (&b, tail) = rest.split_first().ok_or(BAD_CONFIG)?;
            rest = tail;
            *len += usize::from(b);
            if b != 255 {
                break;
            }
        }
    }
    let ident = rest.get(..lengths[0]).and_then(vorbis::Ident::parse).ok_or(BAD_CONFIG)?;
    let setup = rest.get(lengths[0]..).and_then(|r| r.get(lengths[1]..)).ok_or(BAD_CONFIG)?;
    let mut setup = vorbis::Setup::parse_within(&ident, setup, VORBIS_SETUP).map_err(|_| BAD_CONFIG)?;
    setup.precompute_vectors(VORBIS_TABLES);
    Ok(Inner::Vorbis(Box::new(vorbis::Decoder::new(ident, setup))))
}

fn open_asc(asc: &[u8]) -> Result<Box<aac::Decoder>, Fail> {
    match aac::Config::parse(asc) {
        Ok(c) => Ok(Box::new(aac::Decoder::new(c))),
        Err(aac::Error::Invalid) => Err(BAD_CONFIG),
        Err(_) => Err(NOT_SUPPORTED),
    }
}

struct Adts {
    header: usize,
    len: usize,
    object: u8,
    rate_index: u8,
    configuration: u8,
}

fn adts_header(b: &[u8]) -> Option<Adts> {
    let h = b.get(..7)?;
    if h[0] != 0xff || h[1] & 0xf6 != 0xf0 {
        return None;
    }
    let header = if h[1] & 1 == 1 { 7 } else { 9 };
    let len = (usize::from(h[3] & 3) << 11) | (usize::from(h[4]) << 3) | usize::from(h[5] >> 5);
    (len >= header).then_some(Adts { header, len, object: (h[2] >> 6) + 1, rate_index: (h[2] >> 2) & 15, configuration: ((h[2] & 1) << 2) | (h[3] >> 6) })
}

/// El decodificador de un AAC sin `description`: de la cabecera ADTS del trozo o, sin ella, de la
/// frecuencia y los canales pedidos.
fn first_aac(adts: Option<&Adts>, block: &[u8], rate: u32, channels: u32) -> Result<Box<aac::Decoder>, Fail> {
    let (object, rate_index, configuration) = match adts {
        Some(h) => (h.object, h.rate_index, h.configuration),
        None => {
            let rate_index = aac::RATES.iter().position(|r| *r == rate).ok_or(NOT_SUPPORTED)?;
            let configuration = match channels {
                1..=6 => channels,
                8 => 7,
                _ => return Err(NOT_SUPPORTED),
            };
            (2, rate_index as u8, configuration as u8)
        }
    };
    let config = aac::Config::from_adts(object, rate_index, configuration).map_err(|_| NOT_SUPPORTED)?;
    let mut dec = Box::new(aac::Decoder::new(config));
    dec.learn_layout(block).map_err(|_| BROKEN)?;
    Ok(dec)
}

/// G.711 (ITU-T), ley mu.
fn ulaw(b: u8) -> i16 {
    let b = !b;
    let magnitude = (((i16::from(b & 0x0f) << 3) + 0x84) << ((b >> 4) & 7)) - 0x84;
    if b & 0x80 != 0 { -magnitude } else { magnitude }
}

/// G.711, ley A.
fn alaw(b: u8) -> i16 {
    let b = b ^ 0x55;
    let segment = (b >> 4) & 7;
    let low = (i16::from(b & 0x0f) << 4) + 8;
    let magnitude = if segment == 0 { low } else { (low + 0x100) << (segment - 1) };
    if b & 0x80 != 0 { magnitude } else { -magnitude }
}

/// Las muestras enteras de `data` en el formato de su `AudioData` (s24 va en los bits altos de
/// `s32`, y `f32` sale por canales, como en Chrome).
fn pcm_block(kind: Pcm, data: &[u8], rate: u32, channels: u32, out: &mut Out) -> Result<(), Fail> {
    let ch = channels as usize;
    let (size, format) = match kind {
        Pcm::U8 => (1, "u8"),
        Pcm::S16 => (2, "s16"),
        Pcm::S24 => (3, "s32"),
        Pcm::S32 => (4, "s32"),
        Pcm::F32 => (4, "f32-planar"),
        Pcm::ULaw | Pcm::ALaw => (1, "s16"),
    };
    let frames = data.len() / (size * ch.max(1));
    // Lo que mas crece es G.711, al doble.
    if data.len() > MAX_CHUNK_OUT / 2 {
        return Err(TOO_MUCH);
    }
    let whole = &data[..frames * size * ch];
    if kind == Pcm::F32 {
        let plane = |c: usize| whole.chunks_exact(size).skip(c).step_by(ch).flatten().copied().collect();
        return out.add(format, rate, channels, frames, (0..ch).map(plane));
    }
    let bytes: Vec<u8> = match kind {
        Pcm::S24 => whole.as_chunks::<3>().0.iter().flat_map(|s| [0, s[0], s[1], s[2]]).collect(),
        Pcm::ULaw => whole.iter().flat_map(|b| ulaw(*b).to_le_bytes()).collect(),
        Pcm::ALaw => whole.iter().flat_map(|b| alaw(*b).to_le_bytes()).collect(),
        _ => whole.to_vec(),
    };
    out.add(format, rate, channels, frames, std::iter::once(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(codec: &str, rate: u32, channels: u32, description: Option<&[u8]>) -> Config {
        Config { codec: codec.into(), rate, channels, description: description.map(<[u8]>::to_vec) }
    }

    fn run(e: &mut Engine, data: &[u8]) -> Result<Vec<Block>, Fail> {
        e.decode(data, &|| false, &|| {})
    }

    fn s16(b: &Block) -> Vec<i16> {
        b.data.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
    }

    /// Los valores de las tablas de G.711: el cero, los extremos y uno de cada lado.
    #[test]
    fn g711_tables() {
        assert_eq!([0xff, 0x7f, 0x00, 0x80, 0xf0].map(ulaw), [0, 0, -32124, 32124, 120]);
        assert_eq!([0xd5, 0x55, 0x2a, 0xaa, 0xc5].map(alaw), [8, -8, -32256, 32256, 264]);
    }

    #[test]
    fn pcm_comes_out_like_chrome() {
        let mut e = Engine::open(&config("pcm-s24", 48_000, 1, None)).expect("s24");
        let b = run(&mut e, &[1, 2, 3, 0xff, 0xff, 0xff, 9]).expect("trozo");
        assert_eq!((b[0].format, b[0].frames, b[0].data.clone()), ("s32", 2, vec![0, 1, 2, 3, 0, 0xff, 0xff, 0xff]));
        let mut e = Engine::open(&config("pcm-f32", 48_000, 2, None)).expect("f32");
        let both: Vec<u8> = [1.0f32, -1.0, 0.5, -0.5].iter().flat_map(|v| v.to_le_bytes()).collect();
        let b = run(&mut e, &both).expect("trozo");
        assert_eq!((b[0].format, b[0].frames, b[0].data.clone()), ("f32-planar", 2, floats(&[1.0, 0.5, -1.0, -0.5])));
        let mut e = Engine::open(&config("ulaw", 8000, 1, None)).expect("ulaw");
        assert_eq!(s16(&run(&mut e, &[0x80, 0x00]).expect("trozo")[0]), [32124, -32124]);
        // Menos de una muestra entera no da nada; nada es un error.
        let mut e = Engine::open(&config("pcm-s16", 48_000, 2, None)).expect("s16");
        assert!(run(&mut e, &[1, 2, 3]).expect("trozo").is_empty());
        assert_eq!(run(&mut e, &[]).err(), Some(EMPTY_CHUNK));
    }

    #[test]
    fn only_what_is_decoded_is_offered() {
        for codec in [
            "opus",
            "Opus",
            "vorbis",
            "flac",
            "fLaC",
            "mp3",
            "mp4a.69",
            "mp4a.6B",
            "mp4a.40.2",
            "mp4a.40.02",
            "mp4a.67",
            "pcm-u8",
            "pcm-s16",
            "pcm-s24",
            "pcm-s32",
            "pcm-f32",
            "ulaw",
            "alaw",
        ] {
            assert!(config(codec, 48_000, 2, None).supported(), "{codec}");
        }
        for codec in ["mp4a.40.5", "mp4a.40.29", "mp4a.66", "mp4a.40.34", "aac", "pcm-s16be", "ac-3", "vp8", " opus", "audio/webm; codecs=\"opus\""] {
            assert!(!config(codec, 48_000, 2, None).supported(), "{codec}");
            assert_eq!(Engine::open(&config(codec, 48_000, 2, None)).err(), Some(UNKNOWN), "{codec}");
        }
        assert!(!config("mp3", 48_000, 3, None).supported() && !config("opus", 48_000, 9, None).supported());
        assert!(!config("pcm-s16", 100, 1, None).supported() && !config("pcm-s16", 48_000, 33, None).supported());
    }

    #[test]
    fn descriptions_are_checked_when_configuring() {
        let fails = |codec: &str, channels: u32, d: Option<&[u8]>| Engine::open(&config(codec, 48_000, channels, d)).err();
        for codec in ["flac", "vorbis"] {
            assert_eq!(fails(codec, 2, None), Some(NEEDS_DESCRIPTION));
            assert_eq!(fails(codec, 2, Some(&[])), Some(EMPTY_DESCRIPTION));
            assert_eq!(fails(codec, 2, Some(&[1, 2, 3, 4])), Some(BAD_CONFIG));
        }
        assert_eq!(fails("opus", 3, None), Some(NEEDS_DESCRIPTION));
        assert_eq!(fails("opus", 3, Some(&[0; 9])), Some(NOT_SUPPORTED));
        assert_eq!(fails("opus", 2, Some(&[])), Some(EMPTY_OPUS_DESCRIPTION));
        // Una cabecera de un canal no vale para dos.
        let mono = b"OpusHead\x01\x01\x38\x01\x80\xbb\x00\x00\x00\x00\x00";
        assert_eq!(fails("opus", 2, Some(mono)), Some(BAD_CONFIG));
        assert!(fails("opus", 1, Some(mono)).is_none());
        assert_eq!(fails("mp4a.40.2", 2, Some(&[1, 2, 3, 4])), Some(NOT_SUPPORTED));
    }

    /// La `description` de FLAC vale con su `STREAMINFO`, aunque lo que sigue venga cortado.
    #[test]
    fn flac_needs_only_the_stream_info() {
        let mut d = b"fLaC\x00\x00\x00\x22\x12\x00\x12\x00\0\0\0\0\0\0".to_vec();
        d.extend((44_100u64 << 44 | 1 << 41 | 15 << 36).to_be_bytes());
        d.extend([0; 16]);
        d.extend([0x81, 0, 0, 100, 0, 0]);
        assert!(Engine::open(&config("flac", 48_000, 2, Some(&d))).is_ok());
        assert_eq!(Engine::open(&config("flac", 48_000, 2, Some(&d[..41]))).err(), Some(BAD_CONFIG));
    }

    /// Un trozo de unos bytes no puede pedir gigas.
    #[test]
    fn a_small_chunk_cannot_ask_for_much() {
        // STREAMINFO: bloques de 65535, 48 kHz, 8 canales, 16 bits.
        let mut d = b"fLaC\x80\x00\x00\x22\xff\xff\xff\xff\0\0\0\0\0\0".to_vec();
        d.extend((48_000u64 << 44 | 7 << 41 | 15 << 36).to_be_bytes());
        d.extend([0; 16]);
        let mut e = Engine::open(&config("flac", 48_000, 8, Some(&d))).expect("flac");
        // Una trama de ocho canales constantes: la cabecera y 24 bytes.
        let mut frame = vec![0xff, 0xf8, 0x7a, 0x78, 0x00, 0xff, 0xfe];
        frame.push(flac::crc8(&frame));
        for _ in 0..8 {
            frame.extend([0, 0x12, 0x34]);
        }
        let crc = flac::crc16(&frame);
        frame.extend(crc.to_be_bytes());
        let one = run(&mut e, &frame).expect("una trama");
        assert_eq!((one[0].format, one[0].frames, one[0].channels, one[0].data.len()), ("s32", 65_535, 8, 65_535 * 32));
        assert_eq!(run(&mut e, &frame.repeat(40)).err(), Some(TOO_MUCH));
        // Parado, no sigue.
        assert!(e.decode(&frame.repeat(40), &|| true, &|| {}).expect("parado").is_empty());
    }

    /// Cambia unos bytes al azar, corta o alarga.
    fn mutate(seed: &mut u64, data: &[u8]) -> Vec<u8> {
        let mut next = move |n: usize| {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed % n.max(1) as u64) as usize
        };
        let mut out = data.to_vec();
        for _ in 0..1 + next(4) {
            match next(4) {
                0 => out.truncate(next(out.len() + 1)),
                1 => out.extend((0..next(64)).map(|i| (i * 37) as u8 ^ next(256) as u8)),
                _ if !out.is_empty() => {
                    let at = next(out.len());
                    out[at] ^= 1 << next(8);
                }
                _ => out.push(next(256) as u8),
            }
        }
        out
    }

    /// Un codec, su `description` y un trozo bueno.
    type Case = (&'static str, Option<Vec<u8>>, Vec<u8>);

    /// Descripciones y trozos estropeados de todos los codecs: ni panicos ni salidas sin tope.
    #[test]
    fn hostile_input_only_fails() {
        let opus_head = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00".to_vec();
        let mut flac_head = b"fLaC\x80\x00\x00\x22\x12\x00\x12\x00\0\0\0\0\0\0".to_vec();
        flac_head.extend((44_100u64 << 44 | 1 << 41 | 15 << 36).to_be_bytes());
        flac_head.extend([0; 16]);
        let mut mp3 = vec![0xff, 0xfb, 0x90, 0x00];
        mp3.resize(417, 0);
        let adts = vec![0xff, 0xf1, 0x4c, 0x80, 0x01, 0xbf, 0xfc, 0x21, 0x10, 0x04, 0x60, 0x8c, 0x1c];
        let cases: [Case; 7] = [
            ("opus", Some(opus_head), vec![0xfc, 0xff, 0xfe]),
            ("opus", None, vec![0x03, 0x02, 1, 2, 3, 4]),
            ("mp3", None, mp3),
            ("mp4a.40.2", None, adts.clone()),
            ("mp4a.40.2", Some(vec![0x11, 0x90]), adts[7..].to_vec()),
            ("flac", Some(flac_head), vec![0xff, 0xf8, 0x79, 0x18, 0x00, 0x11, 0xff, 0xb7, 0, 0x12, 0x34, 0, 0xfe, 0xdc, 0x3e, 0xe7]),
            ("pcm-s24", None, vec![1; 40]),
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        for (codec, description, chunk) in cases {
            for i in 0..600 {
                let d = description.as_deref().map(|d| if i % 3 == 0 { mutate(&mut seed, d) } else { d.to_vec() });
                let Ok(mut e) = Engine::open(&config(codec, 48_000, 2, d.as_deref())) else { continue };
                for _ in 0..4 {
                    let data = mutate(&mut seed, &chunk);
                    if let Ok(blocks) = run(&mut e, &data) {
                        for b in blocks {
                            assert!(b.data.len() <= MAX_CHUNK_OUT && b.frames > 0 && b.channels <= PCM_CHANNELS, "{codec}");
                        }
                    }
                }
            }
        }
    }
}
