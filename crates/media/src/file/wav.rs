//! RIFF/WAVE: PCM de 8, 16, 24 y 32 bits, coma flotante de 32 y 64, ley A y ley mu, y
//! `WAVE_FORMAT_EXTENSIBLE`. Las muestras salen en coma flotante de 32 bits.

use super::{Codec, Error, Kind, Sample, Stream, read_some, read_vec, ticks};
use crate::TICKS;
use crate::webm::Source;

/// Trozos que se recorren buscando `fmt ` y `data`.
const MAX_CHUNKS: usize = 4096;
/// Canales como mucho.
const MAX_CHANNELS: usize = 8;
/// Cuanto puede ocupar una trama, como mucho, respecto a sus muestras: el archivo dice su paso y con el
/// se reserva cada trozo.
const MAX_PADDING: usize = 8;
/// Frecuencias que se admiten: las de `createBuffer`.
const RATES: std::ops::RangeInclusive<u32> = 3000..=768_000;

#[derive(Clone, Copy)]
enum Format {
    U8,
    I16,
    I24,
    I32,
    F32,
    F64,
    ALaw,
    MuLaw,
}

impl Format {
    fn bytes(self) -> usize {
        match self {
            Format::U8 | Format::ALaw | Format::MuLaw => 1,
            Format::I16 => 2,
            Format::I24 => 3,
            Format::I32 | Format::F32 => 4,
            Format::F64 => 8,
        }
    }

    /// Como Chrome: los negativos entre el minimo y los positivos entre el maximo.
    fn value(self, s: &[u8]) -> f32 {
        let int = |v: i64, neg: f64, pos: f64| (v as f64 / if v < 0 { neg } else { pos }) as f32;
        let v = match self {
            Format::U8 => int(i64::from(s[0]) - 128, 128.0, 127.0),
            Format::I16 => int(i64::from(i16::from_le_bytes([s[0], s[1]])), 32_768.0, 32_767.0),
            Format::I24 => int(i64::from(i32::from_le_bytes([0, s[0], s[1], s[2]])), 2_147_483_648.0, 2_147_483_647.0),
            Format::I32 => int(i64::from(i32::from_le_bytes([s[0], s[1], s[2], s[3]])), 2_147_483_648.0, 2_147_483_647.0),
            Format::F32 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
            Format::F64 => f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as f32,
            Format::ALaw => f32::from(alaw(s[0])) / 32_768.0,
            Format::MuLaw => f32::from(mulaw(s[0])) / 32_768.0,
        };
        if v.is_finite() { v } else { 0.0 }
    }
}

/// ITU-T G.711.
fn alaw(v: u8) -> i16 {
    let v = v ^ 0x55;
    let exp = (v >> 4) & 7;
    let mut s = (i16::from(v & 15) << 4) + 8;
    if exp > 0 {
        s = (s + 0x100) << (exp - 1);
    }
    if v & 0x80 != 0 { s } else { -s }
}

fn mulaw(v: u8) -> i16 {
    let v = !v;
    let s = (((i16::from(v & 15) << 3) + 0x84) << ((v >> 4) & 7)) - 0x84;
    if v & 0x80 != 0 { -s } else { s }
}

pub(super) struct Wav {
    format: Format,
    channels: usize,
    rate: u32,
    /// Bytes de una trama en el archivo (con su relleno).
    stride: usize,
    data: u64,
    frames: u64,
    next: u64,
}

pub(super) fn open(src: &dyn Source) -> Result<(Vec<Stream>, Option<i64>, Wav), Error> {
    let head = read_vec(src, 0, 12)?;
    if &head[..4] != b"RIFF" || &head[8..] != b"WAVE" {
        return Err(Error::Invalid("no es WAVE"));
    }
    let mut pos = 12u64;
    let mut fmt = None;
    let mut data = None;
    for _ in 0..MAX_CHUNKS {
        let mut h = [0u8; 8];
        if read_some(src, pos, &mut h)? < 8 {
            break;
        }
        let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        if &h[..4] == b"fmt " {
            fmt = Some(read_vec(src, pos + 8, usize::try_from(size.min(40)).unwrap_or(40))?);
        } else if &h[..4] == b"data" {
            data = Some((pos + 8, size));
        }
        if fmt.is_some() && data.is_some() {
            break;
        }
        // Los trozos de tamano impar llevan un byte de relleno.
        pos = pos.saturating_add(8 + size + (size & 1));
    }
    let (Some(fmt), Some((data, size))) = (fmt, data) else { return Err(Error::Invalid("WAVE sin fmt o data")) };
    if fmt.len() < 16 {
        return Err(Error::Invalid("fmt corto"));
    }
    let word = |i: usize| u16::from_le_bytes([fmt[i], fmt[i + 1]]);
    // Extensible: el formato son los dos primeros bytes del GUID.
    let tag = if word(0) == 0xFFFE && fmt.len() >= 26 { word(24) } else { word(0) };
    let channels = usize::from(word(2));
    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
    let format = match (tag, word(14)) {
        (1, 8) => Format::U8,
        (1, 16) => Format::I16,
        (1, 24) => Format::I24,
        (1, 32) => Format::I32,
        (3, 32) => Format::F32,
        (3, 64) => Format::F64,
        (6, 8) => Format::ALaw,
        (7, 8) => Format::MuLaw,
        _ => return Err(Error::Unsupported("formato de WAVE")),
    };
    if channels == 0 || channels > MAX_CHANNELS || !RATES.contains(&rate) {
        return Err(Error::Unsupported("canales o frecuencia de WAVE"));
    }
    let packed = format.bytes() * channels;
    let stride = usize::from(word(12)).max(packed);
    if stride > MAX_PADDING * packed {
        return Err(Error::Unsupported("relleno de WAVE"));
    }
    let size = src.len().map_or(size, |l| size.min(l.saturating_sub(data)));
    let frames = size / stride as u64;
    let mut s = Stream::new(Kind::Audio, Codec::Pcm);
    (s.sample_rate, s.channels) = (rate, channels as u32);
    let duration = Some(ticks(i64::try_from(frames).unwrap_or(i64::MAX), rate));
    Ok((vec![s], duration, Wav { format, channels, rate, stride, data, frames, next: 0 }))
}

impl Wav {
    /// Trozos de 20 ms.
    pub(super) fn read(&mut self, src: &dyn Source) -> Result<Option<Sample>, Error> {
        let want = u64::from(self.rate / 50).min(self.frames.saturating_sub(self.next)) as usize;
        if want == 0 {
            return Ok(None);
        }
        let mut raw = vec![0; want * self.stride];
        let got = read_some(src, self.data + self.next * self.stride as u64, &mut raw)? / self.stride;
        if got == 0 {
            return Ok(None);
        }
        let width = self.format.bytes();
        let mut data = Vec::with_capacity(got * self.channels * 4);
        for frame in raw.chunks_exact(self.stride).take(got) {
            for s in frame.chunks_exact(width).take(self.channels) {
                data.extend_from_slice(&self.format.value(s).to_le_bytes());
            }
        }
        let time = ticks(i64::try_from(self.next).unwrap_or(i64::MAX), self.rate);
        self.next += got as u64;
        Ok(Some(Sample { stream: 0, time, duration: ticks(got as i64, self.rate), keyframe: true, discard: 0, data }))
    }

    pub(super) fn seek(&mut self, time: i64) {
        let frame = i128::from(time.max(0)) * i128::from(self.rate) / i128::from(TICKS);
        self.next = u64::try_from(frame).unwrap_or(u64::MAX).min(self.frames);
    }
}
