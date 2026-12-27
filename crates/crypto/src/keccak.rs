//! SHA-3 y SHAKE (FIPS 202) en Rust seguro: la permutacion Keccak-f[1600] y la esponja, con
//! absorcion y exprimido incrementales.
//!
//! Sin tablas indexadas por datos ni ramas que dependan del contenido (solo de las longitudes), asi
//! que puede resumir secretos. El estado se borra al soltarse.

use crate::wipe_u64;

/// Constantes de ronda de iota (FIPS 202, 3.2.5).
const RC: [u64; 24] = [
    0x0000000000000001,
    0x0000000000008082,
    0x800000000000808a,
    0x8000000080008000,
    0x000000000000808b,
    0x0000000080000001,
    0x8000000080008081,
    0x8000000000008009,
    0x000000000000008a,
    0x0000000000000088,
    0x0000000080008009,
    0x000000008000000a,
    0x000000008000808b,
    0x800000000000008b,
    0x8000000000008089,
    0x8000000000008003,
    0x8000000000008002,
    0x8000000000000080,
    0x000000000000800a,
    0x800000008000000a,
    0x8000000080008081,
    0x8000000000008080,
    0x0000000080000001,
    0x8000000080008008,
];

/// rho y pi a la vez (FIPS 202, 3.2.2 y 3.2.3): el ciclo de los 24 carriles que se mueven, empezando
/// por (1, 0), como (destino, rotacion). Se calcula al compilar.
const RHO_PI: [(usize, u32); 24] = {
    let mut out = [(0, 0); 24];
    let (mut x, mut y, mut t) = (1, 0, 0);
    while t < 24 {
        (x, y) = (y, (2 * x + 3 * y) % 5);
        out[t] = (x + 5 * y, ((t as u32 + 1) * (t as u32 + 2) / 2) % 64);
        t += 1;
    }
    out
};

/// Las 24 rondas; el carril (x, y) es `a[x + 5 * y]`.
fn permute(a: &mut [u64; 25]) {
    for &rc in &RC {
        // theta
        let c: [u64; 5] = std::array::from_fn(|x| a[x] ^ a[x + 5] ^ a[x + 10] ^ a[x + 15] ^ a[x + 20]);
        let d = [c[4] ^ c[1].rotate_left(1), c[0] ^ c[2].rotate_left(1), c[1] ^ c[3].rotate_left(1), c[2] ^ c[4].rotate_left(1), c[3] ^ c[0].rotate_left(1)];
        for row in a.as_chunks_mut::<5>().0 {
            for (v, d) in row.iter_mut().zip(&d) {
                *v ^= d;
            }
        }
        // rho y pi
        let mut lane = a[1];
        for &(to, by) in &RHO_PI {
            let next = a[to];
            a[to] = lane.rotate_left(by);
            lane = next;
        }
        // chi
        for row in a.as_chunks_mut::<5>().0 {
            let [r0, r1, r2, r3, r4] = *row;
            *row = [r0 ^ (!r1 & r2), r1 ^ (!r2 & r3), r2 ^ (!r3 & r4), r3 ^ (!r4 & r0), r4 ^ (!r0 & r1)];
        }
        // iota
        a[0] ^= rc;
    }
}

/// Esponja Keccak que aun admite datos.
pub struct Keccak {
    st: [u64; 25],
    /// Bytes por bloque.
    rate: usize,
    pos: usize,
    /// Bits de dominio con el primero del relleno.
    suffix: u8,
}

impl Keccak {
    fn new(rate: usize, suffix: u8) -> Keccak {
        Keccak { st: [0; 25], rate, pos: 0, suffix }
    }

    pub fn sha3_256() -> Keccak {
        Keccak::new(136, 0x06)
    }

    pub fn sha3_512() -> Keccak {
        Keccak::new(72, 0x06)
    }

    pub fn shake128() -> Keccak {
        Keccak::new(168, 0x1f)
    }

    pub fn shake256() -> Keccak {
        Keccak::new(136, 0x1f)
    }

    pub fn absorb(&mut self, data: &[u8]) {
        for &b in data {
            self.st[self.pos / 8] ^= u64::from(b) << (8 * (self.pos % 8));
            self.pos += 1;
            if self.pos == self.rate {
                permute(&mut self.st);
                self.pos = 0;
            }
        }
    }

    /// Cierra la absorcion (relleno `pad10*1`). En SHA3-256 y SHA3-512 el resumen son los primeros
    /// 32 o 64 bytes; en SHAKE, los que se pidan.
    pub fn finish(mut self) -> Xof {
        self.st[self.pos / 8] ^= u64::from(self.suffix) << (8 * (self.pos % 8));
        let last = self.rate - 1;
        self.st[last / 8] ^= 0x80 << (8 * (last % 8));
        permute(&mut self.st);
        Xof { st: self.st, rate: self.rate, pos: 0 }
    }
}

impl Drop for Keccak {
    fn drop(&mut self) {
        wipe_u64(&mut self.st);
    }
}

/// Esponja cerrada: solo se exprime.
pub struct Xof {
    st: [u64; 25],
    rate: usize,
    pos: usize,
}

impl Xof {
    /// Los siguientes `out.len()` bytes de la salida.
    pub fn squeeze(&mut self, out: &mut [u8]) {
        for o in out {
            if self.pos == self.rate {
                permute(&mut self.st);
                self.pos = 0;
            }
            *o = (self.st[self.pos / 8] >> (8 * (self.pos % 8))) as u8;
            self.pos += 1;
        }
    }
}

impl Drop for Xof {
    fn drop(&mut self) {
        wipe_u64(&mut self.st);
    }
}

/// Exprime en `out` la esponja que ha absorbido `parts`, una detras de otra.
fn digest(mut k: Keccak, parts: &[&[u8]], out: &mut [u8]) {
    for p in parts {
        k.absorb(p);
    }
    k.finish().squeeze(out);
}

/// SHA3-256 de la concatenacion de `parts`.
pub fn sha3_256(parts: &[&[u8]]) -> [u8; 32] {
    let mut out = [0u8; 32];
    digest(Keccak::sha3_256(), parts, &mut out);
    out
}

/// SHA3-512 de la concatenacion de `parts`.
pub fn sha3_512(parts: &[&[u8]]) -> [u8; 64] {
    let mut out = [0u8; 64];
    digest(Keccak::sha3_512(), parts, &mut out);
    out
}

/// SHAKE256 de la concatenacion de `parts`, con la longitud de `out`.
pub fn shake256(parts: &[&[u8]], out: &mut [u8]) {
    digest(Keccak::shake256(), parts, out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    /// Ejemplos de NIST para FIPS 202 (csrc.nist.gov, "Examples with Intermediate Values"): el mensaje
    /// vacio, "abc" (FIPS 202 sobre SHA-3) y 1600 bits de 0xA3.
    #[test]
    fn vectores_sha3() {
        let a3 = [0xa3u8; 200];
        let cases: [(&[u8], &str, &str); 3] = [
            (
                b"",
                "a7ffc6f8bf1ed76651c14756a061d662f580ff4de43b49fa82d80a4b80f8434a",
                "a69f73cca23a9ac5c8b567dc185a756e97c982164fe25859e0d1dcc1475c80a615b2123af1f5f94c11e3e9402c3ac558f500199d95b6d3e301758586281dcd26",
            ),
            (
                b"abc",
                "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532",
                "b751850b1a57168a5693cd924b6b096e08f621827444f70d884f5d0240d2712e10e116e9192af3c91a7ec57647e3934057340b4cf408d5a56592f8274eec53f0",
            ),
            (
                &a3,
                "79f38adec5c20307a98ef76e8324afbfd46cfd81b22e3973c65fa1bd9de31787",
                "e76dfad22084a8b1467fcf2ffa58361bec7628edf5f3fdc0e4805dc48caeeca81b7c13c30adf52a3659584739a2df46be589c51ca1a4a8416df6545a1ce8ba00",
            ),
        ];
        for (m, d256, d512) in cases {
            assert_eq!(hex(&sha3_256(&[m])), d256);
            assert_eq!(hex(&sha3_512(&[m])), d512);
        }
    }

    /// Ejemplos de NIST para FIPS 202: los 32 primeros bytes y los 32 ultimos de 512.
    #[test]
    fn vectores_shake() {
        let a3 = [0xa3u8; 200];
        type Case<'a> = (fn() -> Keccak, &'a [u8], &'a str, &'a str);
        let cases: [Case; 4] = [
            (
                Keccak::shake128,
                b"",
                "7f9c2ba4e88f827d616045507605853ed73b8093f6efbc88eb1a6eacfa66ef26",
                "43e41b45a653f2a5c4492c1add544512dda2529833462b71a41a45be97290b6f",
            ),
            (
                Keccak::shake128,
                &a3,
                "131ab8d2b594946b9c81333f9bb6e0ce75c3b93104fa3469d3917457385da037",
                "44c9fb359fd56ac0a9a75a743cff6862f17d7259ab075216c0699511643b6439",
            ),
            (
                Keccak::shake256,
                b"",
                "46b9dd2b0ba88d13233b3feb743eeb243fcd52ea62b81b82b50c27646ed5762f",
                "ab0bae316339894304e35877b0c28a9b1fd166c796b9cc258a064a8f57e27f2a",
            ),
            (
                Keccak::shake256,
                &a3,
                "cd8a920ed141aa0407a22d59288652e9d9f1a7ee0c1e7c1ca699424da84a904d",
                "6a1a9d7846436e4dca5728b6f760eef0ca92bf0be5615e96959d767197a0beeb",
            ),
        ];
        for (new, m, first, last) in cases {
            let mut k = new();
            k.absorb(m);
            let mut out = [0u8; 512];
            k.finish().squeeze(&mut out);
            assert_eq!(hex(&out[..32]), first);
            assert_eq!(hex(&out[480..]), last);
        }
    }

    /// Absorber y exprimir a trozos de cualquier tamano da lo mismo que de una vez.
    #[test]
    fn a_trozos() {
        let data: Vec<u8> = (0..700u32).map(|i| (i * 7) as u8).collect();
        for new in [Keccak::sha3_256, Keccak::sha3_512, Keccak::shake128, Keccak::shake256] {
            let mut whole = new();
            whole.absorb(&data);
            let mut want = [0u8; 500];
            whole.finish().squeeze(&mut want);
            for step in [1, 3, 71, 72, 73, 135, 136, 137, 168, 169] {
                let mut k = new();
                for c in data.chunks(step) {
                    k.absorb(c);
                }
                let mut got = [0u8; 500];
                let mut x = k.finish();
                for c in got.chunks_mut(step) {
                    x.squeeze(c);
                }
                assert_eq!(got, want, "paso {step}");
            }
        }
    }
}
