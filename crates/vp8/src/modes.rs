//! Modos de prediccion y vectores de movimiento de cada macrobloque (RFC 6386, secciones 11, 16 y 17).

use crate::boolean::Bool;
use crate::header::{Carried, Header};
use crate::tables::{BMODE_PROBS, KF_BMODE_PROBS, MODE_CONTEXTS, SPLIT_PROBS, SUB_MV_PROBS};

// Modos de subbloque.
pub(crate) const B_DC: u8 = 0;
pub(crate) const B_TM: u8 = 1;
pub(crate) const B_VE: u8 = 2;
pub(crate) const B_HE: u8 = 3;
pub(crate) const B_LD: u8 = 4;
pub(crate) const B_RD: u8 = 5;
pub(crate) const B_VR: u8 = 6;
pub(crate) const B_VL: u8 = 7;
pub(crate) const B_HD: u8 = 8;
pub(crate) const B_HU: u8 = 9;
// Modos de macrobloque.
pub(crate) const DC_PRED: u8 = 0;
pub(crate) const V_PRED: u8 = 1;
pub(crate) const H_PRED: u8 = 2;
pub(crate) const TM_PRED: u8 = 3;
pub(crate) const B_PRED: u8 = 4;
pub(crate) const NEAREST_MV: u8 = 5;
pub(crate) const NEAR_MV: u8 = 6;
pub(crate) const ZERO_MV: u8 = 7;
pub(crate) const NEW_MV: u8 = 8;
pub(crate) const SPLIT_MV: u8 = 9;

// Referencias.
pub(crate) const INTRA: u8 = 0;
pub(crate) const LAST: u8 = 1;
pub(crate) const GOLDEN: u8 = 2;
pub(crate) const ALTREF: u8 = 3;

/// Vector en cuartos de pixel de luma.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Mv {
    pub(crate) r: i16,
    pub(crate) c: i16,
}

/// Como se predice un macrobloque. Por defecto es lo que hay fuera de la imagen.
#[derive(Clone, Copy, Default)]
pub(crate) struct Mb {
    pub(crate) reference: u8,
    pub(crate) mode: u8,
    pub(crate) uv_mode: u8,
    pub(crate) sub_modes: [u8; 16],
    pub(crate) mvs: [Mv; 16],
}

/// Los vecinos ya leidos.
pub(crate) struct Around {
    pub(crate) above: Mb,
    pub(crate) left: Mb,
    pub(crate) above_left: Mb,
    pub(crate) mx: usize,
    pub(crate) my: usize,
    pub(crate) mbw: usize,
    pub(crate) mbh: usize,
}

fn read_sub_mode(br: &mut Bool, p: &[u8]) -> u8 {
    if !br.get(p[0]) {
        return B_DC;
    }
    if !br.get(p[1]) {
        return B_TM;
    }
    if !br.get(p[2]) {
        return B_VE;
    }
    if !br.get(p[3]) {
        if !br.get(p[4]) {
            return B_HE;
        }
        return if br.get(p[5]) { B_VR } else { B_RD };
    }
    if !br.get(p[6]) {
        return B_LD;
    }
    if !br.get(p[7]) {
        return B_VL;
    }
    if br.get(p[8]) { B_HU } else { B_HD }
}

/// El modo de subbloque que equivale a uno de 16x16.
fn as_sub_mode(mode: u8) -> u8 {
    match mode {
        V_PRED => B_VE,
        H_PRED => B_HE,
        TM_PRED => B_TM,
        _ => B_DC,
    }
}

fn read_uv_mode(br: &mut Bool, p: &[u8; 3]) -> u8 {
    if !br.get(p[0]) {
        DC_PRED
    } else if !br.get(p[1]) {
        V_PRED
    } else if !br.get(p[2]) {
        H_PRED
    } else {
        TM_PRED
    }
}

/// Un macrobloque de un fotograma clave.
pub(crate) fn read_key(br: &mut Bool, at: &Around) -> Mb {
    let mode = if !br.get(145) {
        B_PRED
    } else if !br.get(156) {
        if br.get(163) { V_PRED } else { DC_PRED }
    } else if br.get(128) {
        TM_PRED
    } else {
        H_PRED
    };
    let mut mb = Mb { mode, ..Mb::default() };
    if mb.mode == B_PRED {
        for i in 0..16 {
            let above = if i < 4 { at.above.sub_modes[i + 12] } else { mb.sub_modes[i - 4] } as usize;
            let left = if i % 4 == 0 { at.left.sub_modes[i + 3] } else { mb.sub_modes[i - 1] } as usize;
            let p = (above * 10 + left) * 9;
            mb.sub_modes[i] = read_sub_mode(br, &KF_BMODE_PROBS[p..p + 9]);
        }
    } else {
        mb.sub_modes = [as_sub_mode(mb.mode); 16];
    }
    mb.uv_mode = read_uv_mode(br, &[142, 114, 183]);
    mb
}

/// Un macrobloque de un fotograma inter.
pub(crate) fn read_inter(br: &mut Bool, at: &Around, header: &Header, carried: &Carried) -> Mb {
    let mut mb = Mb::default();
    if !br.get(header.intra_prob) {
        let p = &carried.probs.ymode;
        mb.mode = if !br.get(p[0]) {
            DC_PRED
        } else if !br.get(p[1]) {
            if br.get(p[2]) { H_PRED } else { V_PRED }
        } else if br.get(p[3]) {
            B_PRED
        } else {
            TM_PRED
        };
        if mb.mode == B_PRED {
            for m in &mut mb.sub_modes {
                *m = read_sub_mode(br, &BMODE_PROBS);
            }
        } else {
            mb.sub_modes = [as_sub_mode(mb.mode); 16];
        }
        mb.uv_mode = read_uv_mode(br, &carried.probs.uv);
        return mb;
    }
    mb.reference = if !br.get(header.last_prob) {
        LAST
    } else if br.get(header.golden_prob) {
        ALTREF
    } else {
        GOLDEN
    };
    let (found, votes) = near_vectors(at, mb.reference, &carried.sign_bias);
    let [best, nearest, near] = found.map(|v| clamp(v, at));
    let p: [u8; 4] = std::array::from_fn(|i| MODE_CONTEXTS[votes[i].min(5)][i]);
    let new_mv = |br: &mut Bool| {
        let r = read_component(br, &carried.probs.mv[0]);
        let c = read_component(br, &carried.probs.mv[1]);
        Mv { r: (best.r as i32 + r) as i16, c: (best.c as i32 + c) as i16 }
    };
    let (mode, mv) = if !br.get(p[0]) {
        (ZERO_MV, Mv::default())
    } else if !br.get(p[1]) {
        (NEAREST_MV, nearest)
    } else if !br.get(p[2]) {
        (NEAR_MV, near)
    } else if !br.get(p[3]) {
        (NEW_MV, new_mv(br))
    } else {
        (SPLIT_MV, Mv::default())
    };
    mb.mode = mode;
    if mode != SPLIT_MV {
        mb.mvs = [mv; 16];
        return mb;
    }
    // Reparto: que grupo de vectores le toca a cada bloque.
    let (map, groups): ([u8; 16], u8) = if !br.get(SPLIT_PROBS[0]) {
        (std::array::from_fn(|i| i as u8), 16)
    } else if !br.get(SPLIT_PROBS[1]) {
        (std::array::from_fn(|i| ((i / 8) * 2 + (i % 4) / 2) as u8), 4)
    } else if !br.get(SPLIT_PROBS[2]) {
        (std::array::from_fn(|i| (i / 8) as u8), 2)
    } else {
        (std::array::from_fn(|i| ((i % 4) / 2) as u8), 2)
    };
    for group in 0..groups {
        let k = map.iter().position(|&g| g == group).unwrap_or(0);
        let left = if k % 4 == 0 { at.left.mvs[k + 3] } else { mb.mvs[k - 1] };
        let above = if k < 4 { at.above.mvs[k + 12] } else { mb.mvs[k - 4] };
        let zero = Mv::default();
        let context = match (left == above, left == zero, above == zero) {
            (true, true, _) => 4,
            (true, false, _) => 3,
            (false, _, true) => 2,
            (false, true, false) => 1,
            (false, false, false) => 0,
        };
        let p = &SUB_MV_PROBS[context];
        let mv = if !br.get(p[0]) {
            left
        } else if !br.get(p[1]) {
            above
        } else if !br.get(p[2]) {
            zero
        } else {
            new_mv(br)
        };
        for (i, &g) in map.iter().enumerate() {
            if g == group {
                mb.mvs[i] = mv;
            }
        }
    }
    mb
}

/// Los vectores de referencia (el mejor, el mas cercano y el siguiente) y los votos de los vecinos
/// (seccion 16.3).
fn near_vectors(at: &Around, reference: u8, sign_bias: &[bool; 4]) -> ([Mv; 3], [usize; 4]) {
    let mut found = [Mv::default(); 4];
    let mut votes = [0usize; 4];
    let mut last = 0;
    for (n, (mb, weight)) in [(&at.above, 2), (&at.left, 2), (&at.above_left, 1)].into_iter().enumerate() {
        if mb.reference == INTRA {
            continue;
        }
        let mut mv = mb.mvs[15];
        if mv == Mv::default() {
            votes[0] += weight;
            continue;
        }
        if sign_bias[mb.reference as usize & 3] != sign_bias[reference as usize & 3] {
            mv = Mv { r: mv.r.wrapping_neg(), c: mv.c.wrapping_neg() };
        }
        if n == 0 || mv != found[last] {
            last += 1;
            found[last] = mv;
        }
        votes[last] += weight;
    }
    if votes[3] > 0 && found[last] == found[1] {
        votes[1] += 1;
    }
    votes[3] = (usize::from(at.above.mode == SPLIT_MV) + usize::from(at.left.mode == SPLIT_MV)) * 2 + usize::from(at.above_left.mode == SPLIT_MV);
    if votes[2] > votes[1] {
        votes.swap(1, 2);
        found.swap(1, 2);
    }
    if votes[1] >= votes[0] {
        found[0] = found[1];
    }
    ([found[0], found[1], found[2]], votes)
}

/// Deja el vector apuntando como mucho un macrobloque fuera de la imagen.
fn clamp(v: Mv, at: &Around) -> Mv {
    let limit = |v: i16, pos: usize, size: usize| (v as i32).clamp(-(pos as i32 * 64) - 64, (size - 1 - pos) as i32 * 64 + 64) as i16;
    Mv { r: limit(v.r, at.my, at.mbh), c: limit(v.c, at.mx, at.mbw) }
}

/// Una componente de un vector nuevo (seccion 17.1).
fn read_component(br: &mut Bool, p: &[u8; 19]) -> i32 {
    let a = if br.get(p[0]) {
        let bits = &p[9..];
        let mut a = 0;
        for i in [0, 1, 2, 9, 8, 7, 6, 5, 4] {
            a += br.bit(bits[i]) << i;
        }
        if a & 0xfff0 == 0 || br.get(bits[3]) {
            a += 8;
        }
        a
    } else if !br.get(p[2]) {
        if !br.get(p[3]) { br.bit(p[4]) } else { 2 + br.bit(p[5]) }
    } else if !br.get(p[6]) {
        4 + br.bit(p[7])
    } else {
        6 + br.bit(p[8])
    };
    if a != 0 && br.get(p[1]) { -(a as i32) } else { a as i32 }
}
