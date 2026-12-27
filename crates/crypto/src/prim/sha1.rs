//! SHA-1 (FIPS 180-4, 6.1) en Rust seguro: WebCrypto lo sigue pidiendo (HMAC, PBKDF2 y RSA con SHA-1) y WebSocket
//! tambien. No vale para firmar nada nuevo. Como el SHA-2 de [`sha2`](super::sha2), sin tablas indexadas por datos ni
//! ramas que dependan del contenido.

use super::camino::{self, ShaNi, sha};
use super::sha2::Hasher;
use crate::{Hash, wipe_words};

/// Valor inicial (FIPS 180-4, 5.3.1).
const IV: [u32; 5] = [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476, 0xc3d2e1f0];

/// Constante de cada tramo de 20 rondas (FIPS 180-4, 4.2.1).
const K: [u32; 4] = [0x5a827999, 0x6ed9eba1, 0x8f1bbcdc, 0xca62c1d6];

/// SHA-1 incremental.
#[derive(Clone)]
pub struct Sha1 {
    h: [u32; 5],
    buf: [u8; 64],
    n: usize,
    len: u64,
    /// Con las extensiones SHA.
    cpu: Option<ShaNi>,
}

impl Default for Sha1 {
    fn default() -> Sha1 {
        Sha1::new()
    }
}

impl Sha1 {
    pub fn new() -> Sha1 {
        Sha1 { h: IV, buf: [0; 64], n: 0, len: 0, cpu: camino::shani() }
    }

    /// Resumen de `data` de una vez.
    pub fn digest(data: &[u8]) -> [u8; 20] {
        let mut s = Sha1::new();
        s.update(data);
        s.finish()
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.len = self.len.wrapping_add(data.len() as u64);
        if self.n > 0 {
            let take = (64 - self.n).min(data.len());
            self.buf[self.n..self.n + take].copy_from_slice(&data[..take]);
            self.n += take;
            data = &data[take..];
            if self.n < 64 {
                return;
            }
            let block = self.buf;
            comprimir(self.cpu, &mut self.h, &[block]);
            self.n = 0;
        }
        let (blocks, rest) = data.as_chunks::<64>();
        comprimir(self.cpu, &mut self.h, blocks);
        self.buf[..rest.len()].copy_from_slice(rest);
        self.n = rest.len();
    }

    /// Relleno de FIPS 180-4, 5.1.1: un `1`, ceros y la longitud en bits en 64 bits.
    pub fn finish(mut self) -> [u8; 20] {
        let bits = self.len.wrapping_mul(8);
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let zeros = (119 - self.n) % 64;
        pad[1 + zeros..9 + zeros].copy_from_slice(&bits.to_be_bytes());
        self.update(&pad[..9 + zeros]);
        let mut out = [0u8; 20];
        for (o, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.h) {
            o.copy_from_slice(&w.to_be_bytes());
        }
        out
    }
}

impl Sha1 {
    /// El camino que sigue este resumen.
    #[cfg(any(test, feature = "pruebas"))]
    pub fn camino(&self) -> camino::Camino {
        if self.cpu.is_some() { camino::Camino::Cpu } else { camino::Camino::Portatil }
    }
}

impl Drop for Sha1 {
    fn drop(&mut self) {
        wipe_words(&mut self.h);
        wipe_words(&mut self.buf);
    }
}

/// Los bloques por el camino de cada resumen.
fn comprimir(cpu: Option<ShaNi>, h: &mut [u32; 5], blocks: &[[u8; 64]]) {
    match cpu {
        Some(t) => sha::sha1(t, h, blocks),
        None => {
            for block in blocks {
                compress(h, block);
            }
        }
    }
}

fn compress(h: &mut [u32; 5], block: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (w, b) in w.iter_mut().zip(block.as_chunks::<4>().0) {
        *w = u32::from_be_bytes(*b);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *h;
    for (i, w) in w.iter().enumerate() {
        // Las funciones de FIPS 180-4, 4.1.1: Ch, Parity, Maj y Parity. La ramificacion es por el numero de ronda.
        let f = match i / 20 {
            0 => (b & c) ^ (!b & d),
            2 => (b & c) ^ (b & d) ^ (c & d),
            _ => b ^ c ^ d,
        };
        let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(K[i / 20]).wrapping_add(*w);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = t;
    }
    for (x, y) in h.iter_mut().zip([a, b, c, d, e]) {
        *x = x.wrapping_add(y);
    }
    wipe_words(&mut w);
}

/// Resumen incremental de cualquiera de las funciones de WebCrypto.
#[derive(Clone)]
pub(crate) enum Resumen {
    Sha1(Sha1),
    Sha2(Hasher),
}

impl Resumen {
    pub(crate) fn nuevo(h: Hash) -> Resumen {
        match h.clase() {
            Some(c) => Resumen::Sha2(Hasher::new(c)),
            None => Resumen::Sha1(Sha1::new()),
        }
    }

    pub(crate) fn update(&mut self, data: &[u8]) {
        match self {
            Resumen::Sha1(s) => s.update(data),
            Resumen::Sha2(s) => s.update(data),
        }
    }

    /// Escribe el resumen en `out`, que mide lo que el, sin reservar memoria.
    pub(crate) fn finish_en(self, out: &mut [u8]) {
        match self {
            Resumen::Sha1(s) => out.copy_from_slice(&s.finish()),
            Resumen::Sha2(s) => s.finish_en(out),
        }
    }

    pub(crate) fn finish(self) -> Vec<u8> {
        match self {
            Resumen::Sha1(s) => s.finish().to_vec(),
            Resumen::Sha2(s) => s.finish(),
        }
    }
}
