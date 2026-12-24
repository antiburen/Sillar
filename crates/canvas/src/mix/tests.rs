use super::*;

/// La cuenta de antes de `mix`, tal cual, para un pixel: `m` es la cobertura del recorte.
fn reference(d: [u8; 4], s: [u8; 4], m: Option<u8>, alpha: f32, op: CompositeOp) -> [u8; 4] {
    use CompositeOp as C;
    let blend = match op {
        C::Multiply => Some(BlendMode::Multiply),
        C::Screen => Some(BlendMode::Screen),
        C::Overlay => Some(BlendMode::Overlay),
        C::Darken => Some(BlendMode::Darken),
        C::Lighten => Some(BlendMode::Lighten),
        C::ColorDodge => Some(BlendMode::ColorDodge),
        C::ColorBurn => Some(BlendMode::ColorBurn),
        C::HardLight => Some(BlendMode::HardLight),
        C::SoftLight => Some(BlendMode::SoftLight),
        C::Difference => Some(BlendMode::Difference),
        C::Exclusion => Some(BlendMode::Exclusion),
        C::Hue => Some(BlendMode::Hue),
        C::Saturation => Some(BlendMode::Saturation),
        C::Color => Some(BlendMode::Color),
        C::Luminosity => Some(BlendMode::Luminosity),
        _ => None,
    };
    let cov = m.map_or(1.0, |m| m as f32 / 255.0);
    if cov <= 0.0 {
        return d;
    }
    let out = d;
    let s: [f32; 4] = [0, 1, 2, 3].map(|k| s[k] as f32 / 255.0 * alpha);
    let d: [f32; 4] = [0, 1, 2, 3].map(|k| d[k] as f32 / 255.0);
    if op == C::SourceOver && s[3] <= 0.0 {
        return out;
    }
    let (sa, da) = (s[3], d[3]);
    let r: [f32; 4] = if let Some(m) = blend {
        blend_px(m, s, d)
    } else {
        let (fa, fb) = match op {
            C::SourceOver => (1.0, 1.0 - sa),
            C::SourceIn => (da, 0.0),
            C::SourceOut => (1.0 - da, 0.0),
            C::SourceAtop => (da, 1.0 - sa),
            C::DestinationOver => (1.0 - da, 1.0),
            C::DestinationIn => (0.0, sa),
            C::DestinationOut => (0.0, 1.0 - sa),
            C::DestinationAtop => (1.0 - da, sa),
            C::Lighter => (1.0, 1.0),
            C::Copy => (1.0, 0.0),
            _ => (1.0 - da, 1.0 - sa),
        };
        [0, 1, 2, 3].map(|k| (s[k] * fa + d[k] * fb).min(1.0))
    };
    [0, 1, 2, 3].map(|k| {
        let v = r[k] * cov + d[k] * (1.0 - cov);
        (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    })
}

/// La composicion de antes sobre las mismas filas que [`composite`].
pub(crate) fn old_composite(mix: Mix<'_, '_>, alpha: f32, op: CompositeOp) {
    mix.rows(|d, s, m| {
        for (i, (d, s)) in d.as_chunks_mut::<4>().0.iter_mut().zip(s.as_chunks::<4>().0).enumerate() {
            *d = reference(*d, *s, m.map(|m| m[i]), alpha, op);
        }
    });
}

/// Los operadores de Porter y Duff, que tienen cuenta entera.
const PORTER_DUFF: [CompositeOp; 11] = [
    CompositeOp::SourceOver,
    CompositeOp::SourceIn,
    CompositeOp::SourceOut,
    CompositeOp::SourceAtop,
    CompositeOp::DestinationOver,
    CompositeOp::DestinationIn,
    CompositeOp::DestinationOut,
    CompositeOp::DestinationAtop,
    CompositeOp::Lighter,
    CompositeOp::Copy,
    CompositeOp::Xor,
];

/// Filas de prueba y lo que hacen falta para compararlas.
#[derive(Default)]
struct Case {
    src: Vec<u8>,
    dst: Vec<u8>,
    mask: Vec<u8>,
}

impl Case {
    fn push(&mut self, s: [u8; 4], d: [u8; 4], m: u8) {
        self.src.extend_from_slice(&s);
        self.dst.extend_from_slice(&d);
        self.mask.push(m);
    }

    /// Compone lo acumulado como una sola fila, lo compara pixel a pixel y lo vacia.
    fn check(&mut self, alpha: f32, op: CompositeOp, masked: bool) {
        let width = self.mask.len();
        let mut got = self.dst.clone();
        let mask = masked.then_some(Rows { data: &self.mask, stride: width });
        composite(Mix { dst: &mut got, dst_stride: width * 4, src: Rows { data: &self.src, stride: width * 4 }, mask, width, height: 1 }, alpha, op);
        let (src, dst) = (self.src.as_chunks::<4>().0, self.dst.as_chunks::<4>().0);
        for (i, got) in got.as_chunks::<4>().0.iter().enumerate() {
            let want = reference(dst[i], src[i], masked.then(|| self.mask[i]), alpha, op);
            assert!(
                *got == want,
                "{op:?} alpha {alpha} source {:?} backdrop {:?} mask {:?}: {got:?} is not {want:?}",
                src[i],
                dst[i],
                masked.then(|| self.mask[i])
            );
        }
        self.src.clear();
        self.dst.clear();
        self.mask.clear();
    }
}

/// Todos los pares de colores de fuente y destino con los alfas dados. Cada pixel lleva tres
/// canales a 85 de distancia, asi que con un tercio de las fuentes salen todos.
fn every_colour(case: &mut Case, sa: u8, da: u8, op: CompositeOp) {
    for s in 0..=85u8 {
        for d in 0..=255u8 {
            case.push([s, s.wrapping_add(85), s.wrapping_add(170), sa], [d, d.wrapping_add(85), d.wrapping_add(170), da], 255);
        }
        case.check(1.0, op, false);
    }
}

#[test]
fn source_over_in_integers_matches_for_every_colour_source_alpha_and_backdrop() {
    let mut case = Case::default();
    for sa in 0..=255 {
        every_colour(&mut case, sa, sa.wrapping_mul(31), CompositeOp::SourceOver);
    }
}

#[test]
fn every_operator_matches_for_every_pair_of_alphas() {
    let edges = [0u8, 1, 2, 63, 127, 128, 129, 191, 253, 254, 255];
    let mut case = Case::default();
    for op in PORTER_DUFF {
        for sa in 0..=255u8 {
            for da in 0..=255u8 {
                for (i, &s) in edges.iter().enumerate() {
                    let d = edges[(i * 4 + usize::from(sa) + usize::from(da)) % edges.len()];
                    case.push([s, sa, sa / 2, sa], [d, da, da / 3, da], 255);
                    case.push([sa.wrapping_add(s), da, d, sa], [da.wrapping_add(d), sa, s, da], 255);
                }
            }
            case.check(1.0, op, sa % 2 == 1);
        }
    }
}

/// Las 2^32 entradas de cada operador, alfa global 1: unos minutos, a mano y en release.
#[test]
#[ignore = "every input of every operator: run it by hand, in release, after touching the integer arithmetic"]
fn every_input_of_the_integer_operators() {
    std::thread::scope(|scope| {
        for first in 0..4 {
            scope.spawn(move || {
                let mut case = Case::default();
                for op in PORTER_DUFF.into_iter().skip(first).step_by(4) {
                    for sa in 0..=255 {
                        for da in 0..=255 {
                            every_colour(&mut case, sa, da, op);
                        }
                    }
                }
            });
        }
    });
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn byte(&mut self) -> u8 {
        (self.next() >> 24) as u8
    }
    /// Un pixel con alfa 0 o 255 muy a menudo, y a veces sin premultiplicar.
    fn pixel(&mut self) -> [u8; 4] {
        let a = match self.next() % 4 {
            0 => 0,
            1 => 255,
            _ => self.byte(),
        };
        let straight = self.next().is_multiple_of(8);
        let c = [self.byte(), self.byte(), self.byte()].map(|c| if straight { c } else { (u16::from(c) * u16::from(a) / 255) as u8 });
        [c[0], c[1], c[2], a]
    }
}

#[test]
fn every_mode_matches_with_global_alpha_and_partial_coverage() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut case = Case::default();
    let alphas = [1.0, 0.0, 1e-45, 1.0 / 255.0, 0.2, 0.5, 1.0 - f32::EPSILON, 0.999];
    for op in CompositeOp::NAMES.map(|n| n.1) {
        for round in 0..400 {
            let alpha = match round % 16 {
                i @ 0..8 => alphas[i],
                8..12 => 1.0,
                _ => f32::from(rng.byte()) / 255.0,
            };
            // Tramos del mismo alfa, mas largos y mas cortos que los que se miran de golpe.
            while case.mask.len() < 200 {
                let same = rng.next() % 40 + 1;
                let kind = rng.next() % 3;
                for _ in 0..same {
                    let mut s = rng.pixel();
                    if kind < 2 {
                        let a = if kind == 0 { 255 } else { 0 };
                        s[3] = a;
                    }
                    let m = match rng.next() % 4 {
                        0 => 0,
                        1 => 255,
                        _ => rng.byte(),
                    };
                    case.push(s, rng.pixel(), m);
                }
            }
            case.check(alpha, op, round % 3 == 0);
        }
    }
}

#[test]
fn every_coverage_matches_for_source_over_and_the_others() {
    let mut rng = Rng(77);
    let mut case = Case::default();
    for op in PORTER_DUFF {
        for m in 0..=255u8 {
            for _ in 0..256 {
                case.push(rng.pixel(), rng.pixel(), m);
            }
            case.check(1.0, op, true);
        }
    }
}
