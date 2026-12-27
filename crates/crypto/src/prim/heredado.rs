//! HEREDADO, roto como resumen: solo para formatos que lo fijan (la clave del manejador de seguridad estandar de PDF,
//! ISO 32000 7.6.4) y para comprobar sumas publicadas. Nunca se ofrece a WebCrypto ni se usa para nada mas.
//!
//! MD5 (RFC 1321) en Rust seguro, sin tablas indexadas por datos ni ramas que dependan del contenido.

use crate::wipe_words;

/// Desplazamientos de cada ronda (RFC 1321, 3.4).
const S: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];

/// La tabla `T` de RFC 1321, 3.4: `T[i]` es la parte entera de `2^32 * abs(sin(i))`, con `i` de 1 a 64 en radianes.
#[rustfmt::skip]
const T: [u32; 64] = [
    0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
    0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
    0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
    0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
    0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
    0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
    0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
    0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
];

/// MD5 incremental.
#[derive(Clone)]
pub struct Md5 {
    h: [u32; 4],
    buf: [u8; 64],
    n: usize,
    len: u64,
}

impl Default for Md5 {
    fn default() -> Md5 {
        Md5::new()
    }
}

impl Md5 {
    pub fn new() -> Md5 {
        // Valor inicial (RFC 1321, 3.3).
        Md5 { h: [0x67452301, 0xefcdab89, 0x98badcfe, 0x10325476], buf: [0; 64], n: 0, len: 0 }
    }

    /// Resumen de `data` de una vez.
    pub fn digest(data: &[u8]) -> [u8; 16] {
        let mut s = Md5::new();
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
            compress(&mut self.h, &block);
            self.n = 0;
        }
        let (blocks, rest) = data.as_chunks::<64>();
        for block in blocks {
            compress(&mut self.h, block);
        }
        self.buf[..rest.len()].copy_from_slice(rest);
        self.n = rest.len();
    }

    /// Relleno de RFC 1321, 3.1 y 3.2: un `1`, ceros y la longitud en bits en 64 bits, en little-endian.
    pub fn finish(mut self) -> [u8; 16] {
        let bits = self.len.wrapping_mul(8);
        let mut pad = [0u8; 72];
        pad[0] = 0x80;
        let zeros = (119 - self.n) % 64;
        pad[1 + zeros..9 + zeros].copy_from_slice(&bits.to_le_bytes());
        self.update(&pad[..9 + zeros]);
        let mut out = [0u8; 16];
        for (o, w) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.h) {
            o.copy_from_slice(&w.to_le_bytes());
        }
        out
    }
}

impl Drop for Md5 {
    fn drop(&mut self) {
        wipe_words(&mut self.h);
        wipe_words(&mut self.buf);
    }
}

fn compress(h: &mut [u32; 4], block: &[u8; 64]) {
    let mut x = [0u32; 16];
    for (x, b) in x.iter_mut().zip(block.as_chunks::<4>().0) {
        *x = u32::from_le_bytes(*b);
    }
    let [mut a, mut b, mut c, mut d] = *h;
    for i in 0..64 {
        // Las funciones F, G, H e I y el orden de las palabras de cada ronda (RFC 1321, 3.4).
        let (f, k) = match i / 16 {
            0 => ((b & c) | (!b & d), i),
            1 => ((b & d) | (c & !d), (5 * i + 1) % 16),
            2 => (b ^ c ^ d, (3 * i + 5) % 16),
            _ => (c ^ (b | !d), (7 * i) % 16),
        };
        let t = a.wrapping_add(f).wrapping_add(x[k]).wrapping_add(T[i]);
        a = d;
        d = c;
        c = b;
        b = b.wrapping_add(t.rotate_left(S[i / 16][i % 4]));
    }
    for (x, y) in h.iter_mut().zip([a, b, c, d]) {
        *x = x.wrapping_add(y);
    }
    wipe_words(&mut x);
}

/// RC4 con claves de 5 a 16 bytes (`None` con otras). Cifrar y descifrar son la misma operacion.
///
/// Su permutacion se indexa con valores secretos: aqui cada lectura y cada escritura en una posicion secreta recorre
/// los 256 bytes, sin ramas ni indices que dependan de la clave.
pub(crate) fn rc4(key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    if !(5..=16).contains(&key.len()) {
        return None;
    }
    let mut s = [0u8; 256];
    s.iter_mut().zip(0..=255u8).for_each(|(s, v)| *s = v);
    let mut j = 0u8;
    for i in 0..256 {
        let a = s[i];
        j = j.wrapping_add(a).wrapping_add(key[i % key.len()]);
        s[i] = cambiar(&mut s, j, a);
    }
    let mut out = data.to_vec();
    j = 0;
    for (n, byte) in out.iter_mut().enumerate() {
        // `i` es publico: la cuenta de los bytes.
        let i = usize::from((n as u8).wrapping_add(1));
        let a = s[i];
        j = j.wrapping_add(a);
        let b = cambiar(&mut s, j, a);
        s[i] = b;
        *byte ^= leer(&s, a.wrapping_add(b));
    }
    wipe_words(&mut s);
    Some(out)
}

/// Todo unos si `a == b`; si no, cero. Sin ramas.
fn igual(a: u8, b: u8) -> u8 {
    (u16::from(a ^ b).wrapping_sub(1) >> 8) as u8
}

/// `s[en]`, sin que `en` se vea en la direccion leida.
fn leer(s: &[u8; 256], en: u8) -> u8 {
    let en = std::hint::black_box(en);
    // Sobre los 256 de la tabla y con `enumerate`: el compilador lo hace de 16 en 16 (con `zip(0..=255)`, no).
    let mut r = 0;
    for (k, &v) in s.iter().enumerate() {
        r |= v & igual(k as u8, en);
    }
    r
}

/// Pone `v` en `s[en]` y devuelve lo que habia, como [`leer`].
fn cambiar(s: &mut [u8; 256], en: u8, v: u8) -> u8 {
    let en = std::hint::black_box(en);
    let mut habia = 0;
    for (k, x) in s.iter_mut().enumerate() {
        let m = igual(k as u8, en);
        habia |= *x & m;
        *x = (*x & !m) | (v & m);
    }
    habia
}
