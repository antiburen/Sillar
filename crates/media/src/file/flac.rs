//! FLAC nativo (RFC 9639): los metadatos y despues las tramas, que no dicen cuanto miden: cada una
//! acaba donde empieza una cabecera valida y el CRC-16 de lo anterior cuadra. Los saltos buscan por
//! biseccion con el numero de muestra de las cabeceras.

use super::{Codec, Error, Kind, Sample, Stream, read_some, read_vec, ticks};
use crate::TICKS;
use crate::webm::Source;

/// Trama mas grande que se admite.
const MAX_FRAME: usize = 4 << 20;
/// Lo que se lee de una vez.
const CHUNK: usize = 64 << 10;
/// Bloques de metadatos que se recorren.
const MAX_BLOCKS: usize = 1024;

#[cfg(test)]
thread_local! {
    /// Bytes que se han movido al principio del buffer (pruebas: miden el trabajo de buscar).
    pub(super) static MOVED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// CRC-16 de FLAC (polinomio 0x8005, empezando en 0), byte a byte.
fn crc16(crc: u16, byte: u8) -> u16 {
    (0..8).fold(crc ^ (u16::from(byte) << 8), |c, _| if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 })
}

fn crc8(data: &[u8]) -> u8 {
    data.iter().fold(0u8, |c, &b| (0..8).fold(c ^ b, |c, _| if c & 0x80 != 0 { (c << 1) ^ 7 } else { c << 1 }))
}

/// Lo que dice una cabecera de trama.
#[derive(Clone, Copy, Debug)]
struct Header {
    /// Primera muestra de la trama y cuantas tiene.
    first: u64,
    block: u32,
    len: usize,
}

/// La cabecera al principio de `b`, si es valida y su CRC-8 cuadra. `fixed`: muestras por trama de
/// un flujo de bloque fijo.
fn header(b: &[u8], fixed: u32) -> Option<Header> {
    if b.len() < 6 || b[0] != 0xFF || b[1] & 0xFE != 0xF8 {
        return None;
    }
    let (size, rate, assignment, bits) = (b[2] >> 4, b[2] & 15, b[3] >> 4, (b[3] >> 1) & 7);
    if size == 0 || rate == 15 || assignment > 10 || bits == 3 || b[3] & 1 != 0 {
        return None;
    }
    // Numero de trama o de muestra, como en UTF-8 pero de hasta 36 bits.
    let lead = b[4];
    let extra = match lead.leading_ones() {
        0 => 0,
        n @ 2..=7 => n as usize - 1,
        _ => return None,
    };
    let mut number = u64::from(lead) & (0x7F >> extra);
    for i in 0..extra {
        let c = *b.get(5 + i)?;
        if c & 0xC0 != 0x80 {
            return None;
        }
        number = (number << 6) | u64::from(c & 0x3F);
    }
    let mut at = 5 + extra;
    let block = match size {
        1 => 192,
        2..=5 => 576 << (size - 2),
        6 => {
            at += 1;
            u32::from(*b.get(at - 1)?) + 1
        }
        7 => {
            at += 2;
            u32::from(u16::from_be_bytes([*b.get(at - 2)?, *b.get(at - 1)?])) + 1
        }
        _ => 256 << (size - 8),
    };
    at += match rate {
        12 => 1,
        13 | 14 => 2,
        _ => 0,
    };
    if crc8(b.get(..at)?) != *b.get(at)? {
        return None;
    }
    let first = if b[1] & 1 != 0 { number } else { number.saturating_mul(u64::from(fixed)) };
    Some(Header { first, block, len: at + 1 })
}

pub(super) struct Flac {
    /// Donde empiezan las tramas.
    data: u64,
    rate: u32,
    fixed: u32,
    /// Posicion del archivo del principio de `buf`.
    at: u64,
    buf: Vec<u8>,
    eof: bool,
}

pub(super) fn open(src: &dyn Source) -> Result<(Vec<Stream>, Option<i64>, Flac), Error> {
    let mut head = [0u8; 10];
    let n = read_some(src, 0, &mut head)?;
    let mut pos = if head[..n].starts_with(b"ID3") && n == 10 { crate::adts::id3_len(&head) as u64 } else { 0 };
    if read_vec(src, pos, 4)? != b"fLaC" {
        return Err(Error::Invalid("no es FLAC"));
    }
    pos += 4;
    let mut info = None;
    let mut last = false;
    for i in 0..MAX_BLOCKS {
        let h = read_vec(src, pos, 4)?;
        let len = usize::from(h[1]) << 16 | usize::from(h[2]) << 8 | usize::from(h[3]);
        last = h[0] & 0x80 != 0;
        // El primero es `STREAMINFO`, siempre.
        if i == 0 {
            if h[0] & 0x7F != 0 || len < 34 {
                return Err(Error::Invalid("sin STREAMINFO"));
            }
            info = Some(read_vec(src, pos + 4, 34)?);
        }
        pos += 4 + len as u64;
        if last {
            break;
        }
    }
    let info = info.filter(|_| last).ok_or(Error::Invalid("metadatos de FLAC"))?;
    let fixed = u32::from(u16::from_be_bytes([info[2], info[3]]));
    let packed = u64::from_be_bytes([info[10], info[11], info[12], info[13], info[14], info[15], info[16], info[17]]);
    let rate = (packed >> 44) as u32;
    let channels = ((packed >> 41) & 7) as u32 + 1;
    let total = packed & ((1 << 36) - 1);
    if rate == 0 || fixed < 16 {
        return Err(Error::Invalid("STREAMINFO"));
    }
    let mut s = Stream::new(Kind::Audio, Codec::Flac);
    (s.sample_rate, s.channels, s.config) = (rate, channels, info);
    let duration = (total > 0).then(|| ticks(total as i64, rate));
    Ok((vec![s], duration, Flac { data: pos, rate, fixed, at: pos, buf: Vec::new(), eof: false }))
}

impl Flac {
    fn jump(&mut self, pos: u64) {
        (self.at, self.eof) = (pos, false);
        self.buf.clear();
    }

    fn fill(&mut self, src: &dyn Source) -> Result<(), Error> {
        let have = self.buf.len();
        self.buf.resize(have + CHUNK, 0);
        let n = read_some(src, self.at + have as u64, &mut self.buf[have..])?;
        self.buf.truncate(have + n);
        self.eof = n == 0;
        Ok(())
    }

    fn drop_front(&mut self, n: usize) {
        #[cfg(test)]
        MOVED.with(|m| m.set(m.get() + (self.buf.len() - n) as u64));
        self.buf.drain(..n);
        self.at += n as u64;
    }

    /// Deja al principio de `buf` la siguiente cabecera valida.
    fn find_header(&mut self, src: &dyn Source) -> Result<Option<Header>, Error> {
        loop {
            // Una cabecera mide 16 bytes como mucho.
            while self.buf.len() < 16 && !self.eof {
                self.fill(src)?;
            }
            if self.buf.len() < 6 {
                return Ok(None);
            }
            // Se miran todos los comienzos posibles que caben enteros y se tira lo anterior de una
            // vez: tirarlo uno a uno mueve el buffer entero por cada byte 0xFF.
            let mut at = 0;
            while at + 6 <= self.buf.len() && (self.eof || at + 16 <= self.buf.len()) {
                if let Some(h) = header(&self.buf[at..], self.fixed) {
                    self.drop_front(at);
                    return Ok(Some(h));
                }
                at = self.buf[at + 1..].iter().position(|&b| b == 0xFF).map_or(self.buf.len(), |i| at + 1 + i);
            }
            self.drop_front(at);
        }
    }

    pub(super) fn read(&mut self, src: &dyn Source) -> Result<Option<Sample>, Error> {
        let Some(h) = self.find_header(src)? else { return Ok(None) };
        // El CRC-16 de todo lo anterior a los dos ultimos bytes, segun se avanza.
        let (mut crc, mut done) = (0u16, 0);
        let mut end = h.len + 2;
        let len = loop {
            while self.buf.len() < end + 16 && !self.eof {
                self.fill(src)?;
            }
            if end >= self.buf.len() {
                break self.buf.len();
            }
            if self.buf[end] == 0xFF && header(&self.buf[end..], self.fixed).is_some() {
                while done < end - 2 {
                    crc = crc16(crc, self.buf[done]);
                    done += 1;
                }
                if crc.to_be_bytes() == self.buf[end - 2..end] {
                    break end;
                }
            }
            end += 1;
            if end > MAX_FRAME {
                return Err(Error::Invalid("trama FLAC sin final"));
            }
        };
        let data = self.buf[..len].to_vec();
        self.drop_front(len);
        let time = ticks(i64::try_from(h.first).unwrap_or(i64::MAX), self.rate);
        Ok(Some(Sample { stream: 0, time, duration: ticks(i64::from(h.block), self.rate), keyframe: true, discard: 0, data }))
    }

    pub(super) fn seek(&mut self, src: &dyn Source, time: i64) -> Result<(), Error> {
        let target = u64::try_from(i128::from(time.max(0)) * i128::from(self.rate) / i128::from(TICKS)).unwrap_or(u64::MAX);
        let (mut low, mut high) = (self.data, src.len().unwrap_or(self.data));
        while high.saturating_sub(low) > CHUNK as u64 {
            let mid = low + (high - low) / 2;
            self.jump(mid);
            match self.find_header(src)? {
                Some(h) if h.first <= target && self.at < high => low = self.at.max(mid),
                _ => high = mid,
            }
        }
        // Desde ahi, trama a trama hasta la que contiene el destino.
        self.jump(low);
        while let Some(h) = self.find_header(src)? {
            if h.first.saturating_add(u64::from(h.block)) > target {
                break;
            }
            if self.read(src)?.is_none() {
                break;
            }
        }
        Ok(())
    }
}
