//! VP8 y VP9 por software con los decodificadores propios (`sillar-vp8` y `sillar-codecs`). VP8 siempre
//! va por aqui; VP9, lo que el hardware no decodifica: tamanos por debajo de su minimo, un cambio
//! de tamano que el controlador rechaza o un equipo sin VP9 por hardware. Solo hasta
//! [`sillar_media::vp9::SOFTWARE_MAX`] (el mismo tope para los dos): mas grande no se mantiene en
//! tiempo real y el reproductor da error en vez de ir a saltos.
//!
//! El paquete entra entero (ninguno de los dos reordena: cada uno da como mucho un fotograma, en
//! VP9 el ultimo visible de su supertrama) y el fotograma sale con su tiempo.

use sillar_codecs::vp9;
use sillar_sys::media::Packet;
use std::collections::VecDeque;
use std::io;
use std::sync::Arc;

/// Fotogramas decodificados que se guardan antes de dejar de aceptar entrada.
const MAX_READY: usize = 2;
/// Hilos del decodificador (columnas de teselas y filtro).
const MAX_THREADS: usize = 4;

/// Un fotograma decodificado por software.
pub struct SoftFrame {
    pub time: i64,
    pub duration: i64,
    pub frame: Picture,
}

/// La imagen 4:2:0 de 8 bits de un fotograma, del decodificador que sea.
pub enum Picture {
    Vp8(sillar_vp8::Picture),
    Vp9(Arc<vp9::Frame>),
}

impl SoftFrame {
    pub fn size(&self) -> (u32, u32) {
        match &self.frame {
            Picture::Vp8(p) => (p.width as u32, p.height as u32),
            Picture::Vp9(f) => (f.width as u32, f.height as u32),
        }
    }

    /// Matriz (0 BT.601, 1 BT.709, 2 BT.2020) y rango completo, segun la cabecera. VP8 es siempre
    /// BT.601 de rango limitado (RFC 6386, seccion 9.2).
    pub fn color(&self) -> (u32, bool) {
        let Picture::Vp9(f) = &self.frame else { return (0, false) };
        let m = match f.color_space {
            1 | 3 => 0,
            2 | 4 => 1,
            5 => 2,
            _ => u32::from(f.height >= 720),
        };
        (m, f.color_range == 1)
    }

    /// Filas para la memoria compartida: luma tal cual y croma entrelazada (NV12), sin el relleno
    /// de la derecha.
    pub fn rows(&self, chroma: bool, r: usize, line: &mut Vec<u8>, put: &mut dyn FnMut(&[u8])) {
        match &self.frame {
            Picture::Vp8(p) => vp8_rows(p, chroma, r, line, put),
            Picture::Vp9(f) => rows(f, chroma, r, line, put),
        }
    }
}

fn vp8_rows(p: &sillar_vp8::Picture, chroma: bool, r: usize, line: &mut Vec<u8>, put: &mut dyn FnMut(&[u8])) {
    if !chroma {
        if r < p.height {
            put(&p.y()[r * p.y_stride()..][..p.width]);
        }
        return;
    }
    if r >= p.height.div_ceil(2) {
        return;
    }
    let (at, width) = (r * p.uv_stride(), p.width.div_ceil(2));
    line.resize(width * 2, 0);
    sillar_media::yuv::interleave(&p.u()[at..][..width], &p.v()[at..][..width], line);
    put(line);
}

pub struct SoftVp9 {
    dec: vp9::Decoder,
    threads: usize,
    ready: VecDeque<SoftFrame>,
    /// Tamano que declara la pista hasta que sale el primer fotograma.
    size: (u32, u32),
}

fn unsupported(why: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, why)
}

/// Decodificador que rechaza en la cabecera (antes de reservar) cualquier fotograma, visible o
/// no, mayor que [`sillar_media::vp9::SOFTWARE_MAX`].
fn new_decoder(threads: usize) -> vp9::Decoder {
    let mut dec = vp9::Decoder::new();
    dec.set_threads(threads);
    let (big, small) = sillar_media::vp9::SOFTWARE_MAX;
    dec.set_max_size(big as usize, small as usize);
    dec
}

impl SoftVp9 {
    /// `width` x `height`: lo que declara la pista. Mas de lo que se decodifica por software es
    /// `Unsupported`.
    pub fn new(width: u32, height: u32) -> io::Result<SoftVp9> {
        if !sillar_media::vp9::software_ok(width, height) {
            return Err(unsupported("VP9 por software solo hasta 1080p"));
        }
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(MAX_THREADS);
        let dec = new_decoder(threads);
        Ok(SoftVp9 { dec, threads, ready: VecDeque::new(), size: (width, height) })
    }

    /// `false` si hay que sacar antes lo decodificado.
    pub fn push(&mut self, p: &Packet) -> io::Result<bool> {
        if self.ready.len() >= MAX_READY {
            return Ok(false);
        }
        let data = p.to_vec()?;
        let shown = self.dec.decode(&data).map_err(|e| match e {
            vp9::Error::Invalid(why) => io::Error::new(io::ErrorKind::InvalidData, why),
            vp9::Error::Unsupported(why) => unsupported(why),
        })?;
        if let Some(frame) = shown {
            let (w, h) = (frame.width as u32, frame.height as u32);
            if (frame.ss_x, frame.ss_y) != (1, 1) {
                return Err(unsupported("VP9 por software solo en 4:2:0"));
            }
            self.size = (w, h);
            self.ready.push_back(SoftFrame { time: p.time, duration: p.duration(), frame: Picture::Vp9(frame) });
        }
        Ok(true)
    }

    pub fn pull(&mut self) -> Option<SoftFrame> {
        self.ready.pop_front()
    }

    /// Salto: lo decodificado se tira y se empieza de cero (el siguiente paquete es clave).
    pub fn flush(&mut self) {
        self.ready.clear();
        self.dec = new_decoder(self.threads);
    }
}

/// [`SoftFrame::rows`] de un fotograma VP9.
fn rows(f: &vp9::Frame, chroma: bool, r: usize, line: &mut Vec<u8>, put: &mut dyn FnMut(&[u8])) {
    fn row(p: &vp9::Plane, r: usize) -> Option<&[u8]> {
        if r >= p.height {
            return None;
        }
        p.data.get(r * p.stride..r * p.stride + p.width)
    }
    if !chroma {
        if let Some(y) = row(&f.planes[0], r) {
            put(y);
        }
        return;
    }
    let (Some(u), Some(v)) = (row(&f.planes[1], r), row(&f.planes[2], r)) else { return };
    line.resize(u.len() * 2, 0);
    sillar_media::yuv::interleave(u, v, line);
    put(line);
}

pub struct SoftVp8 {
    dec: sillar_vp8::Decoder,
    ready: VecDeque<SoftFrame>,
    /// Tamano que declara la pista hasta que sale el primer fotograma.
    size: (u32, u32),
}

/// Decodificador que rechaza antes de reservar un fotograma de mas pixeles que
/// [`sillar_media::vp9::SOFTWARE_MAX`]; cada lado se mira en [`SoftVp8::push`].
fn new_vp8_decoder() -> sillar_vp8::Decoder {
    let (big, small) = sillar_media::vp9::SOFTWARE_MAX;
    sillar_vp8::Decoder::new(u64::from(big) * u64::from(small))
}

const VP8_TOO_LARGE: &str = "VP8 por software solo hasta 1080p";

impl SoftVp8 {
    /// Como [`SoftVp9::new`].
    pub fn new(width: u32, height: u32) -> io::Result<SoftVp8> {
        if !sillar_media::vp9::software_ok(width, height) {
            return Err(unsupported(VP8_TOO_LARGE));
        }
        Ok(SoftVp8 { dec: new_vp8_decoder(), ready: VecDeque::new(), size: (width, height) })
    }

    /// `false` si hay que sacar antes lo decodificado.
    pub fn push(&mut self, p: &Packet) -> io::Result<bool> {
        if self.ready.len() >= MAX_READY {
            return Ok(false);
        }
        let data = p.to_vec()?;
        // `dims` solo lee la cabecera de un fotograma clave, el unico que cambia de tamano.
        if sillar_vp8::dims(&data).is_ok_and(|(w, h)| !sillar_media::vp9::software_ok(w, h)) {
            return Err(unsupported(VP8_TOO_LARGE));
        }
        let shown = self.dec.decode(&data).map_err(|e| match e {
            sillar_vp8::Error::Unsupported(why) => unsupported(why),
            sillar_vp8::Error::TooLarge => unsupported(VP8_TOO_LARGE),
            e => io::Error::new(io::ErrorKind::InvalidData, e),
        })?;
        // Sin imagen: una referencia oculta, o el paquete vacio que repite la anterior.
        if let Some(picture) = shown {
            self.size = (picture.width as u32, picture.height as u32);
            self.ready.push_back(SoftFrame { time: p.time, duration: p.duration(), frame: Picture::Vp8(picture) });
        }
        Ok(true)
    }
}

/// El decodificador propio de una pista de video.
pub enum SoftVideo {
    Vp8(Box<SoftVp8>),
    Vp9(Box<SoftVp9>),
}

impl SoftVideo {
    /// De VP8 (`vp8`) o VP9, para una pista que declara `width` x `height`.
    pub fn new(vp8: bool, width: u32, height: u32) -> io::Result<SoftVideo> {
        Ok(if vp8 { SoftVideo::Vp8(Box::new(SoftVp8::new(width, height)?)) } else { SoftVideo::Vp9(Box::new(SoftVp9::new(width, height)?)) })
    }

    /// `false` si hay que sacar antes lo decodificado.
    pub fn push(&mut self, p: &Packet) -> io::Result<bool> {
        match self {
            SoftVideo::Vp8(d) => d.push(p),
            SoftVideo::Vp9(d) => d.push(p),
        }
    }

    pub fn pull(&mut self) -> Option<SoftFrame> {
        match self {
            SoftVideo::Vp8(d) => d.ready.pop_front(),
            SoftVideo::Vp9(d) => d.pull(),
        }
    }

    /// Salto: lo decodificado se tira y se empieza de cero (el siguiente paquete es clave).
    pub fn flush(&mut self) {
        match self {
            SoftVideo::Vp8(d) => {
                d.ready.clear();
                d.dec.reset();
            }
            SoftVideo::Vp9(d) => d.flush(),
        }
    }

    pub fn size(&self) -> (u32, u32) {
        match self {
            SoftVideo::Vp8(d) => d.size,
            SoftVideo::Vp9(d) => d.size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_vp8::by_hand;

    #[test]
    fn only_what_software_sustains() {
        assert!(SoftVp9::new(1920, 1080).is_ok());
        assert!(SoftVp9::new(1080, 1920).is_ok());
        for (w, h) in [(2560, 1440), (3840, 2160), (1921, 1080), (1920, 1089)] {
            assert_eq!(SoftVp9::new(w, h).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported), "{w}x{h}");
        }
    }

    /// Un fotograma clave de 3840x2160 en una pista que dijo 1080p: falla en su cabecera, sin
    /// reservar sus planos (la pista no puede pasar de lo que se sostiene por software).
    #[test]
    fn larger_frames_fail_in_the_header() {
        let mut bits: Vec<bool> = Vec::new();
        let mut put = |v: u32, n: u32| (0..n).rev().for_each(|i| bits.push((v >> i) & 1 == 1));
        put(2, 2);
        put(0, 2);
        put(0b0010, 4); // ni show_existing ni inter; show_frame; sin error_resilient
        put(0x49_83_42, 24);
        put(2, 3);
        put(0, 1);
        put(3839, 16);
        put(2159, 16);
        put(0, 1);
        let mut data = vec![0u8; bits.len().div_ceil(8) + 64];
        for (i, b) in bits.iter().enumerate() {
            if *b {
                data[i / 8] |= 0x80 >> (i % 8);
            }
        }
        let mut d = SoftVp9::new(1920, 1080).unwrap();
        let p = Packet::new(0, &data, 0, 1, true).unwrap();
        assert_eq!(d.push(&p).err().map(|e| e.to_string()), Some("fotograma mayor que el maximo pedido".to_string()));
        assert!(d.pull().is_none());
    }

    /// Luma tal cual y croma en NV12, sin el relleno de alineacion.
    #[test]
    fn rows_are_nv12_without_padding() {
        let mut f = vp9::Frame::new(6, 4, 1, 1);
        for (p, plane) in f.planes.iter_mut().enumerate() {
            for r in 0..plane.height {
                for c in 0..plane.width {
                    plane.data[r * plane.stride + c] = (p * 100 + r * 10 + c) as u8;
                }
            }
        }
        let mut line = Vec::new();
        let mut got = Vec::new();
        rows(&f, false, 3, &mut line, &mut |r| got.push(r.to_vec()));
        rows(&f, true, 1, &mut line, &mut |r| got.push(r.to_vec()));
        // Fuera del fotograma: nada.
        rows(&f, false, 4, &mut line, &mut |r| got.push(r.to_vec()));
        rows(&f, true, 2, &mut line, &mut |r| got.push(r.to_vec()));
        assert_eq!(got, [vec![30, 31, 32, 33, 34, 35], vec![110, 210, 111, 211, 112, 212]]);
    }

    #[test]
    fn vp8_comes_out_as_nv12_and_stays_within_what_software_sustains() {
        for (w, h) in [(1921, 1080), (16383, 16383)] {
            assert_eq!(SoftVp8::new(w, h).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported), "{w}x{h}");
        }
        let push = |d: &mut SoftVideo, data: &[u8], time| d.push(&Packet::new(0, data, time, 1, true).unwrap());
        let mut d = SoftVideo::new(true, 16, 16).unwrap();
        push(&mut d, &by_hand::key_frame(6, 4, [81, 90, 240]), 7).unwrap();
        let f = d.pull().unwrap();
        assert_eq!((f.time, f.size(), f.color(), d.size()), (7, (6, 4), (0, false), (6, 4)));
        let mut line = Vec::new();
        let mut got = Vec::new();
        for (chroma, r) in [(false, 3), (true, 1), (false, 4), (true, 2)] {
            f.rows(chroma, r, &mut line, &mut |row| got.push(row.to_vec()));
        }
        assert_eq!(got, [vec![81; 6], vec![90, 240, 90, 240, 90, 240]]);
        // Tras un salto hace falta un fotograma clave.
        d.flush();
        assert_eq!(push(&mut d, &by_hand::repeat_frame(6, 4), 8).err().map(|e| e.kind()), Some(io::ErrorKind::InvalidData));
        // Un fotograma clave mayor que el tope en una pista que dijo menos: falla en su cabecera.
        let mut huge = by_hand::key_frame(6, 4, [0, 0, 0]);
        huge[6..10].copy_from_slice(&[0xFF, 0x3F, 0xFF, 0x3F]);
        assert_eq!(push(&mut d, &huge, 9).err().map(|e| e.kind()), Some(io::ErrorKind::Unsupported));
        assert!(d.pull().is_none());
    }

    #[test]
    fn color_from_the_header() {
        let frame = |color_space, color_range, height| {
            let mut f = vp9::Frame::new(16, height, 1, 1);
            (f.color_space, f.color_range) = (color_space, color_range);
            SoftFrame { time: 0, duration: 0, frame: Picture::Vp9(Arc::new(f)) }.color()
        };
        assert_eq!(frame(1, 0, 1080), (0, false));
        assert_eq!(frame(2, 1, 360), (1, true));
        assert_eq!(frame(5, 0, 360), (2, false));
        // Sin decir (0): por el tamano, como Chrome.
        assert_eq!(frame(0, 0, 720), (1, false));
        assert_eq!(frame(0, 0, 480), (0, false));
    }
}
