//! Decodificador VP8 segun RFC 6386. Da los planos Y, U y V; la conversion a RGB es de quien lo usa.
//! `decode` es para un fotograma clave suelto (los de WebP con perdida) y [`Decoder`] para video.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod boolean;
/// Flujos escritos a mano para las pruebas, tambien las de otros crates.
#[doc(hidden)]
pub mod by_hand;
mod coeffs;
mod decode;
mod filter;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
mod filter_simd;
mod frame;
mod header;
mod intra;
mod mc;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
mod mc_simd;
mod modes;
mod tables;
mod transform;
#[cfg_attr(not(target_arch = "x86_64"), allow(unused_macros, dead_code))]
mod transform_simd;

use std::sync::Arc;

use boolean::Bool;
use decode::{FrameDecode, Work};
use frame::Frame;
use header::{Carried, Header, Tag, Update};

/// Por que no se pudo decodificar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// Termina antes de poder decodificar nada.
    Truncated,
    /// Valido pero fuera de lo que se decodifica.
    Unsupported(&'static str),
    /// Datos invalidos.
    Corrupt(&'static str),
    /// Mas pixeles de los que pide quien llama.
    TooLarge,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Truncated => f.write_str("VP8 truncado"),
            Error::Unsupported(s) | Error::Corrupt(s) => f.write_str(s),
            Error::TooLarge => f.write_str("imagen VP8 demasiado grande"),
        }
    }
}

impl std::error::Error for Error {}

/// Ancho y alto de un fotograma clave, leidos de su cabecera.
pub fn dims(d: &[u8]) -> Result<(u32, u32), Error> {
    if d.len() < 10 {
        return Err(Error::Truncated);
    }
    if d[0] & 1 != 0 {
        return Err(Error::Unsupported("VP8 sin fotograma clave"));
    }
    if d[3..6] != [0x9d, 0x01, 0x2a] {
        return Err(Error::Corrupt("codigo de inicio VP8"));
    }
    // Los dos bits altos piden ampliar al mostrar; como libvpx, se decodifica al tamano codificado.
    let w = u16::from_le_bytes([d[6], d[7]]) as u32 & 0x3fff;
    let h = u16::from_le_bytes([d[8], d[9]]) as u32 & 0x3fff;
    if w == 0 || h == 0 {
        return Err(Error::Corrupt("dimensiones VP8"));
    }
    Ok((w, h))
}

/// Un fotograma decodificado: luminancia de `width * height` y color a media resolucion (hacia
/// arriba), cada plano desde su primer pixel y con sus filas cada `stride`.
#[derive(Clone)]
pub struct Picture {
    frame: Arc<Frame>,
    pub width: usize,
    pub height: usize,
    /// Filas de pixeles completamente decodificadas (menos que `height` solo en un fotograma suelto
    /// cortado).
    pub rows: usize,
}

impl Picture {
    pub fn y(&self) -> &[u8] {
        self.frame.y.pixels()
    }
    pub fn u(&self) -> &[u8] {
        self.frame.u.pixels()
    }
    pub fn v(&self) -> &[u8] {
        self.frame.v.pixels()
    }
    pub fn y_stride(&self) -> usize {
        self.frame.y.stride
    }
    pub fn uv_stride(&self) -> usize {
        self.frame.u.stride
    }
}

/// Las particiones de un fotograma: la de cabecera y modos, y las de coeficientes.
fn partitions<'a>(d: &'a [u8], tag: &Tag, strict: bool) -> Result<(&'a [u8], &'a [u8]), Error> {
    let body = d.get(if tag.key { 10 } else { 3 }..).ok_or(Error::Truncated)?;
    if tag.first_size > body.len() && (strict || body.is_empty()) {
        return Err(Error::Truncated);
    }
    Ok(body.split_at(tag.first_size.min(body.len())))
}

/// Las particiones de coeficientes, cuyos tamanos van delante (seccion 9.5). Con `strict`, una que se
/// sale de los datos es un error; si no, se corta.
fn token_partitions(rest: &[u8], count: usize, strict: bool) -> Result<Vec<Bool<'_>>, Error> {
    let sizes = 3 * (count - 1);
    if rest.len() < sizes {
        return Err(Error::Truncated);
    }
    let mut at = sizes;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let size = if i + 1 < count {
            rest[3 * i] as usize | (rest[3 * i + 1] as usize) << 8 | (rest[3 * i + 2] as usize) << 16
        } else {
            rest.len().saturating_sub(at)
        };
        let start = at.min(rest.len());
        let end = (at + size).min(rest.len());
        if strict && end - start < size {
            return Err(Error::Truncated);
        }
        out.push(Bool::new(&rest[start..end]));
        at += size;
    }
    Ok(out)
}

/// Decodifica un fotograma clave suelto; `max_pixels` se comprueba antes de reservar nada. Si esta
/// cortado, `rows` dice hasta donde se llego.
pub fn decode(d: &[u8], max_pixels: u64) -> Result<Picture, Error> {
    let (w, h) = dims(d)?;
    if (w as u64) * (h as u64) > max_pixels {
        return Err(Error::TooLarge);
    }
    let tag = Tag::read(d)?;
    let (first, rest) = partitions(d, &tag, false)?;
    let mut br = Bool::new(first);
    let mut carried = Carried::default();
    let header = Header::read(&mut br, true, &mut carried);
    if br.eof() {
        return Err(Error::Truncated);
    }
    let mut tokens = token_partitions(rest, header.partitions, false)?;
    let (mbw, mbh) = ((w as usize).div_ceil(16), (h as usize).div_ceil(16));
    let mut frame = Frame::new(mbw, mbh);
    let mut segments = vec![0u8; mbw * mbh];
    let pass = FrameDecode { still: true, header: &header, carried: &carried, version: tag.version, references: None };
    let done = pass.decode(&mut br, &mut tokens, &mut frame, &mut segments, &mut Work::new(mbw, mbh));
    let rows = if done == mbh { h as usize } else { done * 16 };
    Ok(Picture { frame: Arc::new(frame), width: w as usize, height: h as usize, rows })
}

/// Fotogramas reservados como mucho: los tres de referencia, el que se decodifica y los que quien
/// llama aun no ha soltado.
const POOL: usize = 8;

/// Lo que dura de un fotograma clave al siguiente.
struct Video {
    width: usize,
    height: usize,
    last: Arc<Frame>,
    golden: Arc<Frame>,
    altref: Arc<Frame>,
    pool: Vec<Arc<Frame>>,
    carried: Carried,
    segments: Vec<u8>,
    work: Work,
}

/// Decodificador de una pista de video: hay que darle los fotogramas en orden.
pub struct Decoder {
    max_pixels: u64,
    video: Option<Video>,
}

impl Decoder {
    /// `max_pixels` se comprueba con cada fotograma clave antes de reservar nada.
    pub fn new(max_pixels: u64) -> Decoder {
        Decoder { max_pixels, video: None }
    }

    /// Olvida las referencias: el siguiente fotograma ha de ser clave.
    pub fn reset(&mut self) {
        self.video = None;
    }

    /// Decodifica un fotograma. `None` si no hay nada que mostrar (un alternativo oculto, o uno
    /// vacio, que repite el anterior). Tras un error las referencias quedan como estaban.
    pub fn decode(&mut self, d: &[u8]) -> Result<Option<Picture>, Error> {
        if d.is_empty() {
            return Ok(None);
        }
        let tag = Tag::read(d)?;
        let size = if tag.key { Some(dims(d)?) } else { None };
        if let Some((w, h)) = size {
            if (w as u64) * (h as u64) > self.max_pixels {
                return Err(Error::TooLarge);
            }
        } else if self.video.is_none() {
            return Err(Error::Corrupt("VP8 sin fotograma clave previo"));
        }
        let (first, rest) = partitions(d, &tag, true)?;
        // La cabecera no reserva nada que no respalden los datos: los modos de un macrobloque de un
        // fotograma clave no caben en menos de un bit y medio.
        if let Some((w, h)) = size
            && first.len() * 5 < (w as usize).div_ceil(16) * (h as usize).div_ceil(16)
        {
            return Err(Error::Truncated);
        }
        let mut br = Bool::new(first);
        let mut carried = match &self.video {
            Some(v) if !tag.key => v.carried.clone(),
            _ => Carried::default(),
        };
        let header = Header::read(&mut br, tag.key, &mut carried);
        if br.eof() {
            return Err(Error::Truncated);
        }
        let mut tokens = token_partitions(rest, header.partitions, true)?;
        if let Some((w, h)) = size {
            let (w, h) = (w as usize, h as usize);
            if self.video.as_ref().is_none_or(|v| (v.width, v.height) != (w, h)) {
                // Lo de otro tamano se suelta antes de reservar lo nuevo.
                self.video = None;
                let (mbw, mbh) = (w.div_ceil(16), h.div_ceil(16));
                let blank = Arc::new(Frame::new(mbw, mbh));
                self.video = Some(Video {
                    width: w,
                    height: h,
                    last: blank.clone(),
                    golden: blank.clone(),
                    altref: blank.clone(),
                    pool: vec![blank],
                    carried: Carried::default(),
                    segments: vec![0; mbw * mbh],
                    work: Work::new(mbw, mbh),
                });
            }
        }
        let Some(v) = &mut self.video else { return Err(Error::Corrupt("VP8 sin fotograma clave previo")) };
        let (mbw, mbh) = (v.width.div_ceil(16), v.height.div_ceil(16));
        let free = match v.pool.iter().position(|f| Arc::strong_count(f) == 1) {
            Some(i) => v.pool.swap_remove(i),
            None => Arc::new(Frame::new(mbw, mbh)),
        };
        let mut current = free;
        let Some(frame) = Arc::get_mut(&mut current) else { return Err(Error::Corrupt("VP8: fotograma ocupado")) };
        let references = (!tag.key).then(|| [&*v.last, &*v.golden, &*v.altref]);
        let pass = FrameDecode { still: false, header: &header, carried: &carried, version: tag.version, references };
        pass.decode(&mut br, &mut tokens, frame, &mut v.segments, &mut v.work);
        frame.extend();
        // Primero las copias entre referencias y despues el fotograma nuevo.
        let altref = match header.altref {
            Update::Last => v.last.clone(),
            Update::Golden => v.golden.clone(),
            Update::Current => current.clone(),
            _ => v.altref.clone(),
        };
        let golden = match header.golden {
            Update::Last => v.last.clone(),
            Update::Altref if header.altref == Update::Current => v.altref.clone(),
            Update::Altref => altref.clone(),
            Update::Current => current.clone(),
            _ => v.golden.clone(),
        };
        v.altref = altref;
        v.golden = golden;
        if header.refresh_last {
            v.last = current.clone();
        }
        if v.pool.len() >= POOL
            && let Some(i) = v.pool.iter().position(|f| Arc::strong_count(f) == 1)
        {
            v.pool.swap_remove(i);
        }
        v.pool.push(current.clone());
        if let Some(probs) = &header.restore {
            carried.probs = (**probs).clone();
        }
        v.carried = carried;
        let (width, height) = (v.width, v.height);
        Ok(tag.show.then_some(Picture { frame: current, width, height, rows: height }))
    }
}
