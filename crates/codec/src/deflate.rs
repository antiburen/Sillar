//! Compresor DEFLATE sencillo: LZ77 con cadenas de hash, emision perezosa y bloques
//! Huffman dinamicos/fijos (o almacenados si no compensa). Pensado para la cache y PNG.
//! El nivel 1 busca mucho menos (una candidata y nada de cadenas) para quien mira el tiempo
//! antes que el tamano, como PNG al exportar un lienzo.

use crate::checksum::{adler32, crc32};

const WSIZE: usize = 32768;
const HASH_BITS: u32 = 15;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const MAX_TOKENS: usize = 1 << 15;
const SEGMENT: usize = 1 << 30;

const LBASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DBASE: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DEXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];
const CL_ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// Tamano de la tabla del nivel 1.
const FAST_BITS: u32 = 15;

/// DEFLATE crudo con nivel por defecto (6).
pub fn compress(data: &[u8]) -> Vec<u8> {
    compress_level(data, 6)
}

/// DEFLATE crudo. `level` 0 (almacenado), 1 (rapido) o de 2 a 9 (mas esfuerzo de busqueda).
pub fn compress_level(data: &[u8], level: u8) -> Vec<u8> {
    let level = level.min(9);
    let mut w = BitWriter { out: Vec::with_capacity(data.len() / 2 + 16), acc: 0, n: 0 };
    if data.is_empty() {
        w.bits(1, 1);
        w.bits(1, 2);
        w.bits(0, 7);
        return w.finish();
    }
    let nseg = data.len().div_ceil(SEGMENT);
    for (si, seg) in data.chunks(SEGMENT).enumerate() {
        compress_segment(seg, level, si + 1 == nseg, &mut w);
    }
    w.finish()
}

/// Flujo zlib (RFC 1950).
pub fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut o = vec![0x78, 0x9c];
    o.extend_from_slice(&compress(data));
    o.extend_from_slice(&adler32(data).to_be_bytes());
    o
}

/// Flujo gzip (RFC 1952) de un miembro, sin metadatos (ni nombre ni fecha).
pub fn gzip_compress(data: &[u8]) -> Vec<u8> {
    let mut o = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255];
    o.extend_from_slice(&compress(data));
    o.extend_from_slice(&crc32(data).to_le_bytes());
    o.extend_from_slice(&(data.len() as u32).to_le_bytes());
    o
}

struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    /// Anade los `k` (<= 32) bits bajos de `v`; los escribe de cuatro en cuatro bytes.
    #[inline]
    fn bits(&mut self, v: u32, k: u32) {
        self.acc |= (v as u64) << self.n;
        self.n += k;
        if self.n >= 32 {
            self.out.extend_from_slice(&(self.acc as u32).to_le_bytes());
            self.acc >>= 32;
            self.n -= 32;
        }
    }
    fn align(&mut self) {
        let left = self.n.div_ceil(8) as usize;
        self.out.extend_from_slice(&self.acc.to_le_bytes()[..left]);
        self.acc = 0;
        self.n = 0;
    }
    fn finish(mut self) -> Vec<u8> {
        self.align();
        self.out
    }
}

fn hash3(d: &[u8], i: usize) -> usize {
    let v = (d[i] as u32) | (d[i + 1] as u32) << 8 | (d[i + 2] as u32) << 16;
    (v.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
}

/// El simbolo de cada longitud (menos 3).
static LEN_SYMS: [u8; 256] = {
    let mut t = [0u8; 256];
    let (mut len, mut s) = (0, 0);
    while len < 256 {
        while s + 1 < 29 && LBASE[s + 1] as usize <= len + MIN_MATCH {
            s += 1;
        }
        t[len] = s as u8;
        len += 1;
    }
    t
};

/// El simbolo de cada distancia menos 1: las de hasta 256 directas y, desde ahi, de 128 en 128
/// (a partir de 256 todos los simbolos empiezan en multiplo de 128).
static DIST_SYMS: [u8; 512] = {
    let mut t = [0u8; 512];
    let (mut i, mut s) = (0, 0);
    while i < 512 {
        let d = if i < 256 { i } else { (i - 256) << 7 } + 1;
        if i == 256 {
            s = 0;
        }
        while s + 1 < 30 && DBASE[s + 1] as usize <= d {
            s += 1;
        }
        t[i] = s as u8;
        i += 1;
    }
    t
};

#[inline]
fn len_sym(len: usize) -> usize {
    LEN_SYMS[(len - MIN_MATCH) & 0xff] as usize
}

#[inline]
fn dist_sym(d: usize) -> usize {
    let d = d - 1;
    DIST_SYMS[if d < 256 { d } else { 256 + (d >> 7) }] as usize
}

struct Matcher<'a> {
    d: &'a [u8],
    head: Vec<u32>,
    prev: Vec<u32>,
    chain: usize,
}

impl Matcher<'_> {
    fn insert(&mut self, i: usize) {
        if i + MIN_MATCH <= self.d.len() {
            let h = hash3(self.d, i);
            self.prev[i & (WSIZE - 1)] = self.head[h];
            self.head[h] = i as u32 + 1;
        }
    }

    /// [`Matcher::insert`] de cada posicion de `from..to`, sin comprobar limites en cada una:
    /// las coincidencias largas (tiras de ceros) se apuntan asi.
    fn insert_run(&mut self, from: usize, to: usize) {
        let to = to.min(self.d.len().saturating_sub(MIN_MATCH - 1));
        let (Some(head), Some(prev)) = (self.head.first_chunk_mut::<{ 1 << HASH_BITS }>(), self.prev.first_chunk_mut::<WSIZE>()) else { return };
        if from >= to {
            return;
        }
        for (k, bytes) in self.d[from..to + MIN_MATCH - 1].windows(MIN_MATCH).enumerate() {
            let h = hash3(bytes, 0);
            let i = from + k;
            prev[i & (WSIZE - 1)] = head[h];
            head[h] = i as u32 + 1;
        }
    }

    fn find(&self, i: usize, min_len: usize) -> (usize, usize) {
        if i + MIN_MATCH > self.d.len() {
            return (0, 0);
        }
        let maxlen = MAX_MATCH.min(self.d.len() - i);
        let mut best = (min_len.max(MIN_MATCH - 1), 0usize);
        let mut cand = self.head[hash3(self.d, i)];
        let mut tries = self.chain;
        while cand != 0 && tries > 0 {
            let c = cand as usize - 1;
            if c >= i || i - c > WSIZE {
                break;
            }
            if best.0 < maxlen && self.d[c + best.0] == self.d[i + best.0] {
                let l = common(self.d, c, i, maxlen);
                if l > best.0 {
                    best = (l, i - c);
                    if l >= maxlen {
                        break;
                    }
                }
            }
            let next = self.prev[c & (WSIZE - 1)];
            if next != 0 && next as usize - 1 >= c {
                break;
            }
            cand = next;
            tries -= 1;
        }
        if best.1 == 0 { (0, 0) } else { best }
    }
}

/// Los `N` bytes que empiezan en `i`, o ceros si no caben.
#[inline]
fn take<const N: usize>(d: &[u8], i: usize) -> [u8; N] {
    d.get(i..).and_then(|s| s.first_chunk()).copied().unwrap_or([0; N])
}

/// Cuantos bytes coinciden a partir de `a` y de `b` (`a < b`), como mucho `max`.
fn common(d: &[u8], a: usize, b: usize, max: usize) -> usize {
    let max = max.min(d.len() - b);
    let mut n = 0;
    while n + 8 <= max {
        let x = u64::from_le_bytes(take(d, a + n)) ^ u64::from_le_bytes(take(d, b + n));
        if x != 0 {
            return n + (x.trailing_zeros() / 8) as usize;
        }
        n += 8;
    }
    while n < max && d[a + n] == d[b + n] {
        n += 1;
    }
    n
}

fn hash4(v: u32) -> usize {
    (v.wrapping_mul(0x9E37_79B1) >> (32 - FAST_BITS)) as usize
}

/// El nivel 1. Cada posicion mira una sola candidata (la ultima con los mismos 4 bytes de
/// hash) y se queda la coincidencia que salga. Cuantas mas posiciones seguidas fallan, mas
/// bytes pasan como literales sin mirarlos: en los datos sin repeticiones no se pierde tiempo.
fn compress_fast(d: &[u8], last: bool, w: &mut BitWriter) {
    // Posicion + 1; 0 es que no hay.
    let mut table = vec![0u32; 1 << FAST_BITS];
    let mut tokens: Vec<u32> = Vec::with_capacity(MAX_TOKENS + MAX_MATCH);
    let (mut i, mut block_start, mut misses) = (0, 0, 0usize);
    while i < d.len() {
        let v = u32::from_le_bytes(take(d, i));
        let slot = &mut table[hash4(v)];
        let seen = *slot as usize;
        *slot = i as u32 + 1;
        let fits = i + 4 <= d.len();
        if fits && seen != 0 && i < seen + WSIZE && u32::from_le_bytes(take(d, seen - 1)) == v {
            let c = seen - 1;
            let l = 4 + common(d, c + 4, i + 4, MAX_MATCH - 4);
            tokens.push(0x8000_0000 | ((l - MIN_MATCH) as u32) << 15 | (i - c - 1) as u32);
            i += l;
            misses = 0;
            // Tambien el final de la coincidencia, para que la siguiente lo encuentre.
            if i + 3 <= d.len() {
                table[hash4(u32::from_le_bytes(take(d, i - 1)))] = i as u32;
            }
        } else {
            let step = (1 + (misses >> 5)).min(d.len() - i);
            misses += 1;
            tokens.extend(d[i..i + step].iter().map(|&b| u32::from(b)));
            i += step;
        }
        if tokens.len() >= MAX_TOKENS {
            write_block(&tokens, &d[block_start..i], last && i == d.len(), w);
            tokens.clear();
            block_start = i;
        }
    }
    if !tokens.is_empty() {
        write_block(&tokens, &d[block_start..], last, w);
    }
}

fn compress_segment(d: &[u8], level: u8, last: bool, w: &mut BitWriter) {
    if level == 0 {
        write_stored(d, last, w);
        return;
    }
    if level == 1 {
        compress_fast(d, last, w);
        return;
    }
    let chain = [0, 4, 8, 16, 32, 64, 128, 256, 512, 1024][level as usize];
    let lazy = level >= 4;
    let mut m = Matcher { d, head: vec![0; 1 << HASH_BITS], prev: vec![0; WSIZE], chain };
    let mut tokens: Vec<u32> = Vec::with_capacity(MAX_TOKENS);
    let mut i = 0usize;
    let mut block_start = 0usize;
    while i < d.len() {
        let (mut l, mut dist) = m.find(i, 0);
        m.insert(i);
        if l >= MIN_MATCH && lazy && l < 32 && i + 1 < d.len() {
            let (l2, d2) = m.find(i + 1, l);
            if l2 > l {
                tokens.push(d[i] as u32);
                i += 1;
                m.insert(i);
                l = l2;
                dist = d2;
            }
        }
        if l >= MIN_MATCH && !(l == MIN_MATCH && dist > 4096) {
            tokens.push(0x8000_0000 | ((l - MIN_MATCH) as u32) << 15 | (dist - 1) as u32);
            m.insert_run(i + 1, i + l);
            i += l;
        } else {
            tokens.push(d[i] as u32);
            i += 1;
        }
        if tokens.len() >= MAX_TOKENS {
            write_block(&tokens, &d[block_start..i], last && i == d.len(), w);
            tokens.clear();
            block_start = i;
        }
    }
    if !tokens.is_empty() || block_start < d.len() {
        write_block(&tokens, &d[block_start..], last, w);
    } else if last {
        write_block(&[], &[], true, w);
    }
}

fn write_stored(d: &[u8], last: bool, w: &mut BitWriter) {
    if d.is_empty() {
        w.bits(last as u32, 1);
        w.bits(0, 2);
        w.align();
        w.out.extend_from_slice(&[0, 0, 0xff, 0xff]);
        return;
    }
    let n = d.chunks(65535).count();
    for (k, c) in d.chunks(65535).enumerate() {
        w.bits((last && k + 1 == n) as u32, 1);
        w.bits(0, 2);
        w.align();
        let l = c.len() as u16;
        w.out.extend_from_slice(&l.to_le_bytes());
        w.out.extend_from_slice(&(!l).to_le_bytes());
        w.out.extend_from_slice(c);
    }
}

/// Longitudes de codigo limitadas a `maxbits`; garantiza codigo completo (>= 2 simbolos).
fn build_lengths(freq: &[u32], maxbits: u8) -> Vec<u8> {
    let n = freq.len();
    let mut f: Vec<u32> = freq.to_vec();
    let mut used = f.iter().filter(|&&x| x > 0).count();
    let mut k = 0;
    while used < 2 {
        if f[k] == 0 {
            f[k] = 1;
            used += 1;
        }
        k += 1;
    }
    loop {
        // Huffman por dos colas ordenadas.
        let mut leaves: Vec<(u32, usize)> = (0..n).filter(|&s| f[s] > 0).map(|s| (f[s], s)).collect();
        leaves.sort_unstable();
        let m = leaves.len();
        let mut weight: Vec<u64> = leaves.iter().map(|x| x.0 as u64).collect();
        let mut parent: Vec<usize> = vec![usize::MAX; 2 * m];
        let (mut li, mut ni) = (0usize, m);
        let mut next = m;
        weight.resize(2 * m, 0);
        for _ in 0..m - 1 {
            let mut pick = [0usize; 2];
            for p in pick.iter_mut() {
                if li < m && (ni >= next || weight[li] <= weight[ni]) {
                    *p = li;
                    li += 1;
                } else {
                    *p = ni;
                    ni += 1;
                }
            }
            weight[next] = weight[pick[0]] + weight[pick[1]];
            parent[pick[0]] = next;
            parent[pick[1]] = next;
            next += 1;
        }
        let mut depth = vec![0u8; 2 * m];
        let mut maxd = 0;
        for j in (0..next - 1).rev() {
            depth[j] = depth[parent[j]] + 1;
            maxd = maxd.max(depth[j]);
        }
        if maxd <= maxbits {
            let mut out = vec![0u8; n];
            for (j, &(_, s)) in leaves.iter().enumerate() {
                out[s] = depth[j];
            }
            return out;
        }
        for x in f.iter_mut() {
            if *x > 0 {
                *x = (*x).div_ceil(2);
            }
        }
    }
}

fn make_codes(lens: &[u8]) -> Vec<u16> {
    let mut count = [0u32; 16];
    for &l in lens {
        count[l as usize] += 1;
    }
    count[0] = 0;
    let mut next = [0u32; 16];
    let mut code = 0;
    for b in 1..16 {
        code = (code + count[b - 1]) << 1;
        next[b] = code;
    }
    lens.iter()
        .map(|&l| {
            if l == 0 {
                0
            } else {
                let c = next[l as usize];
                next[l as usize] += 1;
                (c.reverse_bits() >> (32 - l as u32)) as u16
            }
        })
        .collect()
}

fn fixed_lengths() -> (Vec<u8>, Vec<u8>) {
    let mut l = vec![8u8; 288];
    l[144..256].fill(9);
    l[256..280].fill(7);
    (l, vec![5u8; 30])
}

fn write_block(tokens: &[u32], raw: &[u8], last: bool, w: &mut BitWriter) {
    let mut lf = vec![0u32; 286];
    let mut df = vec![0u32; 30];
    for &t in tokens {
        if t & 0x8000_0000 == 0 {
            lf[t as usize] += 1;
        } else {
            lf[257 + len_sym(((t >> 15) & 0xff) as usize + MIN_MATCH)] += 1;
            df[dist_sym((t & 0x7fff) as usize + 1)] += 1;
        }
    }
    lf[256] += 1;
    let ll = build_lengths(&lf, 15);
    let dl = build_lengths(&df, 15);
    // Cabecera dinamica: RLE de longitudes.
    let hlit = (257..=286).rev().find(|&n| ll[n - 1] != 0).unwrap_or(257).max(257);
    let hdist = (1..=30).rev().find(|&n| dl[n - 1] != 0).unwrap_or(1).max(1);
    let mut seq: Vec<u8> = ll[..hlit].to_vec();
    seq.extend_from_slice(&dl[..hdist]);
    let mut rle: Vec<(u8, u8)> = Vec::new(); // (simbolo, extra)
    let mut i = 0;
    while i < seq.len() {
        let v = seq[i];
        let mut run = 1;
        while i + run < seq.len() && seq[i + run] == v {
            run += 1;
        }
        let mut left = run;
        if v == 0 {
            while left >= 3 {
                if left >= 11 {
                    let r = left.min(138);
                    rle.push((18, (r - 11) as u8));
                    left -= r;
                } else {
                    let r = left.min(10);
                    rle.push((17, (r - 3) as u8));
                    left -= r;
                }
            }
        } else {
            rle.push((v, 0));
            left -= 1;
            while left >= 3 {
                let r = left.min(6);
                rle.push((16, (r - 3) as u8));
                left -= r;
            }
        }
        for _ in 0..left {
            rle.push((v, 0));
        }
        i += run;
    }
    let mut cf = vec![0u32; 19];
    for &(s, _) in &rle {
        cf[s as usize] += 1;
    }
    let cl = build_lengths(&cf, 7);
    let hclen = (4..=19).rev().find(|&n| cl[CL_ORDER[n - 1]] != 0).unwrap_or(4);
    let dyn_header_bits =
        14 + 3 * hclen as u64 + rle.iter().map(|&(s, _)| cl[s as usize] as u64 + [0, 0, 2, 3, 7][if s >= 16 { s as usize - 14 } else { 0 }]).sum::<u64>();
    let body = |ll: &[u8], dl: &[u8]| -> u64 {
        let mut b = 0u64;
        for s in 0..286 {
            b += lf[s] as u64 * (ll[s] as u64 + if s >= 257 { LEXTRA[s - 257] as u64 } else { 0 });
        }
        for s in 0..30 {
            b += df[s] as u64 * (dl[s] as u64 + DEXTRA[s] as u64);
        }
        b
    };
    let (fl, fd) = fixed_lengths();
    let dyn_bits = dyn_header_bits + body(&ll, &dl);
    let fix_bits = body(&fl, &fd);
    let stored_bits = raw.len() as u64 * 8 + 40 * raw.len().div_ceil(65535).max(1) as u64;
    if stored_bits < dyn_bits.min(fix_bits) + 3 && !raw.is_empty() {
        // Un bloque almacenado por cada tramo de 65535.
        write_stored(raw, last, w);
        return;
    }
    w.bits(last as u32, 1);
    let (lens_l, lens_d);
    if fix_bits <= dyn_bits {
        w.bits(1, 2);
        lens_l = fl;
        lens_d = fd;
    } else {
        w.bits(2, 2);
        w.bits((hlit - 257) as u32, 5);
        w.bits((hdist - 1) as u32, 5);
        w.bits((hclen - 4) as u32, 4);
        for &o in CL_ORDER.iter().take(hclen) {
            w.bits(cl[o] as u32, 3);
        }
        let cc = make_codes(&cl);
        for &(s, e) in &rle {
            w.bits(cc[s as usize] as u32, cl[s as usize] as u32);
            match s {
                16 => w.bits(e as u32, 2),
                17 => w.bits(e as u32, 3),
                18 => w.bits(e as u32, 7),
                _ => {}
            }
        }
        lens_l = ll;
        lens_d = dl;
    }
    let lc = make_codes(&lens_l);
    let dc = make_codes(&lens_d);
    let mut rest = tokens;
    while let Some((&t, after)) = rest.split_first() {
        rest = after;
        if t & 0x8000_0000 == 0 {
            let (code, len) = (u32::from(lc[t as usize]), u32::from(lens_l[t as usize]));
            // Dos literales seguidos caben de una vez: ningun codigo pasa de 15 bits.
            match after.split_first() {
                Some((&u, after)) if u & 0x8000_0000 == 0 => {
                    let (next, more) = (u32::from(lc[u as usize]), u32::from(lens_l[u as usize]));
                    w.bits(code | next << len, len + more);
                    rest = after;
                }
                _ => w.bits(code, len),
            }
        } else {
            let len = ((t >> 15) & 0xff) as usize + MIN_MATCH;
            let dist = (t & 0x7fff) as usize + 1;
            let ls = len_sym(len);
            w.bits(lc[257 + ls] as u32, lens_l[257 + ls] as u32);
            w.bits((len - LBASE[ls] as usize) as u32, LEXTRA[ls] as u32);
            let ds = dist_sym(dist);
            w.bits(dc[ds] as u32, lens_d[ds] as u32);
            w.bits((dist - DBASE[ds] as usize) as u32, DEXTRA[ds] as u32);
        }
    }
    w.bits(lc[256] as u32, lens_l[256] as u32);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Las tablas dicen lo mismo que las bases de la especificacion, para todo lo que hay.
    #[test]
    fn length_and_distance_symbols_match_their_bases() {
        for len in MIN_MATCH..=MAX_MATCH {
            let want = LBASE.iter().rposition(|&b| usize::from(b) <= len);
            assert_eq!(Some(len_sym(len)), want, "longitud {len}");
        }
        for d in 1..=WSIZE {
            let want = DBASE.iter().rposition(|&b| usize::from(b) <= d);
            assert_eq!(Some(dist_sym(d)), want, "distancia {d}");
        }
    }
    #[test]
    fn inserting_a_run_leaves_the_same_chains_as_one_by_one() {
        // Mas de una ventana, con tiras repetidas, y tramos que llegan al final de los datos.
        let d: Vec<u8> = (0..WSIZE * 2 + 500).map(|i| if i % 97 < 80 { 0 } else { (i % 7) as u8 }).collect();
        let empty = || Matcher { d: &d, head: vec![0; 1 << HASH_BITS], prev: vec![0; WSIZE], chain: 1 };
        for (from, len) in [(0, 0), (0, 1), (3, 258), (WSIZE - 5, 600), (d.len() - 4, 4), (d.len() - 2, 2), (d.len() - 1, 1), (d.len(), 0)] {
            let (mut one, mut run) = (empty(), empty());
            (from..from + len).for_each(|i| one.insert(i));
            run.insert_run(from, from + len);
            assert!(one.head == run.head && one.prev == run.prev, "desde {from}, {len}");
        }
    }
}
