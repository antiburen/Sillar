//! Rondas de AES (FIPS 197) con AES-NI. La expansion de la clave la hace quien llama: aqui entran las claves de
//! ronda como bytes (11, 13 o 15 de 16). Las instrucciones tardan lo mismo con cualquier dato; las ramas solo
//! dependen de longitudes.
//!
//! `aesenc` tarda varios ciclos pero admite una nueva en cada uno: los bloques independientes van de ocho en ocho.

// Bucles con indices: dentro de una funcion acelerada los adaptadores de iteradores no siempre se integran (ver `simd`).
#![allow(clippy::needless_range_loop)]

use crate::simd::{load128, store128};
use core::arch::x86_64::*;

/// Bloques a la vez.
const CARRILES: usize = 8;

/// Todas las rondas sobre los `$n` bloques de `$x`. Las dos ultimas instrucciones eligen cifrar o descifrar.
macro_rules! rondas {
    ($x:ident, $n:expr, $claves:ident, $ronda:ident, $final:ident) => {{
        let [primera, medias @ .., ultima] = $claves else { unreachable!() };
        let k = load128(primera);
        for i in 0..$n {
            $x[i] = _mm_xor_si128($x[i], k);
        }
        for k in medias {
            let k = load128(k);
            for i in 0..$n {
                $x[i] = $ronda($x[i], k);
            }
        }
        let k = load128(ultima);
        for i in 0..$n {
            $x[i] = $final($x[i], k);
        }
    }};
}

/// `$bloques` en su sitio, de ocho en ocho y los que sobren de uno en uno.
macro_rules! en_su_sitio {
    ($bloques:ident, $claves:ident, $ronda:ident, $final:ident) => {{
        assert!($claves.len() >= 2, "faltan claves de ronda");
        let (grupos, resto) = $bloques.as_chunks_mut::<CARRILES>();
        for g in grupos {
            let mut x = [_mm_setzero_si128(); CARRILES];
            for i in 0..CARRILES {
                x[i] = load128(&g[i]);
            }
            rondas!(x, CARRILES, $claves, $ronda, $final);
            for i in 0..CARRILES {
                store128(&mut g[i], x[i]);
            }
        }
        for b in resto {
            let mut x = [load128(b)];
            rondas!(x, 1, $claves, $ronda, $final);
            store128(b, x[0]);
        }
    }};
}

crate::simd_fn! {
    /// Cifra cada bloque en su sitio con las claves de ronda de la norma.
    pub fn cifrar(AesNi; claves: &[[u8; 16]], bloques: &mut [[u8; 16]]) {
        en_su_sitio!(bloques, claves, _mm_aesenc_si128, _mm_aesenclast_si128);
    }
}

crate::simd_fn! {
    /// Descifra cada bloque en su sitio. `inversas` son las claves que da [`invertir`].
    pub fn descifrar(AesNi; inversas: &[[u8; 16]], bloques: &mut [[u8; 16]]) {
        en_su_sitio!(bloques, inversas, _mm_aesdec_si128, _mm_aesdeclast_si128);
    }
}

crate::simd_fn! {
    /// Las claves del cifrado inverso equivalente (FIPS 197, 5.3.5): las de cifrar al reves, con `InvMixColumns` en las
    /// intermedias. Las dos listas miden lo mismo.
    pub fn invertir(AesNi; claves: &[[u8; 16]], inversas: &mut [[u8; 16]]) {
        assert!(claves.len() >= 2 && claves.len() == inversas.len(), "claves de ronda de otra longitud");
        let ultima = claves.len() - 1;
        for i in 0..=ultima {
            let k = load128(&claves[ultima - i]);
            store128(&mut inversas[i], if i == 0 || i == ultima { k } else { _mm_aesimc_si128(k) });
        }
    }
}

crate::simd_fn! {
    /// Modo contador de GCM (SP 800-38D, 6.5): XOR de `datos`, de cualquier longitud, con el cifrado de los bloques
    /// `bloque[..12] || contador + i`, con el contador en 32 bits big-endian que da la vuelta.
    pub fn ctr32(AesNi; claves: &[[u8; 16]], bloque: &[u8; 16], contador: u32, datos: &mut [u8]) {
        assert!(claves.len() >= 2, "faltan claves de ronda");
        let base = load128(bloque);
        let mut n = contador;
        let (grupos, resto) = datos.as_chunks_mut::<{ 16 * CARRILES }>();
        for g in grupos {
            let mut x = [base; CARRILES];
            for i in 0..CARRILES {
                x[i] = _mm_insert_epi32::<3>(base, n.wrapping_add(i as u32).swap_bytes() as i32);
            }
            rondas!(x, CARRILES, claves, _mm_aesenc_si128, _mm_aesenclast_si128);
            let (b, _) = g.as_chunks_mut::<16>();
            for i in 0..CARRILES {
                let d = _mm_xor_si128(load128(&b[i]), x[i]);
                store128(&mut b[i], d);
            }
            n = n.wrapping_add(CARRILES as u32);
        }
        for trozo in resto.chunks_mut(16) {
            let mut x = [_mm_insert_epi32::<3>(base, n.swap_bytes() as i32)];
            rondas!(x, 1, claves, _mm_aesenc_si128, _mm_aesenclast_si128);
            // Solo el flujo de los bytes que hay: el resto no llega a escribirse en memoria.
            let posiciones = _mm_setr_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
            let usados = _mm_cmplt_epi8(posiciones, _mm_set1_epi8(trozo.len() as i8));
            let mut b = [0u8; 16];
            b[..trozo.len()].copy_from_slice(trozo);
            let d = _mm_xor_si128(load128(&b), _mm_and_si128(x[0], usados));
            store128(&mut b, d);
            trozo.copy_from_slice(&b[..trozo.len()]);
            n = n.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::simd::AesNi;

    /// Producto en GF(2^8) de FIPS 197, 4.2.
    fn por(a: u8, mut b: u8) -> u8 {
        let (mut r, mut a) = (0, a);
        while b != 0 {
            if b & 1 != 0 {
                r ^= a;
            }
            a = (a << 1) ^ if a & 0x80 != 0 { 0x1b } else { 0 };
            b >>= 1;
        }
        r
    }

    /// Una ronda de cifrar por su definicion (SubBytes, ShiftRows, MixColumns y la clave), sin tablas copiadas.
    fn ronda(caja: &[u8; 256], s: [u8; 16], k: &[u8; 16], mezcla: bool) -> [u8; 16] {
        let t: [u8; 16] = core::array::from_fn(|i| caja[usize::from(s[(i + 4 * (i % 4)) % 16])]);
        core::array::from_fn(|i| {
            let (c, f) = (i / 4 * 4, i % 4);
            let a = |d: usize| t[c + (f + d) % 4];
            k[i] ^ if mezcla { por(a(0), 2) ^ por(a(1), 3) ^ a(2) ^ a(3) } else { a(0) }
        })
    }

    /// La S-box por su definicion: el inverso en GF(2^8) y la transformacion afin.
    fn caja() -> [u8; 256] {
        core::array::from_fn(|x| {
            let inv = (1..=255u8).find(|&y| por(x as u8, y) == 1).unwrap_or(0);
            inv ^ inv.rotate_left(1) ^ inv.rotate_left(2) ^ inv.rotate_left(3) ^ inv.rotate_left(4) ^ 0x63
        })
    }

    fn referencia(caja: &[u8; 256], claves: &[[u8; 16]], b: [u8; 16]) -> [u8; 16] {
        let mut s: [u8; 16] = core::array::from_fn(|i| b[i] ^ claves[0][i]);
        for (r, k) in claves.iter().enumerate().skip(1) {
            s = ronda(caja, s, k, r + 1 < claves.len());
        }
        s
    }

    fn claves() -> [[u8; 16]; 15] {
        core::array::from_fn(|r| core::array::from_fn(|i| (r * 67 + i * 29 + 5) as u8))
    }

    #[test]
    fn cifrar_contra_la_definicion_y_descifrar_lo_cifrado() {
        let Some(t) = AesNi::detect() else { return };
        let (todas, caja) = (claves(), caja());
        for n in [2, 11, 13, 15] {
            let k = &todas[..n];
            let mut inv = [[0u8; 16]; 15];
            invertir(t, k, &mut inv[..n]);
            let claro: [[u8; 16]; 19] = core::array::from_fn(|b| core::array::from_fn(|i| (b * 16 + i) as u8));
            for bloques in 0..=19 {
                let mut x = claro;
                cifrar(t, k, &mut x[..bloques]);
                for b in 0..19 {
                    let quiero = if b < bloques { referencia(&caja, k, claro[b]) } else { claro[b] };
                    assert_eq!(x[b], quiero, "{n} claves, {bloques} bloques, {b}");
                }
                descifrar(t, &inv[..n], &mut x[..bloques]);
                assert_eq!(x, claro, "{n} claves, {bloques} bloques");
            }
        }
    }

    #[test]
    fn contador_en_todas_las_longitudes_y_al_dar_la_vuelta() {
        let Some(t) = AesNi::detect() else { return };
        let k = &claves()[..11];
        let bloque: [u8; 16] = core::array::from_fn(|i| 0xf0 | i as u8);
        let caja = caja();
        for contador in [0, 2, 0xff, u32::MAX - 3, u32::MAX] {
            // El flujo de los 19 bloques que caben en 300 bytes, por la definicion.
            let flujo: [[u8; 16]; 19] = core::array::from_fn(|n| {
                let mut c = bloque;
                c[12..].copy_from_slice(&contador.wrapping_add(n as u32).to_be_bytes());
                referencia(&caja, k, c)
            });
            for len in 0..=300 {
                let mut x: [u8; 320] = core::array::from_fn(|i| (i * 7) as u8);
                ctr32(t, k, &bloque, contador, &mut x[1..1 + len]);
                for (i, &v) in x.iter().enumerate() {
                    let claro = (i * 7) as u8;
                    let quiero = if i == 0 || i > len { claro } else { claro ^ flujo[(i - 1) / 16][(i - 1) % 16] };
                    assert_eq!(v, quiero, "contador {contador}, {len} bytes, posicion {i}");
                }
            }
        }
    }

    #[test]
    #[should_panic(expected = "faltan claves de ronda")]
    fn sin_claves_no_deja_los_datos_en_claro_en_silencio() {
        match AesNi::detect() {
            Some(t) => cifrar(t, &[], &mut [[0; 16]]),
            None => panic!("faltan claves de ronda"),
        }
    }
}
