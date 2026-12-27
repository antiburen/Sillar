//! Mezcla de una capa BGRA premultiplicada sobre los pixeles del lienzo.
//!
//! La cuenta que manda es la de coma flotante de [`Float`]: la operacion de composicion, el
//! alfa global y la cobertura del recorte. Con alfa global 1 y cobertura completa los
//! operadores de Porter y Duff dan lo mismo en enteros, `(s*fa + d*fb) / 255` redondeado (255
//! es impar, asi que nunca cae justo en medio), y es lo que se hace: es el caso corriente y
//! cuesta una fraccion. Las pruebas comparan las dos cuentas con todas las entradas.

use sillar_gfx::BlendMode;
use sillar_gfx::blend::blend_px;
use sillar_webapi_host::canvas_api::CompositeOp;

/// Filas de BGRA (o de cobertura) dentro de un buffer mas ancho: cada una empieza `stride`
/// bytes despues de la anterior, la primera en `data[0]`.
#[derive(Clone, Copy)]
pub(crate) struct Rows<'a> {
    pub data: &'a [u8],
    pub stride: usize,
}

/// Todo lo que se mezcla: `width` por `height` pixeles.
pub(crate) struct Mix<'a, 'd> {
    pub dst: &'d mut [u8],
    pub dst_stride: usize,
    pub src: Rows<'a>,
    /// Cobertura del recorte, un byte por pixel.
    pub mask: Option<Rows<'a>>,
    pub width: usize,
    pub height: usize,
}

impl Mix<'_, '_> {
    /// Las filas de destino, fuente y cobertura, una a una.
    #[inline(always)]
    fn rows(self, mut row: impl FnMut(&mut [u8], &[u8], Option<&[u8]>)) {
        let (w, bytes) = (self.width, self.width * 4);
        if bytes == 0 {
            return;
        }
        for y in 0..self.height {
            let Some(d) = self.dst.get_mut(y * self.dst_stride..).and_then(|d| d.get_mut(..bytes)) else { return };
            let Some(s) = self.src.data.get(y * self.src.stride..).and_then(|s| s.get(..bytes)) else { return };
            let m = match self.mask {
                Some(m) => match m.data.get(y * m.stride..).and_then(|m| m.get(..w)) {
                    Some(m) => Some(m),
                    None => return,
                },
                None => None,
            };
            row(d, s, m);
        }
    }
}

/// La cuenta de un pixel en coma flotante.
#[derive(Clone, Copy)]
struct Float<F> {
    alpha: f32,
    /// `source-over`: una fuente transparente no toca el destino.
    over: bool,
    combine: F,
}

impl<F: Fn([f32; 4], [f32; 4]) -> [f32; 4] + Copy> Float<F> {
    #[inline(always)]
    fn pixel(self, d: &mut [u8; 4], s: [u8; 4], cov: f32) {
        let s = s.map(|v| v as f32 / 255.0 * self.alpha);
        let dst = d.map(|v| v as f32 / 255.0);
        if self.over && s[3] <= 0.0 {
            return;
        }
        let r = (self.combine)(s, dst);
        *d = [0, 1, 2, 3].map(|k| {
            let v = r[k] * cov + dst[k] * (1.0 - cov);
            (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
        });
    }

    /// Cobertura de 0 a 255; 0 deja el destino como esta.
    #[inline(always)]
    fn covered(self, d: &mut [u8; 4], s: [u8; 4], m: u8) {
        if m != 0 {
            self.pixel(d, s, m as f32 / 255.0);
        }
    }

    /// Como [`Float::pixel`] con cobertura completa, para un bloque: las conversiones van en
    /// bucles de bytes sueltos, que el compilador hace con instrucciones SIMD.
    #[inline(always)]
    fn block(self, d: &mut [[u8; 4]; BLOCK], s: &[[u8; 4]; BLOCK]) {
        if self.over && s.iter().all(|p| p[3] == 0) {
            return;
        }
        let (mut from, mut to) = ([[0f32; 4]; BLOCK], [[0f32; 4]; BLOCK]);
        for (from, &s) in from.as_flattened_mut().iter_mut().zip(s.as_flattened()) {
            *from = s as f32 / 255.0 * self.alpha;
        }
        for (to, &d) in to.as_flattened_mut().iter_mut().zip(d.as_flattened()) {
            *to = d as f32 / 255.0;
        }
        let mut out = [[0f32; 4]; BLOCK];
        for ((out, &s), &dst) in out.iter_mut().zip(&from).zip(&to) {
            // Donde no se toca el destino sale su mismo byte.
            *out = if self.over && s[3] <= 0.0 { dst } else { (self.combine)(s, dst) };
        }
        for (d, &v) in d.as_flattened_mut().iter_mut().zip(out.as_flattened()) {
            *d = (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
        }
    }

    fn run(self, mix: Mix<'_, '_>) {
        mix.rows(|d, s, m| blocks(d, s, m, |d, s| self.block(d, s), |d, s, m| self.covered(d, s, m)));
    }
}

/// Pixeles que se mezclan a la vez: con un numero fijo el compilador usa instrucciones SIMD.
const BLOCK: usize = 16;

/// Recorre una fila: `full` recibe los bloques con cobertura completa y `one`, de uno en uno,
/// los demas pixeles con su cobertura.
#[inline(always)]
fn blocks(d: &mut [u8], s: &[u8], m: Option<&[u8]>, full: impl Fn(&mut [[u8; 4]; BLOCK], &[[u8; 4]; BLOCK]), one: impl Fn(&mut [u8; 4], [u8; 4], u8)) {
    let (d, s) = (d.as_chunks_mut::<4>().0, s.as_chunks::<4>().0);
    let (d, d_rest) = d.as_chunks_mut::<BLOCK>();
    let (s, s_rest) = s.as_chunks::<BLOCK>();
    match m {
        None => {
            d.iter_mut().zip(s).for_each(|(d, s)| full(d, s));
            d_rest.iter_mut().zip(s_rest).for_each(|(d, s)| one(d, *s, 255));
        }
        Some(m) => {
            let (m, m_rest) = m.as_chunks::<BLOCK>();
            for ((d, s), m) in d.iter_mut().zip(s).zip(m) {
                if m.iter().fold(255, |all, &m| all & m) == 255 {
                    full(d, s);
                } else {
                    d.iter_mut().zip(s).zip(m).for_each(|((d, s), &m)| one(d, *s, m));
                }
            }
            d_rest.iter_mut().zip(s_rest).zip(m_rest).for_each(|((d, s), &m)| one(d, *s, m));
        }
    }
}

/// `x / 255` redondeado, para `x` hasta `255 * 255`.
#[inline(always)]
fn div255(x: u16) -> u8 {
    let x = x + 128;
    ((x + (x >> 8)) >> 8) as u8
}

/// `source-over` entero de un bloque: si es opaco se copia y si es transparente se salta.
#[inline(always)]
fn over(d: &mut [[u8; 4]; BLOCK], s: &[[u8; 4]; BLOCK]) {
    let (all, any) = s.iter().fold((255u8, 0u8), |(all, any), p| (all & p[3], any | p[3]));
    if all == 255 {
        *d = *s;
    } else if any != 0 {
        over_block(d, s);
    }
}

/// Como [`over_pixel`], con los bytes de [`BLOCK`] pixeles en un solo bucle.
#[inline(always)]
fn over_block(d: &mut [[u8; 4]; BLOCK], s: &[[u8; 4]; BLOCK]) {
    let (mut src, mut inv) = ([[0u8; 4]; BLOCK], [[0u8; 4]; BLOCK]);
    for ((src, inv), p) in src.iter_mut().zip(&mut inv).zip(s) {
        // Una fuente transparente no toca el destino, tenga el color que tenga.
        let keep = if p[3] != 0 { u32::MAX } else { 0 };
        *src = (u32::from_le_bytes(*p) & keep).to_le_bytes();
        *inv = [255 - p[3]; 4];
    }
    for ((d, s), inv) in d.as_flattened_mut().iter_mut().zip(src.as_flattened()).zip(inv.as_flattened()) {
        *d = s.saturating_add(div255(u16::from(*d) * u16::from(*inv)));
    }
}

#[inline(always)]
fn over_pixel(d: &mut [u8; 4], s: [u8; 4]) {
    if s[3] != 0 {
        let inv = u16::from(255 - s[3]);
        *d = [0, 1, 2, 3].map(|k| s[k].saturating_add(div255(u16::from(d[k]) * inv)));
    }
}

/// El factor de un operador de Porter y Duff segun el alfa `a` del otro lado: 0, 1, `a` o
/// `1 - a`. En bytes, `(a & and) ^ xor`.
#[derive(Clone, Copy)]
struct Factor {
    and: u8,
    xor: u8,
}

const ZERO: Factor = Factor { and: 0, xor: 0 };
const ONE: Factor = Factor { and: 0, xor: 255 };
const ALPHA: Factor = Factor { and: 255, xor: 0 };
const REST: Factor = Factor { and: 255, xor: 255 };

impl Factor {
    #[inline(always)]
    fn byte(self, a: u8) -> u8 {
        (a & self.and) ^ self.xor
    }

    /// La misma cuenta en coma flotante, exacta: `ka + la * a`.
    fn float(self) -> (f32, f32) {
        let one = f32::from(u8::from(self.xor != 0));
        let slope = if self.and == 0 { 0.0 } else { 1.0 - 2.0 * one };
        (one, slope)
    }
}

/// Un operador de Porter y Duff: `fa` depende del alfa del destino y `fb` del de la fuente.
/// Uno solo para todos, con los factores como datos, para no repetir el codigo once veces.
fn porter(mix: Mix<'_, '_>, alpha: f32, fa: Factor, fb: Factor) {
    let ((ka, la), (kb, lb)) = (fa.float(), fb.float());
    let float = Float {
        alpha,
        over: false,
        combine: move |s: [f32; 4], d: [f32; 4]| {
            let (fa, fb) = (ka + la * d[3], kb + lb * s[3]);
            [0, 1, 2, 3].map(|k| (s[k] * fa + d[k] * fb).min(1.0))
        },
    };
    if alpha != 1.0 {
        return float.run(mix);
    }
    let factors = move |sa: u8, da: u8| (fa.byte(da), fb.byte(sa));
    mix.rows(|d, s, m| {
        blocks(d, s, m, |d, s| porter_block(d, s, factors), |d, s, m| if m == 255 { porter_pixel(d, s, factors) } else { float.covered(d, s, m) });
    });
}

/// `s * fa + d * fb` entre 255, sin pasar de 255.
#[inline(always)]
fn weigh(s: u8, fa: u8, d: u8, fb: u8) -> u8 {
    div255((u16::from(s) * u16::from(fa)).saturating_add(u16::from(d) * u16::from(fb)).min(255 * 255))
}

#[inline(always)]
fn porter_pixel(d: &mut [u8; 4], s: [u8; 4], factors: impl Fn(u8, u8) -> (u8, u8)) {
    let (fa, fb) = factors(s[3], d[3]);
    *d = [0, 1, 2, 3].map(|k| weigh(s[k], fa, d[k], fb));
}

#[inline(always)]
fn porter_block(d: &mut [[u8; 4]; BLOCK], s: &[[u8; 4]; BLOCK], factors: impl Fn(u8, u8) -> (u8, u8)) {
    let (mut fa, mut fb) = ([[0u8; 4]; BLOCK], [[0u8; 4]; BLOCK]);
    for (((fa, fb), s), d) in fa.iter_mut().zip(&mut fb).zip(s).zip(d.iter()) {
        let (a, b) = factors(s[3], d[3]);
        (*fa, *fb) = ([a; 4], [b; 4]);
    }
    let bytes = d.as_flattened_mut().iter_mut().zip(s.as_flattened());
    for ((d, &s), (&fa, &fb)) in bytes.zip(fa.as_flattened().iter().zip(fb.as_flattened())) {
        *d = weigh(s, fa, *d, fb);
    }
}

fn source_over(mix: Mix<'_, '_>, alpha: f32) {
    let float = Float { alpha, over: true, combine: |s: [f32; 4], d: [f32; 4]| [0, 1, 2, 3].map(|k| (s[k] + d[k] * (1.0 - s[3])).min(1.0)) };
    if alpha != 1.0 {
        return float.run(mix);
    }
    mix.rows(|d, s, m| blocks(d, s, m, over, |d, s, m| if m == 255 { over_pixel(d, s) } else { float.covered(d, s, m) }));
}

fn blend(mix: Mix<'_, '_>, alpha: f32, mode: BlendMode) {
    Float { alpha, over: false, combine: move |s, d| blend_px(mode, s, d) }.run(mix);
}

/// Compone `mix` con la operacion y el alfa global (de 0 a 1).
pub(crate) fn composite(mix: Mix<'_, '_>, alpha: f32, op: CompositeOp) {
    use CompositeOp as C;
    match op {
        C::SourceOver => source_over(mix, alpha),
        C::SourceIn => porter(mix, alpha, ALPHA, ZERO),
        C::SourceOut => porter(mix, alpha, REST, ZERO),
        C::SourceAtop => porter(mix, alpha, ALPHA, REST),
        C::DestinationOver => porter(mix, alpha, REST, ONE),
        C::DestinationIn => porter(mix, alpha, ZERO, ALPHA),
        C::DestinationOut => porter(mix, alpha, ZERO, REST),
        C::DestinationAtop => porter(mix, alpha, REST, ALPHA),
        C::Lighter => porter(mix, alpha, ONE, ONE),
        C::Copy => porter(mix, alpha, ONE, ZERO),
        C::Xor => porter(mix, alpha, REST, REST),
        C::Multiply => blend(mix, alpha, BlendMode::Multiply),
        C::Screen => blend(mix, alpha, BlendMode::Screen),
        C::Overlay => blend(mix, alpha, BlendMode::Overlay),
        C::Darken => blend(mix, alpha, BlendMode::Darken),
        C::Lighten => blend(mix, alpha, BlendMode::Lighten),
        C::ColorDodge => blend(mix, alpha, BlendMode::ColorDodge),
        C::ColorBurn => blend(mix, alpha, BlendMode::ColorBurn),
        C::HardLight => blend(mix, alpha, BlendMode::HardLight),
        C::SoftLight => blend(mix, alpha, BlendMode::SoftLight),
        C::Difference => blend(mix, alpha, BlendMode::Difference),
        C::Exclusion => blend(mix, alpha, BlendMode::Exclusion),
        C::Hue => blend(mix, alpha, BlendMode::Hue),
        C::Saturation => blend(mix, alpha, BlendMode::Saturation),
        C::Color => blend(mix, alpha, BlendMode::Color),
        C::Luminosity => blend(mix, alpha, BlendMode::Luminosity),
    }
}

#[cfg(test)]
pub(crate) mod tests;
