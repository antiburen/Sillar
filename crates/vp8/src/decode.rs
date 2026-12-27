//! Los macrobloques de un fotograma, en orden de barrido: modos, coeficientes, prediccion, residuo y,
//! al final, el filtro de bucle.

use sillar_arch::simd::Ssse3;

use crate::boolean::Bool;
use crate::coeffs::read_coefs;
use crate::filter::{MbFilter, Settings, filter_row};
use crate::frame::{Frame, Plane};
use crate::header::{Carried, Header};
use crate::intra::{predict_block, predict4};
use crate::mc;
use crate::modes::{Around, B_PRED, INTRA, Mb, Mv, SPLIT_MV, ZERO_MV, read_inter, read_key};
use crate::tables::{AC_Q, DC_Q};
use crate::transform::{add_block, inv_wht};

/// Memoria de trabajo, de un tamano de imagen.
pub(crate) struct Work {
    mbw: usize,
    mbh: usize,
    /// Los macrobloques con una fila encima y una columna a cada lado, que quedan como "fuera".
    mbs: Vec<Mb>,
    filters: Vec<MbFilter>,
    above_nz: Vec<[u8; 9]>,
}

impl Work {
    pub(crate) fn new(mbw: usize, mbh: usize) -> Work {
        Work { mbw, mbh, mbs: vec![Mb::default(); (mbw + 2) * (mbh + 1)], filters: vec![MbFilter::default(); mbw * mbh], above_nz: vec![[0; 9]; mbw] }
    }
}

/// Un fotograma por decodificar.
pub(crate) struct FrameDecode<'a> {
    /// Un fotograma suelto, que puede estar cortado y filtra como libwebp; si no, uno de un video.
    pub(crate) still: bool,
    pub(crate) header: &'a Header,
    pub(crate) carried: &'a Carried,
    pub(crate) version: u8,
    /// Ultimo, dorado y alternativo; `None` en un fotograma clave.
    pub(crate) references: Option<[&'a Frame; 3]>,
}

/// Coeficientes de un macrobloque: 16 bloques de luma y 4 de cada color.
type Coefs = [[i16; 16]; 24];

/// El residuo de un macrobloque y, un bit por bloque, cuales suman algo y cuales tienen mas que el DC.
struct Residue {
    coefs: Coefs,
    any: u32,
    full: u32,
}

impl Residue {
    /// Anota el bloque `i`, leido hasta la posicion `n` de los coeficientes.
    fn note(&mut self, i: usize, n: usize) {
        let full = u32::from(n > 1) << i;
        self.full |= full;
        self.any |= full | u32::from(self.coefs[i][0] != 0) << i;
    }

    /// Suma el bloque `i` en `dst[base..]`.
    #[inline]
    fn add(&self, i: usize, dst: &mut [u8], stride: usize, base: usize, simd: Option<Ssse3>) {
        if self.any >> i & 1 != 0 {
            add_block(&self.coefs[i], dst, stride, base, self.full >> i & 1 != 0, simd);
        }
    }
}

impl FrameDecode<'_> {
    /// Decodifica en `frame`. En un fotograma suelto se para donde se acaban los datos y devuelve las
    /// filas de macrobloques completas; en video sigue con ceros, como la referencia.
    pub(crate) fn decode(&self, br: &mut Bool, tokens: &mut [Bool], frame: &mut Frame, segments: &mut [u8], work: &mut Work) -> usize {
        let (mbw, mbh) = (work.mbw, work.mbh);
        let simd = Ssse3::detect();
        let stride = mbw + 2;
        let still = self.still;
        let header = self.header;
        let seg = &self.carried.seg;
        let deltas = &self.carried.deltas;
        let quants = self.quantizers();
        frame.y.intra_edges();
        frame.u.intra_edges();
        frame.v.intra_edges();
        for m in &mut work.mbs {
            *m = Mb::default();
        }
        work.above_nz.fill([0; 9]);
        let mut done = 0;
        // El filtro va una fila por detras: la prediccion intra ve los pixeles sin filtrar y la fila aun esta a mano.
        let set = (header.level != 0).then(|| Settings { sharpness: header.sharpness, simple: header.simple, key: self.references.is_none() });
        let mut residue = Residue { coefs: [[0; 16]; 24], any: 0, full: 0 };
        'rows: for my in 0..mbh {
            let mut left_nz = [0u8; 9];
            let partition = my % tokens.len();
            for mx in 0..mbw {
                let at = (my + 1) * stride + mx + 1;
                let index = my * mbw + mx;
                // Como libvpx: sin mapa nuevo, un fotograma clave pone cada macrobloque en el segmento 0 y uno
                // inter conserva el que tenia, aunque entre medias la segmentacion haya estado apagada.
                match header.segment_map {
                    Some(p) => segments[index] = if br.get(p[0]) { 2 + br.bit(p[2]) } else { br.bit(p[1]) } as u8,
                    None if self.references.is_none() => segments[index] = 0,
                    None => {}
                }
                let segment = if seg.enabled { segments[index] as usize & 3 } else { 0 };
                let skip = header.skip_prob.is_some_and(|p| br.get(p));
                let around = Around { above: work.mbs[at - stride], left: work.mbs[at - 1], above_left: work.mbs[at - stride - 1], mx, my, mbw, mbh };
                let mb = if self.references.is_some() { read_inter(br, &around, header, self.carried) } else { read_key(br, &around) };
                work.mbs[at] = mb;
                if still && br.eof() {
                    break 'rows;
                }
                let has_y2 = mb.mode != B_PRED && mb.mode != SPLIT_MV;
                let above_nz = &mut work.above_nz[mx];
                let mut some = false;
                if !skip {
                    residue.coefs.fill([0; 16]);
                    (residue.any, residue.full) = (0, 0);
                    let q = &quants[segment];
                    let t = &mut tokens[partition];
                    let probs = &self.carried.probs.coeff;
                    let mut dc = [0i16; 16];
                    if has_y2 {
                        let ctx = (above_nz[8] + left_nz[8]) as usize;
                        let mut y2 = [0i16; 16];
                        let n = read_coefs(t, probs, 1, ctx, 0, q[2], q[3], &mut y2);
                        above_nz[8] = (n > 0) as u8;
                        left_nz[8] = above_nz[8];
                        if n > 0 {
                            some = !still;
                            inv_wht(&y2, &mut dc);
                        }
                    }
                    let (ty, first) = if has_y2 { (0, 1) } else { (3, 0) };
                    for i in 0..24 {
                        let block = &mut residue.coefs[i];
                        // Contextos: luma 0..4, U 4..6 y V 6..8, por columna arriba y por fila a la izquierda.
                        let (a, l, ty, first, dcq, acq) = match i {
                            0..16 => (i % 4, i / 4, ty, first, q[0], q[1]),
                            _ => {
                                let c = i - 16;
                                (4 + (c / 4) * 2 + c % 2, 4 + (c / 4) * 2 + (c % 4) / 2, 2, 0, q[4], q[5])
                            }
                        };
                        let ctx = (above_nz[a] + left_nz[l]) as usize;
                        let n = read_coefs(t, probs, ty, ctx, first, dcq, acq, block);
                        above_nz[a] = (n > first) as u8;
                        left_nz[l] = above_nz[a];
                        if i < 16 && has_y2 {
                            block[0] = dc[i];
                        }
                        // En un fotograma suelto cuenta como libwebp; en video, cualquier simbolo leido.
                        some |= if still { n > 1 || block[0] != 0 } else { n > first };
                        residue.note(i, n);
                    }
                    if still && t.eof() {
                        break 'rows;
                    }
                } else {
                    above_nz[..8].fill(0);
                    left_nz[..8].fill(0);
                    if has_y2 {
                        above_nz[8] = 0;
                        left_nz[8] = 0;
                    }
                }
                let added = (!skip).then_some(&residue);
                match &self.references {
                    Some(r) if mb.reference != INTRA => self.inter(&mb, r[(mb.reference - 1) as usize], frame, mx, my),
                    _ => intra(&mb, frame, mx, my, added, simd),
                }
                if mb.reference != INTRA
                    && let Some(c) = added
                {
                    add_all(c, frame, mx, my, simd);
                }
                // Nivel del filtro de este macrobloque (seccion 9.6).
                let mut level = match (seg.enabled, seg.absolute) {
                    (false, _) => header.level,
                    (true, true) => seg.lf[segment],
                    (true, false) => header.level + seg.lf[segment],
                };
                if !still {
                    level = level.clamp(0, 63);
                }
                if deltas.enabled {
                    level += deltas.refs[mb.reference as usize & 3];
                    if mb.reference != INTRA {
                        level += deltas.modes[match mb.mode {
                            ZERO_MV => 1,
                            SPLIT_MV => 3,
                            _ => 2,
                        }];
                    } else if mb.mode == B_PRED {
                        level += deltas.modes[0];
                    }
                }
                work.filters[index] = MbFilter { level: level.clamp(0, 63) as u8, inner: !has_y2 || some };
            }
            // Para la prediccion de la fila siguiente: a la derecha de la imagen se repite el filo.
            let last = frame.y.at(mbw * 16 - 1, my * 16 + 15);
            let v = frame.y.buf[last];
            frame.y.buf[last + 1..last + 5].fill(v);
            done = my + 1;
            if let Some(set) = &set
                && my > 0
            {
                filter_row(set, &work.filters, mbw, my - 1, frame, simd);
            }
        }
        if let Some(set) = &set
            && done > 0
        {
            filter_row(set, &work.filters, mbw, done - 1, frame, simd);
        }
        done
    }

    /// Los seis cuantizadores de cada segmento (secciones 9.6 y 14.1).
    fn quantizers(&self) -> [[i32; 6]; 4] {
        let seg = &self.carried.seg;
        let (qi, qd) = (self.header.qi, self.header.qd);
        std::array::from_fn(|s| {
            let base = match (seg.enabled, seg.absolute) {
                (false, _) => qi,
                (true, true) => seg.q[s],
                (true, false) => qi + seg.q[s],
            };
            let c = |v: i32| v.clamp(0, 127) as usize;
            [
                DC_Q[c(base + qd[0])] as i32,
                AC_Q[c(base)] as i32,
                DC_Q[c(base + qd[1])] as i32 * 2,
                (AC_Q[c(base + qd[2])] as i32 * 155 / 100).max(8),
                (DC_Q[c(base + qd[3])] as i32).min(132),
                AC_Q[c(base + qd[4])] as i32,
            ]
        })
    }

    /// La prediccion de un macrobloque desde un fotograma anterior.
    fn inter(&self, mb: &Mb, from: &Frame, frame: &mut Frame, mx: usize, my: usize) {
        // Las versiones 4 a 7 estan reservadas y, como libvpx, se tratan como la 0 (FFmpeg las hace bilineales).
        let simd = Ssse3::detect();
        let bilinear = matches!(self.version, 1..=3);
        let whole_chroma = self.version == 3;
        let (x, y) = (mx * 16, my * 16);
        // Los octavos de pixel de color de la suma de cuatro vectores en cuartos (seccion 18.1).
        let chroma = |sum: i32| {
            let v = (sum.abs() + 2) / 4 * sum.signum();
            if whole_chroma { v & !7 } else { v }
        };
        if mb.mode != SPLIT_MV {
            let mv = mb.mvs[0];
            mc::predict(&mut frame.y, &from.y, x, y, 16, 16, mv.c as i32 * 2, mv.r as i32 * 2, bilinear, simd);
            let (dx, dy) = (chroma(mv.c as i32 * 4), chroma(mv.r as i32 * 4));
            for (dst, src) in [(&mut frame.u, &from.u), (&mut frame.v, &from.v)] {
                mc::predict(dst, src, mx * 8, my * 8, 8, 8, dx, dy, bilinear, simd);
            }
            return;
        }
        let e8 = |mv: Mv| (mv.c as i32 * 2, mv.r as i32 * 2);
        for quad in 0..4 {
            let (qx, qy) = (quad % 2, quad / 2);
            let first = qy * 8 + qx * 2;
            let mvs = [mb.mvs[first], mb.mvs[first + 1], mb.mvs[first + 4], mb.mvs[first + 5]];
            if mvs.iter().all(|&m| m == mvs[0]) {
                let (dx, dy) = e8(mvs[0]);
                mc::predict(&mut frame.y, &from.y, x + qx * 8, y + qy * 8, 8, 8, dx, dy, bilinear, simd);
            } else {
                for (i, &m) in mvs.iter().enumerate() {
                    let (dx, dy) = e8(m);
                    mc::predict(&mut frame.y, &from.y, x + qx * 8 + (i % 2) * 4, y + qy * 8 + (i / 2) * 4, 4, 4, dx, dy, bilinear, simd);
                }
            }
            let dx = chroma(mvs.iter().map(|m| m.c as i32).sum());
            let dy = chroma(mvs.iter().map(|m| m.r as i32).sum());
            for (dst, src) in [(&mut frame.u, &from.u), (&mut frame.v, &from.v)] {
                mc::predict(dst, src, mx * 8 + qx * 4, my * 8 + qy * 4, 4, 4, dx, dy, bilinear, simd);
            }
        }
    }
}

/// Suma el residuo de un macrobloque entero.
fn add_all(c: &Residue, frame: &mut Frame, mx: usize, my: usize, simd: Option<Ssse3>) {
    let p = &mut frame.y;
    let (at, stride) = (p.at(mx * 16, my * 16), p.stride);
    let mut luma = c.any & 0xffff;
    while luma != 0 {
        let i = luma.trailing_zeros() as usize;
        luma &= luma - 1;
        c.add(i, &mut p.buf, stride, at + (i / 4) * 4 * stride + (i % 4) * 4, simd);
    }
    for (p, first) in [(&mut frame.u, 16), (&mut frame.v, 20)] {
        add_chroma(c, first, p, mx, my, simd);
    }
}

fn add_chroma(c: &Residue, first: usize, p: &mut Plane, mx: usize, my: usize, simd: Option<Ssse3>) {
    let (at, stride) = (p.at(mx * 8, my * 8), p.stride);
    for i in 0..4 {
        c.add(first + i, &mut p.buf, stride, at + (i / 2) * 4 * stride + (i % 2) * 4, simd);
    }
}

/// Prediccion intra de un macrobloque con su residuo (los subbloques predicen de los ya sumados).
fn intra(mb: &Mb, frame: &mut Frame, mx: usize, my: usize, residue: Option<&Residue>, simd: Option<Ssse3>) {
    let (x0, y0) = (mx * 16, my * 16);
    let stride = frame.y.stride;
    let origin = frame.y.at(x0, y0);
    let y = &mut frame.y.buf;
    if mb.mode == B_PRED {
        // Los cuatro pixeles de encima y a la derecha del macrobloque valen para toda la columna derecha.
        let mut top_right = [0u8; 4];
        top_right.copy_from_slice(&y[origin - stride + 16..origin - stride + 20]);
        for (i, &sub_mode) in mb.sub_modes.iter().enumerate() {
            let at = origin + (i / 4) * 4 * stride + (i % 4) * 4;
            let mut above = [0u8; 8];
            above[..4].copy_from_slice(&y[at - stride..at - stride + 4]);
            if i % 4 == 3 {
                above[4..].copy_from_slice(&top_right);
            } else {
                above[4..].copy_from_slice(&y[at - stride + 4..at - stride + 8]);
            }
            let left = [y[at - 1], y[at + stride - 1], y[at + 2 * stride - 1], y[at + 3 * stride - 1]];
            let block = predict4(sub_mode, &above, &left, y[at - stride - 1]);
            for (r, row) in block.iter().enumerate() {
                y[at + r * stride..at + r * stride + 4].copy_from_slice(row);
            }
            if let Some(c) = residue {
                c.add(i, y, stride, at, simd);
            }
        }
    } else {
        predict_block::<16>(y, stride, origin, mb.mode, my > 0, mx > 0);
        if let Some(c) = residue {
            for i in 0..16 {
                c.add(i, y, stride, origin + (i / 4) * 4 * stride + (i % 4) * 4, simd);
            }
        }
    }
    for (pl, p) in [&mut frame.u, &mut frame.v].into_iter().enumerate() {
        let (at, stride) = (p.at(mx * 8, my * 8), p.stride);
        predict_block::<8>(&mut p.buf, stride, at, mb.uv_mode, my > 0, mx > 0);
        if let Some(c) = residue {
            add_chroma(c, 16 + pl * 4, p, mx, my, simd);
        }
    }
}
