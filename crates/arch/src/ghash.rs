//! GHASH (SP 800-38D, 6.4) con PCLMULQDQ, de [`POTENCIAS`] en [`POTENCIAS`] bloques y con una sola reduccion por
//! grupo: `Y' = (Y + X1) H^8 + X2 H^7 + ... + X8 H`. Las ramas solo dependen de longitudes.
//!
//! **Representacion.** GCM numera los bits al reves: el primero del bloque es el coeficiente de `x^0`. Con los 16
//! bytes en orden inverso, el registro tiene el coeficiente de `x^i` en el bit `127 - i`. El producto sin acarreo de
//! dos registros asi es el de los polinomios, tambien al reves, en 255 bits: desplazado uno a la izquierda, la mitad
//! alta son los coeficientes `x^0..x^127` y la baja, `x^128..x^255`, que se reducen con
//! `x^128 = 1 + x + x^2 + x^7` (multiplicar por `x` es aqui desplazar a la derecha).

// Bucles con indices: dentro de una funcion acelerada los adaptadores de iteradores no siempre se integran (ver `simd`).
#![allow(clippy::needless_range_loop)]

use crate::simd::{load128, store128};
use core::arch::x86_64::*;

/// Bloques que se agregan antes de reducir.
pub const POTENCIAS: usize = 8;

/// `H^1` a `H^8`, en la representacion del modulo. La llena [`preparar`].
pub type Tabla = [[u8; 16]; POTENCIAS];

/// Invierte el orden de los 16 bytes.
#[inline]
#[target_feature(enable = "ssse3")]
fn invertido(v: __m128i) -> __m128i {
    _mm_shuffle_epi8(v, _mm_setr_epi8(15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0))
}

/// Suma de productos sin reducir: partes baja, alta y la cruzada de Karatsuba.
#[derive(Clone, Copy)]
struct Suma {
    bajo: __m128i,
    alto: __m128i,
    cruz: __m128i,
}

#[inline]
#[target_feature(enable = "sse2")]
fn nada() -> Suma {
    Suma { bajo: _mm_setzero_si128(), alto: _mm_setzero_si128(), cruz: _mm_setzero_si128() }
}

/// `s + a b`.
#[inline]
#[target_feature(enable = "pclmulqdq,sse2")]
fn sumar(s: Suma, a: __m128i, b: __m128i) -> Suma {
    let mitades_a = _mm_xor_si128(a, _mm_shuffle_epi32::<0x4e>(a));
    let mitades_b = _mm_xor_si128(b, _mm_shuffle_epi32::<0x4e>(b));
    Suma {
        bajo: _mm_xor_si128(s.bajo, _mm_clmulepi64_si128::<0x00>(a, b)),
        alto: _mm_xor_si128(s.alto, _mm_clmulepi64_si128::<0x11>(a, b)),
        cruz: _mm_xor_si128(s.cruz, _mm_clmulepi64_si128::<0x00>(mitades_a, mitades_b)),
    }
}

#[inline]
#[target_feature(enable = "sse2")]
fn reducir(s: Suma) -> __m128i {
    // Karatsuba: el termino central es `cruz - bajo - alto`.
    let centro = _mm_xor_si128(s.cruz, _mm_xor_si128(s.bajo, s.alto));
    let bajo = _mm_xor_si128(s.bajo, _mm_slli_si128::<8>(centro));
    let alto = _mm_xor_si128(s.alto, _mm_srli_si128::<8>(centro));
    // Los 256 bits, uno a la izquierda.
    let acarreo_bajo = _mm_srli_epi64::<63>(bajo);
    let acarreo_alto = _mm_srli_epi64::<63>(alto);
    let p_bajo = _mm_or_si128(_mm_slli_epi64::<1>(bajo), _mm_slli_si128::<8>(acarreo_bajo));
    let p_alto = _mm_or_si128(_mm_or_si128(_mm_slli_epi64::<1>(alto), _mm_slli_si128::<8>(acarreo_alto)), _mm_srli_si128::<8>(acarreo_bajo));
    // Lo que al multiplicar por x, x^2 y x^7 vuelve a pasar de x^127 se suma antes a lo que hay que reducir.
    let sobra = _mm_xor_si128(_mm_xor_si128(_mm_slli_epi64::<63>(p_bajo), _mm_slli_epi64::<62>(p_bajo)), _mm_slli_epi64::<57>(p_bajo));
    let g = _mm_xor_si128(p_bajo, _mm_slli_si128::<8>(sobra));
    // `g (1 + x + x^2 + x^7)`: desplazamientos de 128 bits a la derecha.
    let enteros = _mm_xor_si128(_mm_xor_si128(_mm_srli_epi64::<1>(g), _mm_srli_epi64::<2>(g)), _mm_srli_epi64::<7>(g));
    let cruzan = _mm_xor_si128(_mm_xor_si128(_mm_slli_epi64::<63>(g), _mm_slli_epi64::<62>(g)), _mm_slli_epi64::<57>(g));
    _mm_xor_si128(_mm_xor_si128(p_alto, g), _mm_xor_si128(enteros, _mm_srli_si128::<8>(cruzan)))
}

crate::simd_fn! {
    /// Llena la tabla a partir de la subclave `H = E(0^128)`, como bloque de GCM.
    pub fn preparar(Pclmulqdq; h: &[u8; 16], tabla: &mut Tabla) {
        let h = invertido(load128(h));
        let mut p = h;
        store128(&mut tabla[0], p);
        for i in 1..POTENCIAS {
            p = reducir(sumar(nada(), p, h));
            store128(&mut tabla[i], p);
        }
    }
}

crate::simd_fn! {
    /// Anade `datos` al acumulador `y` (un bloque de GCM), rellenando con ceros el ultimo bloque.
    pub fn acumular(Pclmulqdq; tabla: &Tabla, y: &mut [u8; 16], datos: &[u8]) {
        let mut acc = invertido(load128(y));
        let (grupos, cola) = datos.as_chunks::<{ 16 * POTENCIAS }>();
        for g in grupos {
            let (bloques, _) = g.as_chunks::<16>();
            let mut s = nada();
            let mut x = _mm_xor_si128(invertido(load128(&bloques[0])), acc);
            s = sumar(s, x, load128(&tabla[POTENCIAS - 1]));
            for i in 1..POTENCIAS {
                x = invertido(load128(&bloques[i]));
                s = sumar(s, x, load128(&tabla[POTENCIAS - 1 - i]));
            }
            acc = reducir(s);
        }
        if !cola.is_empty() {
            // Los que quedan (menos de un grupo, o el grupo con el ultimo bloque a medias), con las potencias que tocan.
            let n = cola.len().div_ceil(16);
            let mut s = nada();
            for (i, trozo) in cola.chunks(16).enumerate() {
                let mut b = [0u8; 16];
                b[..trozo.len()].copy_from_slice(trozo);
                s = sumar(s, _mm_xor_si128(invertido(load128(&b)), acc), load128(&tabla[n - 1 - i]));
                acc = _mm_setzero_si128();
            }
            acc = reducir(s);
        }
        store128(y, invertido(acc));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd::Pclmulqdq;

    /// El producto de SP 800-38D, 6.3, bit a bit: `x^0` es el bit mas alto del primer byte.
    fn producto(x: [u8; 16], y: [u8; 16]) -> [u8; 16] {
        let (x, mut v, mut z) = (u128::from_be_bytes(x), u128::from_be_bytes(y), 0u128);
        for i in 0..128 {
            if x >> (127 - i) & 1 == 1 {
                z ^= v;
            }
            v = (v >> 1) ^ if v & 1 == 1 { 0xe1 << 120 } else { 0 };
        }
        z.to_be_bytes()
    }

    fn referencia(h: [u8; 16], mut y: [u8; 16], datos: &[u8]) -> [u8; 16] {
        for trozo in datos.chunks(16) {
            for (i, &b) in trozo.iter().enumerate() {
                y[i] ^= b;
            }
            y = producto(y, h);
        }
        y
    }

    #[test]
    fn contra_el_producto_bit_a_bit() {
        let Some(t) = Pclmulqdq::detect() else { return };
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut azar = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        };
        // Subclaves con todos los bits, ninguno, solo los extremos y al azar.
        let mut claves = [[0u8; 16], [0xff; 16], [0; 16], [0; 16], [0; 16], [0; 16]];
        claves[2][0] = 0x80;
        claves[3][15] = 1;
        claves[4] = core::array::from_fn(|_| azar());
        claves[5] = core::array::from_fn(|_| azar());
        let datos: [u8; 400] = core::array::from_fn(|i| if i < 48 { 0xff } else { azar() });
        for h in claves {
            let mut tabla = [[0u8; 16]; POTENCIAS];
            preparar(t, &h, &mut tabla);
            for inicio in [[0u8; 16], [0xff; 16], claves[4]] {
                for len in 0..=datos.len() - 3 {
                    for d in [0, 3] {
                        let mut y = inicio;
                        acumular(t, &tabla, &mut y, &datos[d..d + len]);
                        assert_eq!(y, referencia(h, inicio, &datos[d..d + len]), "H {h:02x?}, {len} bytes desde {d}");
                    }
                }
            }
        }
    }
}
