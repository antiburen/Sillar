//! JPEG: baseline, extendido y progresivo (Huffman), todos los submuestreos, marcadores de
//! reinicio, escala de grises, YCbCr, RGB, CMYK/YCCK (Adobe), orientacion EXIF y
//! decodificacion reducida a 1/2, 1/4 y 1/8.

use crate::common::{Image, Limits, be16, orient_dest};
use crate::{Error, Format, Info, jpeg_simd};
use sillar_arch::simd::{Avx2, Sse41};
use std::sync::LazyLock;

pub(crate) const ZZ: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29,
    22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

#[derive(Clone)]
struct Huff {
    look: [u16; 512],
    maxcode: [i32; 18],
    mincode: [i32; 17],
    valptr: [usize; 17],
    vals: Vec<u8>,
}

impl Huff {
    fn build(counts: &[u8; 16], vals: &[u8]) -> Result<Huff, Error> {
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        if total > 256 || vals.len() < total {
            return Err(Error::Corrupt("DHT"));
        }
        let mut h = Huff { look: [0; 512], maxcode: [-1; 18], mincode: [0; 17], valptr: [0; 17], vals: vals[..total].to_vec() };
        let mut code = 0i32;
        let mut k = 0usize;
        for len in 1..=16usize {
            let n = counts[len - 1] as usize;
            h.valptr[len] = k;
            h.mincode[len] = code;
            for _ in 0..n {
                if len <= 9 {
                    let sh = 9 - len;
                    let base = (code as usize) << sh;
                    if base + (1 << sh) > 512 {
                        return Err(Error::Corrupt("DHT sobresuscrita"));
                    }
                    for e in &mut h.look[base..base + (1 << sh)] {
                        *e = ((len as u16) << 8) | h.vals[k] as u16;
                    }
                }
                code += 1;
                k += 1;
            }
            if code > (1 << len) {
                return Err(Error::Corrupt("DHT sobresuscrita"));
            }
            h.maxcode[len] = if n > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        Ok(h)
    }
}

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    acc: u64,
    n: u32,
    nreal: u32,
    fake: u32,
    marker: bool,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8], pos: usize) -> Self {
        Bits { d, pos, acc: 0, n: 0, nreal: 0, fake: 0, marker: false }
    }
    fn fill(&mut self) {
        while self.n <= 56 {
            let mut real = false;
            let mut b = 0u8;
            if !self.marker {
                match self.d.get(self.pos) {
                    None => self.marker = true,
                    Some(&0xff) => match self.d.get(self.pos + 1) {
                        Some(0) => {
                            b = 0xff;
                            self.pos += 2;
                            real = true;
                        }
                        Some(0xff) => {
                            self.pos += 1;
                            continue;
                        }
                        _ => self.marker = true,
                    },
                    Some(&x) => {
                        b = x;
                        self.pos += 1;
                        real = true;
                    }
                }
            }
            self.acc |= (b as u64) << (56 - self.n);
            self.n += 8;
            if real {
                self.nreal += 8;
            }
        }
    }
    #[inline]
    fn consume(&mut self, k: u32) {
        self.acc <<= k;
        self.n -= k;
        let r = k.min(self.nreal);
        self.nreal -= r;
        self.fake += k - r;
    }
    #[inline]
    fn take(&mut self, k: u32) -> u32 {
        if k == 0 {
            return 0;
        }
        if self.n < 32 {
            self.fill();
        }
        let v = (self.acc >> (64 - k)) as u32;
        self.consume(k);
        v
    }
    fn decode(&mut self, h: &Huff) -> Option<u8> {
        if self.n < 32 {
            self.fill();
        }
        let e = h.look[(self.acc >> 55) as usize];
        if e != 0 {
            self.consume((e >> 8) as u32);
            return Some(e as u8);
        }
        for len in 10..=16usize {
            let code = (self.acc >> (64 - len)) as i32;
            if h.maxcode[len] >= 0 && code <= h.maxcode[len] && code >= h.mincode[len] {
                let idx = h.valptr[len] + (code - h.mincode[len]) as usize;
                self.consume(len as u32);
                return h.vals.get(idx).copied();
            }
        }
        None
    }
    /// Pasa un simbolo AC y los bits de su valor sin leer el valor.
    #[inline]
    fn pass(&mut self, h: &Huff) -> Option<u8> {
        if self.n < 32 {
            self.fill();
        }
        let e = h.look[(self.acc >> 55) as usize];
        if e != 0 {
            let symbol = e as u8;
            self.consume(u32::from(e >> 8) + u32::from(symbol & 15));
            return Some(symbol);
        }
        let symbol = self.decode(h)?;
        self.take(u32::from(symbol & 15));
        Some(symbol)
    }
    /// Descarta los bits pendientes y busca el siguiente marcador RSTn; devuelve si lo hay.
    fn restart(&mut self) -> bool {
        self.acc = 0;
        self.n = 0;
        self.nreal = 0;
        self.fake = 0;
        self.marker = false;
        let mut p = self.pos;
        while p + 1 < self.d.len() {
            if self.d[p] == 0xff {
                let m = self.d[p + 1];
                if (0xd0..=0xd7).contains(&m) {
                    self.pos = p + 2;
                    return true;
                }
                if m != 0 && m != 0xff {
                    return false;
                }
            }
            p += 1;
        }
        false
    }
}

#[inline]
fn extend(v: u32, s: u32) -> i32 {
    if s == 0 {
        0
    } else if v < (1 << (s - 1)) {
        v as i32 - (1 << s) + 1
    } else {
        v as i32
    }
}

#[derive(Clone)]
struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    bw: usize,
    bh: usize,
    coef: Vec<i16>,
    q: [u16; 64],
    qlatched: bool,
    pred: i32,
    dc: usize,
    ac: usize,
}

#[derive(Clone)]
struct Frame {
    w: u32,
    h: u32,
    progressive: bool,
    comps: Vec<Comp>,
    hmax: usize,
    vmax: usize,
    mcux: usize,
    mcuy: usize,
}

#[derive(Default)]
struct Meta {
    orientation: u8,
    adobe: Option<u8>,
    jfif: bool,
}

fn parse_exif(seg: &[u8]) -> Option<u8> {
    let t = seg.strip_prefix(b"Exif\0\0")?;
    let le = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let r16 = |p: usize| -> Option<u32> {
        let b = [*t.get(p)?, *t.get(p + 1)?];
        Some(if le { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) } as u32)
    };
    let r32 = |p: usize| -> Option<u32> {
        let b = [*t.get(p)?, *t.get(p + 1)?, *t.get(p + 2)?, *t.get(p + 3)?];
        Some(if le { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) })
    };
    let ifd = r32(4)? as usize;
    let n = r16(ifd)? as usize;
    for i in 0..n.min(256) {
        let e = ifd + 2 + i * 12;
        if r16(e)? == 0x112 {
            let v = r16(e + 8)?;
            return if (1..=8).contains(&v) { Some(v as u8) } else { None };
        }
    }
    None
}

/// Dimensiones y orientacion: la del EXIF que haya antes del primer scan, como al decodificar.
/// Tras el SOF, lo que no se pueda leer deja la orientacion que hubiera.
fn sof_info(d: &[u8]) -> Result<(u32, u32, Meta), Error> {
    let mut meta = Meta { orientation: 1, ..Default::default() };
    let mut dims = None;
    let r = walk_to_sos(d, &mut meta, &mut dims);
    match (r, dims) {
        (Err(e @ Error::Unsupported(_)), _) | (Err(e), None) => Err(e),
        (_, Some((w, h))) => Ok((w, h, meta)),
        (Ok(()), None) => Err(Error::Corrupt("sin SOF")),
    }
}

/// Recorre los segmentos como `Dec::run`: lo que no es un marcador se salta (resincroniza).
fn walk_to_sos(d: &[u8], meta: &mut Meta, dims: &mut Option<(u32, u32)>) -> Result<(), Error> {
    let mut p = 2;
    loop {
        while p < d.len() && d[p] != 0xff {
            p += 1;
        }
        while d.get(p) == Some(&0xff) && d.get(p + 1) == Some(&0xff) {
            p += 1;
        }
        let m = *d.get(p + 1).ok_or(Error::Truncated)?;
        if m == 0 || m == 0xd8 || m == 0x01 || (0xd0..=0xd7).contains(&m) {
            p += 2;
            continue;
        }
        let len = be16(d, p + 2).ok_or(Error::Truncated)? as usize;
        if len < 2 {
            return Err(Error::Corrupt("longitud de segmento"));
        }
        let seg = &d[(p + 4).min(d.len())..(p + 2 + len).min(d.len())];
        match m {
            0xe1 => {
                if let Some(o) = parse_exif(seg) {
                    meta.orientation = o;
                }
            }
            0xc0..=0xc2 => {
                if seg.len() < 6 {
                    return Err(Error::Truncated);
                }
                if dims.is_none() {
                    *dims = Some((be16(seg, 3).unwrap_or(0), be16(seg, 1).unwrap_or(0)));
                }
            }
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => {
                return Err(Error::Unsupported("JPEG aritmetico, jerarquico o sin perdida"));
            }
            0xda | 0xd9 => return Ok(()),
            _ => {}
        }
        p += 2 + len;
    }
}

pub(crate) fn info(d: &[u8]) -> Result<Info, Error> {
    let (w, h, meta) = sof_info(d)?;
    if w == 0 || h == 0 {
        return Err(Error::Corrupt("dimensiones JPEG"));
    }
    let (w, h) = if meta.orientation >= 5 { (h, w) } else { (w, h) };
    Ok(Info { format: Format::Jpeg, width: w, height: h, has_alpha: false, animated: false, orientation: meta.orientation })
}

struct Dec<'a> {
    d: &'a [u8],
    limits: Limits,
    qt: [[u16; 64]; 4],
    dc: [Option<Huff>; 4],
    ac: [Option<Huff>; 4],
    ri: usize,
    frame: Option<Frame>,
    meta: Meta,
    complete: bool,
    scans: u32,
    eoi: bool,
    denom: usize,
    /// Salida por bandas; en un baseline de un solo scan se va llenando mientras se decodifica.
    out: Option<Out>,
    /// El unico scan ya se emitio: lo que venga detras se ignora.
    streamed: bool,
    /// Pixeles desde los que la salida por bandas va en otro hilo.
    pipe_from: u64,
}

/// El ultimo coeficiente, en orden de zigzag, que usa una IDCT de `side` puntos.
fn last_used(side: usize) -> usize {
    ZZ.iter().rposition(|&at| usize::from(at % 8) < side && usize::from(at / 8) < side).unwrap_or(0)
}

/// Las imagenes por debajo van en un solo hilo: crear otro no compensa.
const PIPE_MIN_PIXELS: u64 = 4_000_000;

/// Filas de MCU de coeficientes que se guardan de mas para que los dos hilos no se esperen.
const PIPE_SPARE: usize = 2;

/// Scans que se aceptan en una imagen, como Chrome; el siguiente hace fallar la decodificacion.
const MAX_SCANS: u32 = 99;

pub(crate) fn decode(d: &[u8], limits: &Limits, denom: u8) -> Result<Image, Error> {
    let pipe_from = if crate::decode_threads() > 1 { PIPE_MIN_PIXELS } else { u64::MAX };
    decode_piped(d, limits, denom, pipe_from)
}

fn decode_piped(d: &[u8], limits: &Limits, denom: u8, pipe_from: u64) -> Result<Image, Error> {
    let mut dec = Dec {
        d,
        limits: *limits,
        qt: [[1; 64]; 4],
        dc: [None, None, None, None],
        ac: [None, None, None, None],
        ri: 0,
        frame: None,
        meta: Meta { orientation: 1, ..Default::default() },
        complete: true,
        scans: 0,
        eoi: false,
        denom: denom as usize,
        out: None,
        streamed: false,
        pipe_from,
    };
    dec.run()?;
    dec.finish()
}

impl Dec<'_> {
    fn run(&mut self) -> Result<(), Error> {
        let d = self.d;
        let mut p = 2usize;
        loop {
            while p < d.len() && d[p] != 0xff {
                p += 1;
            }
            while d.get(p) == Some(&0xff) && d.get(p + 1) == Some(&0xff) {
                p += 1;
            }
            let Some(&m) = d.get(p + 1) else {
                self.complete = false;
                break;
            };
            if m == 0 || m == 0x01 || (0xd0..=0xd8).contains(&m) {
                p += 2;
                continue;
            }
            if m == 0xd9 {
                self.eoi = true;
                break;
            }
            let Some(len) = be16(d, p + 2).map(|l| l as usize) else {
                self.complete = false;
                break;
            };
            if len < 2 {
                if self.scans > 0 {
                    self.complete = false;
                    break;
                }
                return Err(Error::Corrupt("longitud de segmento"));
            }
            let seg_end = p + 2 + len;
            let seg = &d[(p + 4).min(d.len())..seg_end.min(d.len())];
            let short = seg_end > d.len();
            // Orientacion y color quedan fijados por lo visto antes del primer scan (como en
            // `info`), lo decodifique el camino que lo decodifique.
            let r = match m {
                0xe0 | 0xe1 | 0xee if self.scans > 0 => Ok(()),
                0xdb => self.dqt(seg),
                0xc4 => self.dht(seg),
                0xdd => {
                    self.ri = be16(seg, 0).unwrap_or(0) as usize;
                    Ok(())
                }
                0xe1 => {
                    if let Some(o) = parse_exif(seg) {
                        self.meta.orientation = o;
                    }
                    Ok(())
                }
                0xe0 => {
                    if seg.starts_with(b"JFIF") {
                        self.meta.jfif = true;
                    }
                    Ok(())
                }
                0xee => {
                    if seg.len() >= 12 && seg.starts_with(b"Adobe") {
                        self.meta.adobe = Some(seg[11]);
                    }
                    Ok(())
                }
                0xc0..=0xc2 => self.sof(m, seg),
                0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => Err(Error::Unsupported("JPEG aritmetico, jerarquico o sin perdida")),
                0xda if self.streamed => break,
                0xda => {
                    // Cada scan recorre la imagen entera: sin tope, un archivo pequeno con miles de scans cuesta
                    // un tiempo sin limite. Chrome (ProgressMonitor de su decodificador JPEG) falla la imagen
                    // entera al empezar el scan 100; medido: con 99 se pinta y con 100 no se pinta nada.
                    if self.scans >= MAX_SCANS {
                        return Err(Error::Corrupt("demasiados scans"));
                    }
                    if short {
                        self.complete = false;
                        break;
                    }
                    match self.scan(seg, seg_end) {
                        Ok(np) => {
                            p = np;
                            continue;
                        }
                        Err(e) => {
                            if self.scans == 0 {
                                return Err(e);
                            }
                            self.complete = false;
                            break;
                        }
                    }
                }
                _ => Ok(()),
            };
            if let Err(e) = r {
                if self.frame.is_some() && self.scans > 0 && !matches!(e, Error::Unsupported(_)) {
                    self.complete = false;
                    break;
                }
                return Err(e);
            }
            if short {
                self.complete = false;
                break;
            }
            p = seg_end;
        }
        if self.frame.is_none() || self.scans == 0 {
            return Err(Error::Truncated);
        }
        if !self.eoi && self.frame.as_ref().is_some_and(|f| f.progressive) {
            self.complete = false;
        }
        Ok(())
    }

    fn dqt(&mut self, mut s: &[u8]) -> Result<(), Error> {
        while !s.is_empty() {
            let (pq, tq) = (s[0] >> 4, (s[0] & 15) as usize);
            if tq > 3 || pq > 1 {
                return Err(Error::Corrupt("DQT"));
            }
            let sz = if pq == 0 { 64 } else { 128 };
            if s.len() < 1 + sz {
                return Err(Error::Corrupt("DQT corta"));
            }
            for i in 0..64 {
                let v = if pq == 0 { s[1 + i] as u16 } else { be16(s, 1 + 2 * i).unwrap_or(1) as u16 };
                self.qt[tq][ZZ[i] as usize] = v;
            }
            s = &s[1 + sz..];
        }
        Ok(())
    }

    fn dht(&mut self, mut s: &[u8]) -> Result<(), Error> {
        while s.len() >= 17 {
            let (tc, th) = (s[0] >> 4, (s[0] & 15) as usize);
            if tc > 1 || th > 3 {
                return Err(Error::Corrupt("DHT"));
            }
            let mut counts = [0u8; 16];
            counts.copy_from_slice(&s[1..17]);
            let n: usize = counts.iter().map(|&c| c as usize).sum();
            if s.len() < 17 + n {
                return Err(Error::Corrupt("DHT corta"));
            }
            let h = Huff::build(&counts, &s[17..17 + n])?;
            if tc == 0 {
                self.dc[th] = Some(h);
            } else {
                self.ac[th] = Some(h);
            }
            s = &s[17 + n..];
        }
        Ok(())
    }

    fn sof(&mut self, m: u8, s: &[u8]) -> Result<(), Error> {
        if self.frame.is_some() {
            return Err(Error::Corrupt("SOF repetido"));
        }
        if s.len() < 6 || s[0] != 8 {
            return Err(Error::Unsupported("precision JPEG"));
        }
        let (h, w, n) = (be16(s, 1).unwrap_or(0), be16(s, 3).unwrap_or(0), s[5] as usize);
        if w == 0 || h == 0 {
            return Err(Error::Corrupt("dimensiones JPEG"));
        }
        if !matches!(n, 1 | 3 | 4) || s.len() < 6 + 3 * n {
            return Err(Error::Unsupported("numero de componentes"));
        }
        self.limits.check(w, h)?;
        let mut comps = Vec::new();
        let (mut hmax, mut vmax) = (1, 1);
        for i in 0..n {
            let (id, hv, tq) = (s[6 + 3 * i], s[7 + 3 * i], (s[8 + 3 * i] & 3) as usize);
            let (ch, cv) = ((hv >> 4) as usize, (hv & 15) as usize);
            if !(1..=4).contains(&ch) || !(1..=4).contains(&cv) {
                return Err(Error::Corrupt("factores de muestreo"));
            }
            hmax = hmax.max(ch);
            vmax = vmax.max(cv);
            comps.push(Comp { id, h: ch, v: cv, tq, bw: 0, bh: 0, coef: Vec::new(), q: [1; 64], qlatched: false, pred: 0, dc: 0, ac: 0 });
        }
        let mcux = (w as usize).div_ceil(8 * hmax);
        let mcuy = (h as usize).div_ceil(8 * vmax);
        for c in &mut comps {
            c.bw = mcux * c.h;
            c.bh = mcuy * c.v;
        }
        // Los coeficientes se reservan en el primer scan, cuando se sabe si hay que guardarlos.
        self.frame = Some(Frame { w, h, progressive: m == 0xc2, comps, hmax, vmax, mcux, mcuy });
        Ok(())
    }

    /// Decodifica un scan; devuelve la posicion tras sus datos.
    fn scan(&mut self, hdr: &[u8], data_start: usize) -> Result<usize, Error> {
        let Some(f) = self.frame.as_mut() else { return Err(Error::Corrupt("SOS sin SOF")) };
        let n = *hdr.first().ok_or(Error::Corrupt("SOS"))? as usize;
        if n == 0 || n > 4 || hdr.len() < 1 + 2 * n + 3 {
            return Err(Error::Corrupt("SOS"));
        }
        let mut idx = Vec::new();
        for i in 0..n {
            let (cid, t) = (hdr[1 + 2 * i], hdr[2 + 2 * i]);
            let ci = f.comps.iter().position(|c| c.id == cid).ok_or(Error::Corrupt("componente de SOS"))?;
            if idx.contains(&ci) {
                return Err(Error::Corrupt("componente repetido"));
            }
            f.comps[ci].dc = (t >> 4) as usize & 3;
            f.comps[ci].ac = (t & 15) as usize & 3;
            if !f.comps[ci].qlatched {
                f.comps[ci].q = self.qt[f.comps[ci].tq];
                f.comps[ci].qlatched = true;
            }
            idx.push(ci);
        }
        let (mut ss, mut se, ahl) = (hdr[1 + 2 * n] as usize, hdr[2 + 2 * n] as usize, hdr[3 + 2 * n]);
        let (ah, al) = ((ahl >> 4) as u32, (ahl & 15) as u32);
        let prog = f.progressive;
        if !prog {
            ss = 0;
            se = 63;
        } else if ss > se || se > 63 || al > 13 || (ss == 0 && se != 0) || (ss > 0 && n != 1) {
            return Err(Error::Corrupt("parametros de scan progresivo"));
        }
        if f.comps[0].coef.is_empty() {
            // Un baseline cuyo primer scan lleva todos los componentes esta completo con el: se
            // decodifica por filas de MCU guardando solo los coeficientes de una (como libjpeg).
            // Si no, hacen falta los de toda la imagen (2 bytes por muestra) hasta el ultimo scan.
            // Lo que se reserva (muestras de los coeficientes guardados y los anillos de muestras,
            // que la salida usa por los dos caminos) cuenta contra `max_bytes`.
            let stream = !prog && idx.len() == f.comps.len();
            let kept = |c: &Comp| if stream { c.v } else { c.bh } * c.bw * 64;
            let samples: u64 = f.comps.iter().map(|c| kept(c) as u64).sum();
            let rings: u64 = f.comps.iter().map(|c| ring_bytes(f, c, 8 / self.denom) as u64).sum();
            if samples.saturating_add(rings) > self.limits.max_bytes {
                return Err(Error::TooLarge);
            }
            for i in 0..f.comps.len() {
                let n = kept(&f.comps[i]);
                f.comps[i].coef = vec![0i16; n];
            }
            if stream {
                self.out = Some(Out::new(f, &self.meta, self.denom, true));
            }
        }
        // Con otro hilo hacen falta unas filas de coeficientes mas; si no caben, en uno solo.
        let pipe = idx.len() > 1 && u64::from(f.w) * u64::from(f.h) >= self.pipe_from && {
            let row: u64 = f.comps.iter().map(|c| (c.v * c.bw * 64) as u64).sum();
            let rings: u64 = f.comps.iter().map(|c| ring_bytes(f, c, 8 / self.denom) as u64).sum();
            (row * (1 + PIPE_SPARE as u64)).saturating_add(rings) <= self.limits.max_bytes
        };
        let mut br = Bits::new(self.d, data_start);
        // Al decodificar reducida, los AC que la IDCT no mira se leen y se tiran.
        let mut used = [63; 4];
        for (last, c) in used.iter_mut().zip(&f.comps) {
            *last = last_used(idct_side(f, c, 8 / self.denom));
        }
        let piped = match self.out.as_mut() {
            Some(out) if pipe => {
                let tables = (&self.dc, &self.ac);
                decode_piped_scan(&mut br, f, &idx, tables, self.ri, used, out)
            }
            _ => None,
        };
        let ok = match self.out.as_mut() {
            Some(out) => {
                let single = idx.len() == 1;
                let v = f.comps[idx[0]].v;
                let mut row_done = |f: &mut Frame, uy: usize| {
                    if !single {
                        out.advance(f, uy + 1);
                    } else if (uy + 1) % v == 0 {
                        out.advance(f, (uy + 1) / v);
                    }
                };
                let ok = match piped {
                    Some(ok) => ok,
                    None => decode_scan(&mut br, f, &idx, &self.dc, &self.ac, self.ri, used, ss, se, ah, al, prog, &mut row_done),
                };
                // Lo que falte (si se corto) sale con los coeficientes que hubiera.
                out.advance(f, f.mcuy);
                self.streamed = true;
                ok
            }
            None => decode_scan(&mut br, f, &idx, &self.dc, &self.ac, self.ri, used, ss, se, ah, al, prog, &mut |_, _| {}),
        };
        self.scans += 1;
        if !ok {
            self.complete = false;
        }
        Ok(br.pos.min(self.d.len()))
    }

    fn finish(mut self) -> Result<Image, Error> {
        let mut f = self.frame.take().ok_or(Error::Truncated)?;
        let mut out = match self.out.take() {
            Some(out) => out,
            None => {
                let mut out = Out::new(&f, &self.meta, self.denom, false);
                let rows = f.mcuy;
                out.advance(&mut f, rows);
                out
            }
        };
        let (w, h) = if (5..=8).contains(&out.orientation) { (out.oh, out.ow) } else { (out.ow, out.oh) };
        Ok(Image { width: w as u32, height: h as u32, rgba: std::mem::take(&mut out.rgba), complete: self.complete, gamma: None })
    }
}

/// Lado de la IDCT de un componente: como libjpeg, los submuestreados usan una IDCT mayor para no
/// tener que ampliar.
fn idct_side(f: &Frame, c: &Comp, n: usize) -> usize {
    let mut ss = n;
    while ss < 8 && (f.hmax * n) % (c.h * ss * 2) == 0 && (f.vmax * n) % (c.v * ss * 2) == 0 {
        ss *= 2;
    }
    ss
}

/// Bytes del anillo de muestras de un componente (tres filas de MCU).
fn ring_bytes(f: &Frame, c: &Comp, n: usize) -> usize {
    let ss = idct_side(f, c, n);
    c.bw * ss * 3 * c.v * ss
}

/// Las muestras de un componente de tres filas de MCU (la anterior, la que se emite y la
/// siguiente, que hace falta para el submuestreo suave), en anillo.
struct Ring {
    buf: Vec<u8>,
    stride: usize,
    rows: usize,
    /// Lado de la IDCT del componente.
    ss: usize,
    cw: usize,
    ch: usize,
    ratio: Ratio,
}

/// Salida por bandas: IDCT de cada fila de MCU, ampliacion y color hasta el RGBA, ya orientado.
/// Ni planos de la imagen entera ni copia para orientarla.
struct Out {
    n: usize,
    ow: usize,
    oh: usize,
    mode: Mode,
    orientation: u8,
    /// Los coeficientes son los de una sola fila de MCU y se ponen a cero tras usarlos.
    stream: bool,
    rings: Vec<Ring>,
    rows: Vec<Vec<u8>>,
    scratch: Vec<Vec<u16>>,
    line: Vec<u8>,
    rgba: Vec<u8>,
    idct_done: usize,
    out_done: usize,
    cpu: Cpu,
}

impl Out {
    fn new(f: &Frame, meta: &Meta, denom: usize, stream: bool) -> Out {
        let n = 8 / denom;
        let (w, h) = (f.w as usize, f.h as usize);
        let (ow, oh) = (w.div_ceil(denom), h.div_ceil(denom));
        let mut rings = Vec::new();
        for c in &f.comps {
            let ss = idct_side(f, c, n);
            let stride = c.bw * ss;
            let rows = 3 * c.v * ss;
            let (nh, dh, nv, dv) = (f.hmax * n, c.h * ss, f.vmax * n, c.v * ss);
            rings.push(Ring {
                buf: vec![0u8; ring_bytes(f, c, n)],
                stride,
                rows,
                ss,
                cw: (ow * c.h * ss).div_ceil(f.hmax * n),
                ch: (oh * c.v * ss).div_ceil(f.vmax * n),
                ratio: Ratio { hx: nh / dh, vy: nv / dv, odd: nh % dh != 0 || nv % dv != 0, fancy: n > 1, hv: (dh, dv, nh, nv) },
            });
        }
        let ncomp = f.comps.len();
        let ids: Vec<u8> = f.comps.iter().map(|c| c.id).collect();
        let mode = match ncomp {
            1 => Mode::Gray,
            3 => {
                if meta.adobe == Some(0) || (!meta.jfif && meta.adobe.is_none() && ids == *b"RGB") {
                    Mode::Rgb
                } else {
                    Mode::Ycc
                }
            }
            _ => match meta.adobe {
                Some(2) => Mode::Ycck,
                Some(_) => Mode::CmykInv,
                None => Mode::Cmyk,
            },
        };
        Out {
            n,
            ow,
            oh,
            mode,
            orientation: meta.orientation,
            stream,
            rings,
            rows: vec![vec![0u8; ow]; ncomp],
            scratch: vec![Vec::new(); ncomp],
            line: Vec::new(),
            rgba: vec![0u8; ow * oh * 4],
            idct_done: 0,
            out_done: 0,
            cpu: Cpu::detect(),
        }
    }

    /// Hace la IDCT hasta tener `upto` filas de MCU y emite las que ya tienen la siguiente (o
    /// todas, al llegar a la ultima).
    fn advance(&mut self, f: &mut Frame, upto: usize) {
        while self.idct_done < upto.min(f.mcuy) {
            self.idct_row(f, self.idct_done);
            self.idct_done += 1;
            while self.out_done + 1 < self.idct_done {
                self.emit(f, self.out_done);
                self.out_done += 1;
            }
        }
        if self.idct_done == f.mcuy {
            while self.out_done < f.mcuy {
                self.emit(f, self.out_done);
                self.out_done += 1;
            }
        }
    }

    fn idct_row(&mut self, f: &mut Frame, m: usize) {
        let mut out = [0u8; 64];
        for (c, r) in f.comps.iter_mut().zip(&mut self.rings) {
            let stored = c.coef.len() / (c.bw * 64);
            let ss = r.ss;
            for by in m * c.v..(m + 1) * c.v {
                for bx in 0..c.bw {
                    let b = &c.coef[((by % stored) * c.bw + bx) * 64..][..64];
                    idct(b, &c.q, ss, self.cpu, &mut out);
                    // Las filas de un bloque van seguidas en el anillo. Con el ancho fijo, cada
                    // una es una copia de 8 bytes y no una llamada.
                    let at = ((by * ss) % r.rows) * r.stride + bx * ss;
                    if ss == 8 {
                        for (y, row) in out.as_chunks::<8>().0.iter().enumerate() {
                            if let Some(to) = r.buf[at + y * r.stride..].first_chunk_mut::<8>() {
                                *to = *row;
                            }
                        }
                    } else {
                        for y in 0..ss {
                            r.buf[at + y * r.stride..][..ss].copy_from_slice(&out[y * ss..y * ss + ss]);
                        }
                    }
                }
            }
            if self.stream {
                c.coef.fill(0);
            }
        }
    }

    fn emit(&mut self, f: &Frame, m: usize) {
        let per = f.vmax * self.n;
        let ow = self.ow;
        for y in m * per..((m + 1) * per).min(self.oh) {
            let mut rows: [&[u8]; 4] = [&[]; 4];
            for (((r, out), scratch), row) in self.rings.iter().zip(&mut self.rows).zip(&mut self.scratch).zip(&mut rows) {
                *row = upsample_row(r, y, out, scratch);
            }
            if !(2..=8).contains(&self.orientation) {
                convert_row(self.mode, &rows, &mut self.rgba[y * ow * 4..(y + 1) * ow * 4]);
                continue;
            }
            self.line.resize(ow * 4, 0);
            convert_row(self.mode, &rows, &mut self.line);
            let nw = if self.orientation >= 5 { self.oh } else { ow };
            for x in 0..ow {
                let (dx, dy) = orient_dest(self.orientation, x, y, ow, self.oh);
                let d = (dy * nw + dx) * 4;
                self.rgba[d..d + 4].copy_from_slice(&self.line[x * 4..x * 4 + 4]);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Mode {
    Gray,
    Rgb,
    Ycc,
    Ycck,
    Cmyk,
    CmykInv,
}

struct Ratio {
    hx: usize,
    vy: usize,
    odd: bool,
    fancy: bool,
    hv: (usize, usize, usize, usize),
}

/// Fila `y` de la salida de un componente: la del anillo tal cual si no hay que ampliarla, o la que
/// se escribe en `out`, ampliada desde sus muestras (filas absolutas, en el anillo).
fn upsample_row<'a>(ring: &'a Ring, y: usize, out: &'a mut [u8], scratch: &mut Vec<u16>) -> &'a [u8] {
    let (stride, r) = (ring.stride, &ring.ratio);
    let ch = ring.ch.max(1);
    let cw = ring.cw.max(1).min(stride);
    let row = |i: usize| &ring.buf[(i.min(ch - 1) % ring.rows) * stride..][..cw];
    if r.odd {
        let (h, v, hm, vm) = r.hv;
        let src = row(y * v / vm);
        for (x, o) in out.iter_mut().enumerate() {
            *o = src[(x * h / hm).min(src.len() - 1)];
        }
        return out;
    }
    match (r.hx, r.vy) {
        (1, 1) => {
            let s = row(y);
            if let Some(s) = s.get(..out.len()) {
                return s;
            }
            for (x, o) in out.iter_mut().enumerate() {
                *o = s[x.min(s.len() - 1)];
            }
        }
        (2, 2) if r.fancy => {
            let i = y / 2;
            let near = row(i);
            let far = if y % 2 == 0 { row(i.saturating_sub(1)) } else { row(i + 1) };
            scratch.clear();
            scratch.extend(near.iter().zip(far).map(|(&a, &b)| 3 * u16::from(a) + u16::from(b)));
            double_row::<8, 7, 4>(scratch, out);
        }
        (2, 1) if r.fancy => {
            scratch.clear();
            scratch.extend(row(y).iter().map(|&a| u16::from(a)));
            double_row::<1, 2, 2>(scratch, out);
        }
        (1, 2) if r.fancy => {
            let i = y / 2;
            let (near, far, bias) = if y % 2 == 0 { (row(i), row(i.saturating_sub(1)), 1) } else { (row(i), row(i + 1), 2) };
            let n = out.len().min(near.len());
            let (body, tail) = out.split_at_mut(n);
            for ((o, &a), &b) in body.iter_mut().zip(near).zip(far) {
                *o = ((3 * u16::from(a) + u16::from(b) + bias) >> 2) as u8;
            }
            tail.fill(body.last().copied().unwrap_or(0));
        }
        (hx, vy) => {
            let s = row(y / vy);
            for (x, o) in out.iter_mut().enumerate() {
                *o = s[(x / hx).min(s.len() - 1)];
            }
        }
    }
    out
}

/// Ampliacion suave al doble en horizontal de `t` (las muestras, o su suma en vertical): cada
/// salida es tres partes de la muestra mas cercana y una de la siguiente hacia ese lado, que en los
/// bordes es ella misma.
fn double_row<const LEFT: u16, const RIGHT: u16, const SHIFT: u32>(t: &[u16], out: &mut [u8]) {
    let n = t.len();
    let mix = |near: u16, next: u16, bias: u16| ((3 * near + next + bias) >> SHIFT) as u8;
    // Las parejas con vecina a los dos lados van de corrido; las demas, de una en una.
    let (pairs, _) = out.as_chunks_mut::<2>();
    let inner = n.saturating_sub(2).min(pairs.len().saturating_sub(1));
    if inner > 0 {
        let around = t[..inner].iter().zip(&t[1..=inner]).zip(&t[2..inner + 2]);
        for (p, ((&prev, &cur), &next)) in pairs[1..=inner].iter_mut().zip(around) {
            *p = [mix(cur, prev, LEFT), mix(cur, next, RIGHT)];
        }
    }
    let done = 2..2 + 2 * inner;
    for (x, o) in out.iter_mut().enumerate() {
        if done.contains(&x) {
            continue;
        }
        let i = (x / 2).min(n - 1);
        *o = if x % 2 == 0 { mix(t[i], t[i.saturating_sub(1)], LEFT) } else { mix(t[i], t[(i + 1).min(n - 1)], RIGHT) };
    }
}

#[inline]
fn clamp(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Un pixel RGBA opaco.
#[inline(always)]
fn opaque(r: u8, g: u8, b: u8) -> [u8; 4] {
    (u32::from(r) | u32::from(g) << 8 | u32::from(b) << 16 | 0xff00_0000).to_le_bytes()
}

// De YCbCr a RGB en coma fija de 16 bits. Los factores (1.402, 0.344 y 0.714, 1.772) van
// repartidos en una parte entera y un resto que cabe en 16 bits: asi casi todo es cuenta de 16 bits
// y el compilador lo hace de varios pixeles a la vez (`ycc_row`). `u` y `v` son Cb y Cr menos 128.

/// (a * k + 32768) >> 16, con la parte alta del producto de 16 bits.
#[inline(always)]
fn part(a: i16, k: i16) -> i16 {
    (((i32::from(2 * a) * i32::from(k)) >> 16) as i16 + 1) >> 1
}

#[inline(always)]
fn red(y: u8, v: i16) -> u8 {
    (i16::from(y) + v + part(v, 26345)).clamp(0, 255) as u8
}

#[inline(always)]
fn green(y: u8, u: i16, v: i16) -> u8 {
    let both = ((i32::from(u) * 22554 - i32::from(v) * 18734 + 32768) >> 16) as i16;
    (i16::from(y) - v - both).clamp(0, 255) as u8
}

#[inline(always)]
fn blue(y: u8, u: i16) -> u8 {
    (i16::from(y) + 2 * u + part(u, -14942)).clamp(0, 255) as u8
}

#[inline(always)]
fn ycc(y: u8, cb: u8, cr: u8) -> (u8, u8, u8) {
    let (u, v) = (i16::from(cb) - 128, i16::from(cr) - 128);
    (red(y, v), green(y, u, v), blue(y, u))
}

/// Pixeles que `ycc_row` convierte de una tanda.
const BLOCK: usize = 64;

/// `ycc` sobre una tanda. Un bucle por paso: con todo junto el compilador no lo vectoriza.
#[inline(always)]
fn ycc_block(y: &[u8; BLOCK], cb: &[u8; BLOCK], cr: &[u8; BLOCK], out: &mut [[u8; 4]; BLOCK]) {
    let (mut u, mut v) = ([0i16; BLOCK], [0i16; BLOCK]);
    for i in 0..BLOCK {
        u[i] = i16::from(cb[i]) - 128;
        v[i] = i16::from(cr[i]) - 128;
    }
    let (mut r, mut g, mut b) = ([0u8; BLOCK], [0u8; BLOCK], [0u8; BLOCK]);
    for i in 0..BLOCK {
        r[i] = red(y[i], v[i]);
    }
    for i in 0..BLOCK {
        g[i] = green(y[i], u[i], v[i]);
    }
    for i in 0..BLOCK {
        b[i] = blue(y[i], u[i]);
    }
    for i in 0..BLOCK {
        out[i] = opaque(r[i], g[i], b[i]);
    }
}

/// Una fila de YCbCr a RGBA. El final que no llena una tanda se rellena y pasa por la misma cuenta.
#[inline(always)]
fn ycc_row(y: &[u8], cb: &[u8], cr: &[u8], out: &mut [[u8; 4]]) {
    let w = out.len();
    let (blocks, rest) = out.as_chunks_mut::<BLOCK>();
    let (y, y_rest) = y[..w].as_chunks::<BLOCK>();
    let (cb, cb_rest) = cb[..w].as_chunks::<BLOCK>();
    let (cr, cr_rest) = cr[..w].as_chunks::<BLOCK>();
    for (((out, y), cb), cr) in blocks.iter_mut().zip(y).zip(cb).zip(cr) {
        ycc_block(y, cb, cr, out);
    }
    if !rest.is_empty() {
        let pad = |from: &[u8]| {
            let mut to = [0u8; BLOCK];
            to[..from.len()].copy_from_slice(from);
            to
        };
        let mut last = [[0u8; 4]; BLOCK];
        ycc_block(&pad(y_rest), &pad(cb_rest), &pad(cr_rest), &mut last);
        rest.copy_from_slice(&last[..rest.len()]);
    }
}

fn mul255(a: u8, k: u8) -> u8 {
    ((a as u32 * k as u32 + 127) / 255) as u8
}

fn convert_row(mode: Mode, rows: &[&[u8]; 4], o: &mut [u8]) {
    let (out, _) = o.as_chunks_mut::<4>();
    let w = out.len();
    // Un bucle por modo, con las filas ya recortadas: sin comprobaciones ni ramas por pixel.
    macro_rules! each {
        (|$a:ident| $rgb:expr) => {
            for (o, &$a) in out.iter_mut().zip(&rows[0][..w]) {
                let (r, g, b) = $rgb;
                *o = opaque(r, g, b);
            }
        };
        (|$a:ident, $b:ident, $c:ident| $rgb:expr) => {
            for (((o, &$a), &$b), &$c) in out.iter_mut().zip(&rows[0][..w]).zip(&rows[1][..w]).zip(&rows[2][..w]) {
                let (r, g, b) = $rgb;
                *o = opaque(r, g, b);
            }
        };
        (|$a:ident, $b:ident, $c:ident, $d:ident| $rgb:expr) => {
            for ((((o, &$a), &$b), &$c), &$d) in out.iter_mut().zip(&rows[0][..w]).zip(&rows[1][..w]).zip(&rows[2][..w]).zip(&rows[3][..w]) {
                let (r, g, b) = $rgb;
                *o = opaque(r, g, b);
            }
        };
    }
    match mode {
        Mode::Gray => each!(|y| (y, y, y)),
        Mode::Rgb => each!(|r, g, b| (r, g, b)),
        Mode::Ycc => ycc_row(&rows[0][..w], &rows[1][..w], &rows[2][..w], out),
        Mode::Ycck => each!(|y, cb, cr, k| {
            let (r, g, b) = ycc(y, cb, cr);
            (mul255(r, k), mul255(g, k), mul255(b, k))
        }),
        Mode::CmykInv => each!(|c, m, y, k| (mul255(c, k), mul255(m, k), mul255(y, k))),
        Mode::Cmyk => each!(|c, m, y, k| (mul255(255 - c, 255 - k), mul255(255 - m, 255 - k), mul255(255 - y, 255 - k))),
    }
}

// ---------------------------------------------------------------- IDCT

/// Con que instrucciones se hace la IDCT.
#[derive(Clone, Copy, Debug)]
enum Cpu {
    Avx2(Avx2),
    Sse41(Sse41),
    Portable,
}

impl Cpu {
    fn detect() -> Cpu {
        match (Avx2::detect(), Sse41::detect()) {
            (Some(t), _) => Cpu::Avx2(t),
            (None, Some(t)) => Cpu::Sse41(t),
            (None, None) => Cpu::Portable,
        }
    }
}

fn idct(b: &[i16], q: &[u16; 64], n: usize, cpu: Cpu, out: &mut [u8; 64]) {
    match n {
        8 => idct8(b, q, cpu, out),
        4 => idct_reduced::<4>(b, q, &BASIS[2], out),
        2 => idct_reduced::<2>(b, q, &BASIS[1], out),
        _ => idct_reduced::<1>(b, q, &BASIS[0], out),
    }
}

/// Los cosenos de las IDCT de 1, 2 y 4 puntos: `BASIS[i][u][x]` es la frecuencia `u` en la muestra
/// `x`, con la escala de la de 8.
static BASIS: LazyLock<[[[f32; 4]; 4]; 3]> = LazyLock::new(|| {
    let mut basis = [[[0f32; 4]; 4]; 3];
    for (i, m) in basis.iter_mut().enumerate() {
        let n = 1usize << i;
        for (u, row) in m.iter_mut().enumerate().take(n) {
            let a = if u == 0 { 0.353_553_4 } else { 0.5 };
            for (x, e) in row.iter_mut().enumerate().take(n) {
                *e = a * (((2 * x + 1) * u) as f32 * std::f32::consts::PI / (2 * n) as f32).cos();
            }
        }
    }
    basis
});

/// Reducida: solo la esquina NxN de coeficientes, IDCT de N puntos. Las muestras van por dentro
/// para calcular varias a la vez sin cambiar el orden de las sumas de cada una.
fn idct_reduced<const N: usize>(b: &[i16], q: &[u16; 64], m: &[[f32; 4]; 4], out: &mut [u8; 64]) {
    let mut tmp = [[0f32; N]; N];
    for (v, t) in tmp.iter_mut().enumerate() {
        for u in 0..N {
            let c = (i32::from(b[v * 8 + u]) * i32::from(q[v * 8 + u])) as f32;
            for x in 0..N {
                t[x] += m[u][x] * c;
            }
        }
    }
    for y in 0..N {
        let mut s = [0f32; N];
        for v in 0..N {
            for x in 0..N {
                s[x] += m[v][y] * tmp[v][x];
            }
        }
        // La conversion trunca y satura: lo mismo que redondear hacia abajo y recortar.
        for x in 0..N {
            out[y * N + x] = (s[x] + 128.5) as u8;
        }
    }
}

pub(crate) const fn f2f(x: f32) -> i32 {
    (x * 4096.0 + 0.5) as i32
}

struct Idct1 {
    x: [i32; 4],
    t: [i32; 4],
}

#[inline(always)]
fn idct_1d(s: [i32; 8]) -> Idct1 {
    let (p2, p3) = (s[2], s[6]);
    let p1 = p2.wrapping_add(p3).wrapping_mul(f2f(0.541_196_1));
    let t2 = p1.wrapping_add(p3.wrapping_mul(f2f(-1.847_759)));
    let t3 = p1.wrapping_add(p2.wrapping_mul(f2f(0.765_366_9)));
    let (p2, p3) = (s[0], s[4]);
    let t0 = p2.wrapping_add(p3).wrapping_mul(4096);
    let t1 = p2.wrapping_sub(p3).wrapping_mul(4096);
    let x = [t0.wrapping_add(t3), t1.wrapping_add(t2), t1.wrapping_sub(t2), t0.wrapping_sub(t3)];
    let (mut t0, mut t1, mut t2, mut t3) = (s[7], s[5], s[3], s[1]);
    let mut p3 = t0.wrapping_add(t2);
    let mut p4 = t1.wrapping_add(t3);
    let p1 = t0.wrapping_add(t3);
    let p2 = t1.wrapping_add(t2);
    let p5 = p3.wrapping_add(p4).wrapping_mul(f2f(1.175_875_6));
    t0 = t0.wrapping_mul(f2f(0.298_631_34));
    t1 = t1.wrapping_mul(f2f(2.053_12));
    t2 = t2.wrapping_mul(f2f(3.072_711));
    t3 = t3.wrapping_mul(f2f(1.501_321_1));
    let p1 = p5.wrapping_add(p1.wrapping_mul(f2f(-0.899_976_2)));
    let p2 = p5.wrapping_add(p2.wrapping_mul(f2f(-2.562_915_4)));
    p3 = p3.wrapping_mul(f2f(-1.961_570_6));
    p4 = p4.wrapping_mul(f2f(-0.390_180_64));
    t3 = t3.wrapping_add(p1).wrapping_add(p4);
    t2 = t2.wrapping_add(p2).wrapping_add(p3);
    t1 = t1.wrapping_add(p2).wrapping_add(p4);
    t0 = t0.wrapping_add(p1).wrapping_add(p3);
    Idct1 { x, t: [t3, t2, t1, t0] }
}

/// Lo que se suma antes de la ultima division: el redondeo y el 128 que centra las muestras.
const LAST_BIAS: i32 = 65536 + (128 << 17);

/// La IDCT de 8x8. Casi todos los bloques de color de una foto, y los de sus zonas lisas, solo
/// tienen la DC: salen de una vez, con la misma cuenta. Los demas van por `jpeg_simd` si la CPU
/// tiene AVX2 o SSE4.1 y por `idct8_scalar` si no.
fn idct8(b: &[i16], q: &[u16; 64], cpu: Cpu, out: &mut [u8; 64]) {
    let Some(b) = b.first_chunk::<64>() else { return };
    if b[1..].iter().fold(0, |any, &v| any | v) == 0 {
        let dc = (i32::from(b[0]) * i32::from(q[0])) << 2;
        out.fill(clamp(dc.wrapping_mul(4096).wrapping_add(LAST_BIAS) >> 17));
        return;
    }
    match cpu {
        Cpu::Avx2(t) => jpeg_simd::idct8(t, b, q, out),
        Cpu::Sse41(t) => jpeg_simd::idct8_sse(t, b, q, out),
        Cpu::Portable => idct8_scalar(b, q, out),
    }
}

/// Columna a columna y fila a fila. Es la referencia de `jpeg_simd::idct8`.
fn idct8_scalar(b: &[i16; 64], q: &[u16; 64], out: &mut [u8; 64]) {
    let mut v = [0i32; 64];
    for c in 0..8 {
        let mut s = [0i32; 8];
        for r in 0..8 {
            s[r] = i32::from(b[r * 8 + c]) * i32::from(q[r * 8 + c]);
        }
        if s[1..].iter().all(|&z| z == 0) {
            let dc = s[0] << 2;
            for r in 0..8 {
                v[r * 8 + c] = dc;
            }
            continue;
        }
        let o = idct_1d(s);
        for k in 0..4 {
            let x = o.x[k].wrapping_add(512);
            v[k * 8 + c] = x.wrapping_add(o.t[k]) >> 10;
            v[(7 - k) * 8 + c] = x.wrapping_sub(o.t[k]) >> 10;
        }
    }
    for r in 0..8 {
        let mut s = [0i32; 8];
        s.copy_from_slice(&v[r * 8..r * 8 + 8]);
        let o = idct_1d(s);
        for k in 0..4 {
            let x = o.x[k].wrapping_add(LAST_BIAS);
            out[r * 8 + k] = clamp(x.wrapping_add(o.t[k]) >> 17);
            out[r * 8 + 7 - k] = clamp(x.wrapping_sub(o.t[k]) >> 17);
        }
    }
}

// ---------------------------------------------------------------- scans

/// Decodifica un scan. Devuelve `false` si termino antes de tiempo (truncado o corrupto).
#[allow(clippy::too_many_arguments)]
fn decode_scan(
    br: &mut Bits,
    f: &mut Frame,
    idx: &[usize],
    dct: &[Option<Huff>; 4],
    act: &[Option<Huff>; 4],
    ri: usize,
    used: [usize; 4],
    ss: usize,
    se: usize,
    ah: u32,
    al: u32,
    prog: bool,
    row_done: &mut dyn FnMut(&mut Frame, usize),
) -> bool {
    for &ci in idx {
        f.comps[ci].pred = 0;
    }
    let mut eobrun = 0u32;
    let single = idx.len() == 1;
    let (total_units, sw) = if single {
        let c = &f.comps[idx[0]];
        let cw = (f.w as usize * c.h).div_ceil(f.hmax).div_ceil(8);
        let chh = (f.h as usize * c.v).div_ceil(f.vmax).div_ceil(8);
        (cw * chh, cw)
    } else {
        (f.mcux * f.mcuy, f.mcux)
    };
    let mut since_restart = 0usize;
    for unit in 0..total_units {
        if ri > 0 && since_restart == ri {
            if !br.restart() {
                return false;
            }
            for &ci in idx {
                f.comps[ci].pred = 0;
            }
            eobrun = 0;
            since_restart = 0;
        }
        since_restart += 1;
        let (ux, uy) = (unit % sw, unit / sw);
        for &ci in idx {
            let c = &mut f.comps[ci];
            let stored = c.coef.len() / (c.bw * 64);
            let (bwn, bhn) = if single { (1, 1) } else { (c.h, c.v) };
            for by in 0..bhn {
                for bx in 0..bwn {
                    let (x, y) = if single { (ux, uy) } else { (ux * c.h + bx, uy * c.v + by) };
                    if x >= c.bw || y >= c.bh {
                        continue;
                    }
                    let off = ((y % stored) * c.bw + x) * 64;
                    let blk = &mut c.coef[off..off + 64];
                    let dc = dct[c.dc].as_ref();
                    let ac = act[c.ac].as_ref();
                    let ok = if !prog {
                        block_seq(br, blk, dc, ac, &mut c.pred, used[ci])
                    } else if ss == 0 {
                        if ah == 0 { block_dc_first(br, blk, dc, &mut c.pred, al) } else { block_dc_refine(br, blk, al) }
                    } else if ah == 0 {
                        block_ac_first(br, blk, ac, ss, se, al, &mut eobrun)
                    } else {
                        block_ac_refine(br, blk, ac, ss, se, al, &mut eobrun)
                    };
                    if !ok || br.fake > 0 {
                        return false;
                    }
                }
            }
        }
        if ux + 1 == sw {
            row_done(f, uy);
        }
    }
    true
}

/// El scan unico de un baseline, con la IDCT, la ampliacion y el color en otro hilo: este decodifica
/// Huffman y le pasa cada fila de MCU de coeficientes, que vuelve a cero para llenarla otra vez.
/// `None` si no se pudo crear el hilo, sin haber leido nada.
fn decode_piped_scan(
    br: &mut Bits,
    f: &mut Frame,
    idx: &[usize],
    (dc, ac): (&[Option<Huff>; 4], &[Option<Huff>; 4]),
    ri: usize,
    used: [usize; 4],
    out: &mut Out,
) -> Option<bool> {
    let rows_of = |f: &mut Frame| f.comps.iter_mut().map(|c| std::mem::take(&mut c.coef)).collect::<Vec<_>>();
    let put = |f: &mut Frame, rows: Vec<Vec<i16>>| f.comps.iter_mut().zip(rows).for_each(|(c, row)| c.coef = row);
    let mut far = f.clone();
    // La copia no necesita coeficientes propios: son los primeros de repuesto.
    let spare = rows_of(&mut far);
    std::thread::scope(|scope| {
        let (full_tx, full_rx) = std::sync::mpsc::channel::<(Vec<Vec<i16>>, usize)>();
        let (free_tx, free_rx) = std::sync::mpsc::channel::<Vec<Vec<i16>>>();
        let back = free_tx.clone();
        std::thread::Builder::new()
            .name("jpeg".into())
            .spawn_scoped(scope, move || {
                for (rows, upto) in full_rx {
                    put(&mut far, rows);
                    out.advance(&mut far, upto);
                    // La salida las deja a cero. Al acabar el scan ya nadie las espera, pero las filas
                    // que queden en el canal hay que sacarlas igual.
                    let _ = back.send(rows_of(&mut far));
                }
            })
            .ok()?;
        for _ in 1..PIPE_SPARE {
            free_tx.send(spare.iter().map(|row| vec![0i16; row.len()]).collect()).ok()?;
        }
        free_tx.send(spare).ok()?;
        drop(free_tx);
        let mut row_done = |f: &mut Frame, uy: usize| {
            // Sin respuesta, el otro hilo ha muerto: el scope lo propaga al cerrar.
            if let Ok(free) = free_rx.recv() {
                let rows = rows_of(f);
                put(f, free);
                let _ = full_tx.send((rows, uy + 1));
            }
        };
        Some(decode_scan(br, f, idx, dc, ac, ri, used, 0, 63, 0, 0, false, &mut row_done))
    })
}

/// Un bloque entero. De los AC solo se guardan los `last` primeros del zigzag.
fn block_seq(br: &mut Bits, blk: &mut [i16], dc: Option<&Huff>, ac: Option<&Huff>, pred: &mut i32, last: usize) -> bool {
    let (Some(dc), Some(ac)) = (dc, ac) else { return false };
    let Some(t) = br.decode(dc) else { return false };
    if t > 16 {
        return false;
    }
    let diff = extend(br.take(t as u32), t as u32);
    *pred = pred.wrapping_add(diff);
    blk[0] = *pred as i16;
    let mut k = 1;
    while k < 64 && k <= last {
        let Some(rs) = br.decode(ac) else { return false };
        let (r, s) = ((rs >> 4) as usize, (rs & 15) as u32);
        if s == 0 {
            if r != 15 {
                return true;
            }
            k += 16;
            continue;
        }
        k += r;
        if k > 63 {
            return false;
        }
        let bits = br.take(s);
        if k <= last {
            blk[ZZ[k] as usize] = extend(bits, s) as i16;
        }
        k += 1;
    }
    // Lo que queda no lo mira nadie: basta con saber cuanto ocupa.
    while k < 64 {
        let Some(rs) = br.pass(ac) else { return false };
        let (r, s) = ((rs >> 4) as usize, rs & 15);
        if s == 0 {
            if r != 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += r;
        if k > 63 {
            return false;
        }
        k += 1;
    }
    true
}

fn block_dc_first(br: &mut Bits, blk: &mut [i16], dc: Option<&Huff>, pred: &mut i32, al: u32) -> bool {
    let Some(dc) = dc else { return false };
    let Some(t) = br.decode(dc) else { return false };
    if t > 16 {
        return false;
    }
    let diff = extend(br.take(t as u32), t as u32);
    *pred = pred.wrapping_add(diff);
    blk[0] = (*pred << al) as i16;
    true
}

fn block_dc_refine(br: &mut Bits, blk: &mut [i16], al: u32) -> bool {
    if br.take(1) != 0 {
        blk[0] |= 1 << al;
    }
    true
}

fn block_ac_first(br: &mut Bits, blk: &mut [i16], ac: Option<&Huff>, ss: usize, se: usize, al: u32, eobrun: &mut u32) -> bool {
    if *eobrun > 0 {
        *eobrun -= 1;
        return true;
    }
    let Some(ac) = ac else { return false };
    let mut k = ss;
    while k <= se {
        let Some(rs) = br.decode(ac) else { return false };
        let (r, s) = ((rs >> 4) as usize, (rs & 15) as u32);
        if s == 0 {
            if r < 15 {
                *eobrun = (1 << r) - 1;
                if r > 0 {
                    *eobrun += br.take(r as u32);
                }
                break;
            }
            k += 16;
            continue;
        }
        k += r;
        if k > 63 {
            return false;
        }
        blk[ZZ[k] as usize] = (extend(br.take(s), s) << al) as i16;
        k += 1;
    }
    true
}

fn block_ac_refine(br: &mut Bits, blk: &mut [i16], ac: Option<&Huff>, ss: usize, se: usize, al: u32, eobrun: &mut u32) -> bool {
    let p1 = 1i32 << al;
    let m1 = -1i32 << al;
    let mut k = ss;
    let refine = |br: &mut Bits, c: &mut i16| {
        if br.take(1) != 0 && (*c as i32 & p1) == 0 {
            *c = (*c as i32 + if *c >= 0 { p1 } else { m1 }) as i16;
        }
    };
    if *eobrun == 0 {
        let Some(ac) = ac else { return false };
        while k <= se {
            let Some(rs) = br.decode(ac) else { return false };
            let (mut r, s) = ((rs >> 4) as i32, (rs & 15) as u32);
            let mut val = 0i32;
            if s != 0 {
                if s != 1 {
                    return false;
                }
                val = if br.take(1) != 0 { p1 } else { m1 };
            } else if r != 15 {
                *eobrun = 1 << r;
                if r > 0 {
                    *eobrun += br.take(r as u32);
                }
                break;
            }
            while k <= se {
                let c = &mut blk[ZZ[k] as usize];
                if *c != 0 {
                    refine(br, c);
                } else {
                    r -= 1;
                    if r < 0 {
                        break;
                    }
                }
                k += 1;
            }
            if val != 0 && k <= se {
                blk[ZZ[k] as usize] = val as i16;
            }
            k += 1;
            if br.fake > 0 {
                return false;
            }
        }
    }
    if *eobrun > 0 {
        while k <= se {
            let c = &mut blk[ZZ[k] as usize];
            if *c != 0 {
                refine(br, c);
            }
            k += 1;
        }
        *eobrun -= 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_are_read_the_same_with_stuffing_and_markers() {
        let mut seed = 3u64;
        let mut noise = move || {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            (seed >> 32) as u32
        };
        for round in 0..3000u32 {
            // Muchos FF: rellenados con 00, repetidos y, a veces, un marcador o el final.
            let data: Vec<u8> = (0..noise() % 60).map(|_| [0xff, 0x00, 0xff, 0x00, 0xd9, 0x5a, 0x80, 0x01, 0x7f][noise() as usize % 9]).collect();
            // Lo que hay de verdad, byte a byte.
            let (mut real, mut at) = (Vec::new(), 0);
            while let Some(&b) = data.get(at) {
                match (b, data.get(at + 1)) {
                    (0xff, Some(0)) => at += 2,
                    (0xff, Some(0xff)) => {
                        at += 1;
                        continue;
                    }
                    (0xff, _) => break,
                    _ => at += 1,
                }
                real.push(b);
            }
            let mut br = Bits::new(&data, 0);
            let mut read = 0usize;
            while read < real.len() * 8 + 40 {
                let k = noise() % 17;
                let want = (read..read + k as usize).fold(0u32, |v, i| v << 1 | u32::from(real.get(i / 8).is_some_and(|b| b & (0x80 >> (i % 8)) != 0)));
                assert_eq!(br.take(k), want, "vuelta {round}, bit {read}: {data:?}");
                read += k as usize;
                assert_eq!(br.fake as usize, read.saturating_sub(real.len() * 8), "vuelta {round}: {data:?}");
            }
        }
    }

    #[test]
    fn passing_a_symbol_reads_as_much_as_decoding_it() {
        // Un codigo de cada largo (0, 10, 110...) y dos de 16: con muchos unos salen los que no
        // caben en la tabla de consulta.
        let mut counts = [1u8; 16];
        counts[15] = 2;
        let symbols: Vec<u8> = (0..17u8).map(|i| i.wrapping_mul(37)).collect();
        let h = Huff::build(&counts, &symbols).unwrap();
        let mut seed = 4u64;
        let mut long = 0;
        for round in 0..3000u32 {
            // Muchos unos, que llevan a los codigos largos; cada FF con su 00, para que no sea
            // un marcador.
            let data: Vec<u8> = (0..48)
                .flat_map(|_| {
                    seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                    let r = (seed >> 32) as u32;
                    let byte = if r % 2 == 0 { 0xff } else { (r >> 8) as u8 };
                    std::iter::once(byte).chain((byte == 0xff).then_some(0))
                })
                .collect();
            let (mut a, mut b) = (Bits::new(&data, 0), Bits::new(&data, 0));
            for _ in 0..80 {
                let passed = a.pass(&h);
                let decoded = b.decode(&h);
                if let Some(symbol) = decoded {
                    b.take(u32::from(symbol & 15));
                }
                // Lo que se ve: el simbolo, los bits que vienen despues y los que se pasaron del final.
                assert_eq!((passed, a.take(7), a.fake), (decoded, b.take(7), b.fake), "vuelta {round}: {data:?}");
                if decoded.is_none() {
                    break;
                }
                long += usize::from(symbols.iter().position(|&s| Some(s) == decoded) >= Some(9));
            }
        }
        assert!(long > 1000, "{long}");
    }

    #[test]
    fn a_second_thread_gives_the_same_image_whole_or_broken() {
        let mut seed = 11u64;
        let mut noise = move || {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            (seed >> 32) as u32
        };
        let lim = Limits::default();
        let both = |d: &[u8], lim: &Limits, denom: u8| {
            let one = decode_piped(d, lim, denom, u64::MAX).map(|i| (i.width, i.height, i.rgba, i.complete));
            let two = decode_piped(d, lim, denom, 0).map(|i| (i.width, i.height, i.rgba, i.complete));
            assert!(one == two, "{denom}: {d:?}");
        };
        for round in 0..400u32 {
            let (w, h) = (1 + noise() % 90, 1 + noise() % 90);
            let rgba: Vec<u8> = (0..w * h * 4).map(|i| if i % 4 == 3 { 255 } else { noise() as u8 }).collect();
            let mut d = crate::encode_jpeg(w, h, &rgba, crate::PixelFormat::Straight, 0.8).unwrap();
            let denom = [1, 2, 4, 8][round as usize / 4 % 4];
            both(&d, &lim, denom);
            // Cortado, o con bytes cambiados detras de la cabecera.
            if round % 2 == 0 {
                d.truncate(noise() as usize % d.len());
            } else {
                for _ in 0..1 + noise() % 4 {
                    let at = d.len() / 2 + noise() as usize % (d.len() / 2);
                    d[at] = [0xff, 0xd9, 0xd0, noise() as u8][noise() as usize % 4];
                }
            }
            both(&d, &lim, denom);
            // Sin sitio para las filas de mas: el mismo resultado o el mismo error.
            both(&d, &Limits { max_bytes: u64::from(noise() % 100_000), ..lim }, denom);
        }
    }

    #[test]
    fn the_fast_idcts_match_the_scalar_one() {
        let avx2 = Avx2::detect().map_or(Cpu::Portable, Cpu::Avx2);
        let sse41 = Sse41::detect().map_or(Cpu::Portable, Cpu::Sse41);
        let mut seed = 1u64;
        let mut noise = move || {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            (seed >> 32) as u32
        };
        // Bloques llenos, casi vacios, con columnas sin AC y con solo la DC, con valores corrientes
        // y con los mas grandes que puede traer un archivo.
        for round in 0..72_000u32 {
            let (rows, cols) = [(1, 1), (4, 4), (4, 8), (8, 4), (8, 8), (2, 3)][round as usize % 6];
            let keep = [1, 2, 8][round as usize / 6 % 3];
            let loud = round % 7 == 0;
            let mut b = [0i16; 64];
            let mut q = [0u16; 64];
            for k in 0..64 {
                let r = noise();
                if k / 8 < rows && k % 8 < cols && r % keep == 0 {
                    b[k] = if loud { [i16::MIN, i16::MAX, -32767, 1][(r >> 8) as usize % 4] } else { ((r >> 8) % 401) as i16 - 200 };
                }
                q[k] = if loud { [u16::MAX, 32768, 1, 0][(r >> 16) as usize % 4] } else { (r >> 16) as u16 % 255 + 1 };
            }
            let mut plain = [0u8; 64];
            idct8_scalar(&b, &q, &mut plain);
            // Sin SIMD se compara el atajo; con ella, tambien las de `jpeg_simd`.
            for with in [Cpu::Portable, sse41, avx2] {
                let mut fast = [1u8; 64];
                idct8(&b, &q, with, &mut fast);
                assert_eq!(plain, fast, "vuelta {round}, {with:?}: {b:?} {q:?}");
            }
        }
    }

    #[test]
    fn colour_matches_the_plain_formula_for_every_input() {
        let clip = |v: i32| v.clamp(0, 255) as u8;
        let luma: Vec<u8> = (0..=255u8).collect();
        let mut out = vec![[0u8; 4]; 256];
        for cb in 0..=255u8 {
            for cr in 0..=255u8 {
                let (u, v) = (i32::from(cb) - 128, i32::from(cr) - 128);
                let (r, g, b) = ((91881 * v + 32768) >> 16, (22554 * u + 46802 * v + 32768) >> 16, (116130 * u + 32768) >> 16);
                // Por filas (tandas enteras) y, al final de cada una, de uno en uno.
                ycc_row(&luma, &[cb; 256], &[cr; 256], &mut out);
                for (y, &got) in out.iter().enumerate() {
                    let l = y as i32;
                    assert_eq!(got, [clip(l + r), clip(l - g), clip(l + b), 255], "{y} {cb} {cr}");
                }
                let y = cb ^ cr;
                let l = i32::from(y);
                assert_eq!(ycc(y, cb, cr), (clip(l + r), clip(l - g), clip(l + b)), "{y} {cb} {cr}");
            }
        }
    }

    #[test]
    fn a_colour_row_of_any_width_stays_in_its_width() {
        let row: Vec<u8> = (0..200).map(|i| (i * 7) as u8).collect();
        for w in 0..200 {
            let mut out = vec![[9u8; 4]; w];
            ycc_row(&row, &row[..], &row, &mut out);
            for (i, &got) in out.iter().enumerate() {
                let (r, g, b) = ycc(row[i], row[i], row[i]);
                assert_eq!(got, [r, g, b, 255], "ancho {w}, pixel {i}");
            }
        }
    }

    #[test]
    fn doubling_a_row_matches_doing_it_pixel_by_pixel() {
        // Todos los anchos pequenos, con salidas mas cortas, justas y mas largas que el doble.
        fn check<const LEFT: u16, const RIGHT: u16, const SHIFT: u32>(t: &[u16], len: usize) {
            let mut out = vec![0u8; len];
            double_row::<LEFT, RIGHT, SHIFT>(t, &mut out);
            let n = t.len();
            for (x, &got) in out.iter().enumerate() {
                let i = (x / 2).min(n - 1);
                let (next, bias) = if x % 2 == 0 { (t[i.saturating_sub(1)], LEFT) } else { (t[(i + 1).min(n - 1)], RIGHT) };
                assert_eq!(got, ((3 * t[i] + next + bias) >> SHIFT) as u8, "ancho {n}, salida {len}, x {x}");
            }
        }
        for n in 1..40usize {
            let sums: Vec<u16> = (0..n).map(|i| (i * 397 % 1021) as u16).collect();
            let samples: Vec<u16> = sums.iter().map(|&v| v % 256).collect();
            for len in 0..=2 * n + 5 {
                check::<8, 7, 4>(&sums, len);
                check::<1, 2, 2>(&samples, len);
            }
        }
    }
}
