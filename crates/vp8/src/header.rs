//! Cabecera de un fotograma (RFC 6386, secciones 9 y 19.2) y lo que pasa de uno al siguiente.

use crate::Error;
use crate::boolean::Bool;
use crate::tables::{COEFF_UPDATE_PROBS, DEFAULT_COEFF_PROBS, DEFAULT_MV_PROBS, MV_UPDATE_PROBS, UV_MODE_PROBS, YMODE_PROBS};

/// Los tres primeros bytes.
pub(crate) struct Tag {
    pub(crate) key: bool,
    pub(crate) version: u8,
    pub(crate) show: bool,
    pub(crate) first_size: usize,
}

impl Tag {
    pub(crate) fn read(d: &[u8]) -> Result<Tag, Error> {
        let Some(&[a, b, c]) = d.first_chunk::<3>() else { return Err(Error::Truncated) };
        let bits = a as usize | (b as usize) << 8 | (c as usize) << 16;
        Ok(Tag { key: bits & 1 == 0, version: (bits >> 1 & 7) as u8, show: bits >> 4 & 1 == 1, first_size: bits >> 5 })
    }
}

#[derive(Clone)]
pub(crate) struct Probs {
    pub(crate) coeff: [u8; 1056],
    pub(crate) ymode: [u8; 4],
    pub(crate) uv: [u8; 3],
    pub(crate) mv: [[u8; 19]; 2],
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Segmentation {
    pub(crate) enabled: bool,
    pub(crate) absolute: bool,
    pub(crate) q: [i32; 4],
    pub(crate) lf: [i32; 4],
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Deltas {
    pub(crate) enabled: bool,
    /// Por referencia: intra, ultimo, dorado y alternativo.
    pub(crate) refs: [i32; 4],
    /// Por modo: intra por subbloques, vector cero, los demas y repartido.
    pub(crate) modes: [i32; 4],
}

/// Lo que un fotograma hereda del anterior. Un fotograma clave empieza de cero.
#[derive(Clone)]
pub(crate) struct Carried {
    pub(crate) probs: Probs,
    pub(crate) seg: Segmentation,
    pub(crate) deltas: Deltas,
    pub(crate) sign_bias: [bool; 4],
}

impl Default for Carried {
    fn default() -> Carried {
        Carried {
            probs: Probs { coeff: DEFAULT_COEFF_PROBS, ymode: YMODE_PROBS, uv: UV_MODE_PROBS, mv: DEFAULT_MV_PROBS },
            seg: Segmentation::default(),
            deltas: Deltas::default(),
            sign_bias: [false; 4],
        }
    }
}

/// Que pasa a una referencia despues del fotograma.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Update {
    Keep,
    Current,
    Last,
    Golden,
    Altref,
}

/// Lo que vale solo para este fotograma.
pub(crate) struct Header {
    /// Probabilidades del mapa de segmentos, si el fotograma trae uno.
    pub(crate) segment_map: Option<[u8; 3]>,
    pub(crate) simple: bool,
    pub(crate) level: i32,
    pub(crate) sharpness: i32,
    pub(crate) partitions: usize,
    /// El cuantizador de luma y las diferencias de los otros cinco.
    pub(crate) qi: i32,
    pub(crate) qd: [i32; 5],
    /// Las probabilidades anteriores, si las de este fotograma no se quedan.
    pub(crate) restore: Option<Box<Probs>>,
    pub(crate) golden: Update,
    pub(crate) altref: Update,
    pub(crate) refresh_last: bool,
    pub(crate) skip_prob: Option<u8>,
    pub(crate) intra_prob: u8,
    pub(crate) last_prob: u8,
    pub(crate) golden_prob: u8,
}

impl Header {
    /// Lee la cabecera del principio de la primera particion y aplica a `carried` lo que cambia.
    pub(crate) fn read(br: &mut Bool, key: bool, carried: &mut Carried) -> Header {
        if key {
            br.lit(2); // espacio de color y recorte
        }
        let mut segment_map = None;
        carried.seg.enabled = br.flag();
        if carried.seg.enabled {
            let update_map = br.flag();
            if br.flag() {
                carried.seg.absolute = br.flag();
                for q in &mut carried.seg.q {
                    *q = br.optional_signed(7);
                }
                for lf in &mut carried.seg.lf {
                    *lf = br.optional_signed(6);
                }
            }
            if update_map {
                segment_map = Some([0; 3].map(|_| if br.flag() { br.lit(8) as u8 } else { 255 }));
            }
        }
        let simple = br.flag();
        let level = br.lit(6) as i32;
        let sharpness = br.lit(3) as i32;
        carried.deltas.enabled = br.flag();
        if carried.deltas.enabled && br.flag() {
            for d in carried.deltas.refs.iter_mut().chain(&mut carried.deltas.modes) {
                if br.flag() {
                    *d = br.signed(6);
                }
            }
        }
        let partitions = 1 << br.lit(2);
        let qi = br.lit(7) as i32;
        let qd = [0; 5].map(|_| br.optional_signed(4));
        let (mut golden, mut altref, mut refresh_last) = (Update::Current, Update::Current, true);
        let refresh_entropy;
        if key {
            refresh_entropy = br.flag();
        } else {
            let refresh_golden = br.flag();
            let refresh_altref = br.flag();
            if !refresh_golden {
                golden = match br.lit(2) {
                    1 => Update::Last,
                    2 => Update::Altref,
                    _ => Update::Keep,
                };
            }
            if !refresh_altref {
                altref = match br.lit(2) {
                    1 => Update::Last,
                    2 => Update::Golden,
                    _ => Update::Keep,
                };
            }
            carried.sign_bias[2] = br.flag();
            carried.sign_bias[3] = br.flag();
            refresh_entropy = br.flag();
            refresh_last = br.flag();
        }
        let restore = (!refresh_entropy).then(|| Box::new(carried.probs.clone()));
        for (p, &u) in carried.probs.coeff.iter_mut().zip(COEFF_UPDATE_PROBS.iter()) {
            if br.get(u) {
                *p = br.lit(8) as u8;
            }
        }
        let skip_prob = br.flag().then(|| br.lit(8) as u8);
        let (mut intra_prob, mut last_prob, mut golden_prob) = (0, 0, 0);
        if !key {
            intra_prob = br.lit(8) as u8;
            last_prob = br.lit(8) as u8;
            golden_prob = br.lit(8) as u8;
            if br.flag() {
                carried.probs.ymode = [0; 4].map(|_| br.lit(8) as u8);
            }
            if br.flag() {
                carried.probs.uv = [0; 3].map(|_| br.lit(8) as u8);
            }
            for (probs, update) in carried.probs.mv.iter_mut().zip(&MV_UPDATE_PROBS) {
                for (p, &u) in probs.iter_mut().zip(update) {
                    if br.get(u) {
                        let x = br.lit(7) as u8;
                        *p = if x == 0 { 1 } else { x << 1 };
                    }
                }
            }
        }
        Header {
            segment_map,
            simple,
            level,
            sharpness,
            partitions,
            qi,
            qd,
            restore,
            golden,
            altref,
            refresh_last,
            skip_prob,
            intra_prob,
            last_prob,
            golden_prob,
        }
    }
}
