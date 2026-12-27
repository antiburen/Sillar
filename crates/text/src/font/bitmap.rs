//! Glifos dibujados en PNG: `CBLC`/`CBDT` (OpenType, indices 1 a 5 e imagenes 17, 18 y 19) y `sbix`.
//!
//! Aqui solo se localiza el PNG y se dice donde va; decodificarlo y escalarlo es de quien pinta. La fuente es
//! hostil: toda lectura comprueba sus limites, las cuentas van en `u64` y nada se reserva. Que las tablas se
//! solapen no importa, porque cada una solo se lee dentro de la suya.

use super::reader::*;

/// Tamanos (`strikes`) que se miran como mucho.
const MAX_STRIKES: u32 = 32;
/// Subtablas de indice que se miran como mucho en un tamano.
const MAX_SUBTABLES: u32 = 1024;
/// Lado maximo del PNG de un `sbix`; el de `CBDT` cabe en un byte. Las fuentes de emoji no pasan de unos 160.
pub(crate) const MAX_BITMAP_SIDE: u32 = 512;

/// El PNG de un glifo en el tamano elegido, y su caja respecto al origen en pixeles de ese tamano (`y` arriba).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BitmapGlyph<'a> {
    pub png: &'a [u8],
    pub ppem_x: u16,
    pub ppem_y: u16,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}

impl BitmapGlyph<'_> {
    /// La caja a `size` pixeles por em, con `y` hacia abajo desde la linea base: (x, y, ancho, alto).
    pub fn rect(&self, size: f32) -> (f32, f32, f32, f32) {
        let (sx, sy) = (size / f32::from(self.ppem_x), size / f32::from(self.ppem_y));
        (self.left as f32 * sx, -self.top as f32 * sy, self.width as f32 * sx, self.height as f32 * sy)
    }
}

/// El ancho y el alto que declara la cabecera `IHDR` de un PNG.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || png.get(12..16)? != b"IHDR" {
        return None;
    }
    let (w, h) = (u32_at(png, 16)?, u32_at(png, 20)?);
    ((1..=MAX_BITMAP_SIDE).contains(&w) && (1..=MAX_BITMAP_SIDE).contains(&h)).then_some((w, h))
}

/// De dos tamanos para `wanted` pixeles, es mejor el menor que llega y, si ninguno llega, el mayor.
fn better(wanted: f32, new: u16, old: u16) -> bool {
    let (n, o) = (f32::from(new), f32::from(old));
    match (n >= wanted, o >= wanted) {
        (true, true) => n < o,
        (reaches, other) if reaches != other => reaches,
        _ => n > o,
    }
}

/// `data[from..from + len]`, con las cuentas sin desbordar.
fn range(data: &[u8], from: u64, len: u64) -> Option<&[u8]> {
    slice(data, usize::try_from(from).ok()?, usize::try_from(len).ok()?)
}

fn at(offset: u64) -> Option<usize> {
    usize::try_from(offset).ok()
}

/// `BigGlyphMetrics` y `SmallGlyphMetrics` empiezan igual: alto, ancho y los dos apoyos.
#[derive(Clone, Copy)]
struct Metrics {
    height: u8,
    width: u8,
    x: i8,
    y: i8,
}

impl Metrics {
    fn read(data: &[u8], o: usize) -> Option<Metrics> {
        let b = slice(data, o, 4)?;
        Some(Metrics { height: b[0], width: b[1], x: b[2] as i8, y: b[3] as i8 })
    }
}

/// Donde dice el indice que esta un glifo: su formato de imagen, sus bytes en `CBDT` y, en los formatos 2 y 5,
/// las metricas que comparten todos.
struct Entry {
    format: u16,
    from: u64,
    len: u64,
    shared: Option<Metrics>,
}

/// La posicion de `gid` entre `count` registros de `stride` bytes que empiezan por su glifo, en orden.
fn find(data: &[u8], base: u64, count: u32, stride: u64, gid: u16) -> Option<u32> {
    let (mut lo, mut hi) = (0u32, count);
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match u16_at(data, at(base + u64::from(mid) * stride)?)?.cmp(&gid) {
            std::cmp::Ordering::Less => lo = mid + 1,
            std::cmp::Ordering::Greater => hi = mid,
            std::cmp::Ordering::Equal => return Some(mid),
        }
    }
    None
}

/// Lee la subtabla de indice que empieza en `head` para el glifo `gid` de `first..`.
fn index_entry(cblc: &[u8], head: u64, first: u16, gid: u16) -> Option<Entry> {
    let h = at(head)?;
    let (index, format, data) = (u16_at(cblc, h)?, u16_at(cblc, h + 2)?, u64::from(u32_at(cblc, h + 4)?));
    let nth = u64::from(gid - first);
    let word = |o: u64| u32_at(cblc, at(o)?).map(u64::from);
    let half = |o: u64| u16_at(cblc, at(o)?).map(u64::from);
    let (from, len, shared) = match index {
        // Desplazamientos de 32 (1) o de 16 bits (3), uno de mas para saber el largo.
        1 => {
            let (a, b) = (word(head + 8 + nth * 4)?, word(head + 12 + nth * 4)?);
            (a, b.checked_sub(a)?, None)
        }
        3 => {
            let (a, b) = (half(head + 8 + nth * 2)?, half(head + 10 + nth * 2)?);
            (a, b.checked_sub(a)?, None)
        }
        // Todos del mismo largo y las mismas metricas, seguidos (2) o solo los de una lista (5).
        2 => {
            let size = word(head + 8)?;
            (nth.checked_mul(size)?, size, Some(Metrics::read(cblc, h + 12)?))
        }
        // Parejas (glifo, desplazamiento), una de mas.
        4 => {
            let count = u32_at(cblc, h + 8)?.min(1 << 16);
            let pairs = head + 12;
            let i = u64::from(find(cblc, pairs, count, 4, gid)?);
            let (a, b) = (half(pairs + i * 4 + 2)?, half(pairs + i * 4 + 6)?);
            (a, b.checked_sub(a)?, None)
        }
        5 => {
            let size = word(head + 8)?;
            let count = u32_at(cblc, h + 20)?.min(1 << 16);
            let i = u64::from(find(cblc, head + 24, count, 2, gid)?);
            (i.checked_mul(size)?, size, Some(Metrics::read(cblc, h + 12)?))
        }
        _ => return None,
    };
    (len > 0).then_some(Entry { format, from: data.checked_add(from)?, len, shared })
}

/// El glifo segun lo que dice el indice de su imagen en `CBDT`.
fn image<'a>(cbdt: &'a [u8], e: &Entry, ppem: (u16, u16)) -> Option<BitmapGlyph<'a>> {
    let data = range(cbdt, e.from, e.len)?;
    let (metrics, length_at) = match e.format {
        17 => (Metrics::read(data, 0)?, 5),
        18 => (Metrics::read(data, 0)?, 8),
        19 => (e.shared?, 0),
        _ => return None,
    };
    let png = range(data, length_at as u64 + 4, u64::from(u32_at(data, length_at)?))?;
    let (width, height) = png_size(png)?;
    // Como FreeType: un PNG que no mide lo que dicen las metricas esta mal.
    if (width, height) != (u32::from(metrics.width), u32::from(metrics.height)) {
        return None;
    }
    Some(BitmapGlyph { png, ppem_x: ppem.0, ppem_y: ppem.1, left: i32::from(metrics.x), top: i32::from(metrics.y), width, height })
}

/// El glifo en el `strike` cuyo registro `BitmapSize` empieza en `record`.
fn in_strike<'a>(cblc: &[u8], cbdt: &'a [u8], record: usize, ppem: (u16, u16), gid: u16) -> Option<BitmapGlyph<'a>> {
    let list = u64::from(u32_at(cblc, record)?);
    let count = u32_at(cblc, record + 8)?.min(MAX_SUBTABLES);
    for i in 0..u64::from(count) {
        let r = at(list + i * 8)?;
        let (first, last) = (u16_at(cblc, r)?, u16_at(cblc, r + 2)?);
        if !(first..=last).contains(&gid) {
            continue;
        }
        let head = list + u64::from(u32_at(cblc, r + 4)?);
        // Con formatos 4 y 5 un tramo puede no traerlo y otro posterior si.
        if let Some(glyph) = index_entry(cblc, head, first, gid).and_then(|e| image(cbdt, &e, ppem)) {
            return Some(glyph);
        }
    }
    None
}

/// El PNG de `gid` en `CBLC`/`CBDT` para `wanted` pixeles por em, de entre los tamanos que lo tienen.
pub(crate) fn cbdt_glyph<'a>(cblc: &[u8], cbdt: &'a [u8], gid: u16, wanted: f32) -> Option<BitmapGlyph<'a>> {
    if u16_at(cblc, 0)? != 3 || u16_at(cbdt, 0)? != 3 {
        return None;
    }
    let mut best: Option<BitmapGlyph<'a>> = None;
    for i in 0..u32_at(cblc, 4)?.min(MAX_STRIKES) as usize {
        let record = 8 + i * 48;
        let Some(b) = slice(cblc, record, 48) else { break };
        let (start, end, ppem) = (u16_at(b, 40)?, u16_at(b, 42)?, (u16::from(b[44]), u16::from(b[45])));
        if !(start..=end).contains(&gid) || ppem.0 == 0 || ppem.1 == 0 {
            continue;
        }
        if best.is_some_and(|old| !better(wanted, ppem.1, old.ppem_y)) {
            continue;
        }
        if let Some(glyph) = in_strike(cblc, cbdt, record, ppem, gid) {
            best = Some(glyph);
        }
    }
    best
}

/// El glifo de un `strike` de `sbix`, siguiendo como mucho un `dupe`.
fn sbix_in_strike(strike: &[u8], num_glyphs: u16, ppem: u16, gid: u16) -> Option<BitmapGlyph<'_>> {
    let mut gid = gid;
    for _ in 0..2 {
        if gid >= num_glyphs {
            return None;
        }
        let o = 4 + usize::from(gid) * 4;
        let (from, to) = (u32_at(strike, o)?, u32_at(strike, o + 4)?);
        let data = range(strike, u64::from(from), u64::from(to.checked_sub(from)?))?;
        match slice(data, 4, 4)? {
            b"png " => {
                let png = data.get(8..)?;
                let (width, height) = png_size(png)?;
                let (x, y) = (i32::from(i16_at(data, 0)?), i32::from(i16_at(data, 2)?));
                return Some(BitmapGlyph { png, ppem_x: ppem, ppem_y: ppem, left: x, top: y + height as i32, width, height });
            }
            b"dupe" => gid = u16_at(data, 8)?,
            // `jpg ` y `tiff` no se pintan.
            _ => return None,
        }
    }
    None
}

/// El PNG de `gid` en `sbix` para `wanted` pixeles por em, de entre los tamanos que lo tienen.
pub(crate) fn sbix_glyph(sbix: &[u8], num_glyphs: u16, gid: u16, wanted: f32) -> Option<BitmapGlyph<'_>> {
    if u16_at(sbix, 0)? != 1 {
        return None;
    }
    let mut best: Option<BitmapGlyph<'_>> = None;
    for i in 0..u32_at(sbix, 4)?.min(MAX_STRIKES) as usize {
        let Some(offset) = u32_at(sbix, 8 + i * 4) else { break };
        let Some(strike) = sbix.get(offset as usize..) else { continue };
        let Some(ppem) = u16_at(strike, 0).filter(|&p| p > 0) else { continue };
        if best.is_some_and(|old| !better(wanted, ppem, old.ppem_y)) {
            continue;
        }
        if let Some(glyph) = sbix_in_strike(strike, num_glyphs, ppem, gid) {
            best = Some(glyph);
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lo que se lee de un PNG aqui: la firma y la cabecera. El resto da igual.
    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        v.extend(w.to_be_bytes());
        v.extend(h.to_be_bytes());
        v.extend([8, 6, 0, 0, 0, 0, 0, 0, 0]);
        v
    }

    /// Metricas y PNG como los guarda cada formato de imagen. `x` = 1, `y` = 10.
    fn record(format: u16, w: u8, h: u8) -> Vec<u8> {
        let png = png(w.into(), h.into());
        let mut v = match format {
            17 => vec![h, w, 1, 10, 12],
            18 => vec![h, w, 1, 10, 12, 0, 0, 0],
            _ => Vec::new(),
        };
        v.extend((png.len() as u32).to_be_bytes());
        v.extend(png);
        v
    }

    /// Un `strike`: su tamano y subtablas (primero, ultimo, formato de indice, de imagen, glifos).
    type Strike<'a> = (u8, &'a [(u16, u16, u16, u16, &'a [u16])]);

    /// `CBLC` y `CBDT` con los `strikes` pedidos. Los glifos miden 8x6.
    fn tables(strikes: &[Strike<'_>]) -> (Vec<u8>, Vec<u8>) {
        let mut cbdt = vec![0, 3, 0, 0];
        let mut records = Vec::new();
        let mut rest = Vec::new();
        let base = 8 + strikes.len() * 48;
        for &(ppem, subtables) in strikes {
            let list_at = base + rest.len();
            let mut list = Vec::new();
            let mut heads = Vec::new();
            let (mut low, mut high) = (u16::MAX, 0);
            for &(first, last, index, format, glyphs) in subtables {
                (low, high) = (low.min(first), high.max(last));
                list.extend(first.to_be_bytes());
                list.extend(last.to_be_bytes());
                list.extend(((subtables.len() * 8 + heads.len()) as u32).to_be_bytes());
                let data_at = cbdt.len();
                let mut offsets = Vec::new();
                let size = record(format, 8, 6).len();
                for g in first..=last {
                    offsets.push((g, cbdt.len() - data_at));
                    if glyphs.contains(&g) {
                        cbdt.extend(record(format, 8, 6));
                    }
                }
                offsets.push((last + 1, cbdt.len() - data_at));
                heads.extend(index.to_be_bytes());
                heads.extend(format.to_be_bytes());
                heads.extend((data_at as u32).to_be_bytes());
                let big = [6, 8, 1, 10, 12, 0, 0, 0];
                match index {
                    1 => offsets.iter().for_each(|o| heads.extend((o.1 as u32).to_be_bytes())),
                    3 => offsets.iter().for_each(|o| heads.extend((o.1 as u16).to_be_bytes())),
                    2 => {
                        heads.extend((size as u32).to_be_bytes());
                        heads.extend(big);
                    }
                    4 => {
                        heads.extend((glyphs.len() as u32).to_be_bytes());
                        let present = offsets.iter().filter(|o| glyphs.contains(&o.0) || o.0 == last + 1);
                        for o in present {
                            heads.extend(o.0.to_be_bytes());
                            heads.extend((o.1 as u16).to_be_bytes());
                        }
                    }
                    _ => {
                        heads.extend((size as u32).to_be_bytes());
                        heads.extend(big);
                        heads.extend((glyphs.len() as u32).to_be_bytes());
                        glyphs.iter().for_each(|g| heads.extend(g.to_be_bytes()));
                    }
                }
            }
            list.extend(heads);
            let mut r = Vec::new();
            r.extend((list_at as u32).to_be_bytes());
            r.extend((list.len() as u32).to_be_bytes());
            r.extend((subtables.len() as u32).to_be_bytes());
            r.extend([0; 4 + 24]);
            r.extend(low.to_be_bytes());
            r.extend(high.to_be_bytes());
            r.extend([ppem, ppem, 32, 1]);
            records.extend(r);
            rest.extend(list);
        }
        let mut cblc = vec![0, 3, 0, 0];
        cblc.extend((strikes.len() as u32).to_be_bytes());
        cblc.extend(records);
        cblc.extend(rest);
        (cblc, cbdt)
    }

    /// Todos los pares de formatos validos. En el indice 2 estan todos los glifos del tramo.
    const FORMATS: [(u16, u16); 9] = [(1, 17), (1, 18), (2, 19), (3, 17), (3, 18), (4, 17), (4, 18), (5, 19), (5, 18)];

    #[test]
    fn every_index_and_image_format_finds_its_glyphs() {
        for (index, format) in FORMATS {
            let glyphs: &[u16] = if index == 2 { &[5, 6, 7, 8] } else { &[5, 7, 8] };
            let (cblc, cbdt) = tables(&[(20, &[(5, 8, index, format, glyphs)])]);
            for gid in 0..12 {
                let got = cbdt_glyph(&cblc, &cbdt, gid, 16.0);
                assert_eq!(got.is_some(), glyphs.contains(&gid), "indice {index}, imagen {format}, glifo {gid}");
                if let Some(g) = got {
                    assert_eq!((g.left, g.top, g.width, g.height, g.ppem_x, g.ppem_y), (1, 10, 8, 6, 20, 20), "indice {index}, imagen {format}");
                    assert_eq!(g.png, png(8, 6));
                    assert_eq!(g.rect(10.0), (0.5, -5.0, 4.0, 3.0));
                }
            }
        }
    }

    #[test]
    fn the_smallest_size_that_reaches_is_chosen_among_those_with_the_glyph() {
        let all: &[(u16, u16, u16, u16, &[u16])] = &[(1, 3, 1, 17, &[1, 2, 3])];
        let some: &[(u16, u16, u16, u16, &[u16])] = &[(1, 3, 1, 17, &[1])];
        let (cblc, cbdt) = tables(&[(64, all), (20, some), (32, all), (128, all)]);
        let ppem = |gid, wanted| cbdt_glyph(&cblc, &cbdt, gid, wanted).map(|g| g.ppem_y);
        assert_eq!(ppem(1, 16.0), Some(20));
        assert_eq!(ppem(2, 16.0), Some(32));
        assert_eq!(ppem(1, 20.0), Some(20));
        assert_eq!(ppem(1, 33.0), Some(64));
        assert_eq!(ppem(1, 500.0), Some(128));
    }

    #[test]
    fn a_png_that_does_not_match_its_metrics_or_is_huge_is_refused() {
        let (cblc, mut cbdt) = tables(&[(20, &[(1, 1, 1, 17, &[1])])]);
        assert!(cbdt_glyph(&cblc, &cbdt, 1, 16.0).is_some());
        // El ancho del IHDR: tras la cabecera de CBDT, las metricas, el largo y la firma.
        let width = 4 + 5 + 4 + 16;
        for bad in [9u32, 0, 100_000, u32::MAX] {
            cbdt[width..width + 4].copy_from_slice(&bad.to_be_bytes());
            assert_eq!(cbdt_glyph(&cblc, &cbdt, 1, 16.0), None, "{bad}");
        }
    }

    fn sbix(ppem: u16, glyphs: &[Vec<u8>]) -> Vec<u8> {
        let mut strike = [ppem.to_be_bytes(), [0, 72]].concat();
        let mut at = 4 + (glyphs.len() + 1) * 4;
        for g in glyphs {
            strike.extend((at as u32).to_be_bytes());
            at += g.len();
        }
        strike.extend((at as u32).to_be_bytes());
        glyphs.iter().for_each(|g| strike.extend(g));
        [vec![0, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0, 12], strike].concat()
    }

    #[test]
    fn sbix_finds_png_follows_one_dupe_and_skips_other_types() {
        let own = [&[0, 2, 0xff, 0xfd], &b"png "[..], &png(8, 6)].concat();
        let dupe = |to: u16| [&[0; 4], &b"dupe"[..], &to.to_be_bytes()].concat();
        let jpg = [&[0; 4], &b"jpg "[..], &[0xff, 0xd8]].concat();
        let table = sbix(40, &[Vec::new(), own, dupe(1), dupe(2), jpg, dupe(5), dupe(900)]);
        for gid in [1, 2] {
            let g = sbix_glyph(&table, 7, gid, 16.0).unwrap();
            assert_eq!((g.left, g.top, g.width, g.height, g.ppem_y), (2, 3, 8, 6, 40), "{gid}");
        }
        for gid in [0, 3, 4, 5, 6, 7, 1000] {
            assert_eq!(sbix_glyph(&table, 7, gid, 16.0), None, "{gid}");
        }
    }

    /// Un xorshift, para mutar siempre igual.
    fn next(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }

    /// Bytes cambiados, palabras con valores extremos y cortes: ni panicos ni cuentas desbordadas, y lo que se
    /// devuelva cae dentro de su tabla.
    #[test]
    fn mutated_and_truncated_tables_never_panic() {
        let mut inputs: Vec<(Vec<u8>, Vec<u8>)> = FORMATS.iter().map(|&(i, f)| tables(&[(20, &[(1, 4, i, f, &[1, 2, 4])])])).collect();
        inputs.push((sbix(40, &[[&[0; 4], &b"png "[..], &png(8, 6)].concat(), [&[0; 4], &b"dupe"[..], &[0, 0]].concat()]), Vec::new()));
        let mut seed = 0x9e37_79b9u32;
        for (a, b) in &inputs {
            for round in 0..6000 {
                let mut t = [a.clone(), b.clone()];
                for _ in 0..1 + round % 4 {
                    let which = usize::from(!t[1].is_empty() && next(&mut seed) & 1 == 0);
                    let table = &mut t[which];
                    let len = table.len();
                    let at = next(&mut seed) as usize % len.max(1);
                    match next(&mut seed) % 4 {
                        0 if at < len => table[at] = next(&mut seed) as u8,
                        1 if at + 4 <= len => table[at..at + 4].copy_from_slice(&[0xff; 4]),
                        2 if at + 4 <= len => table[at..at + 4].copy_from_slice(&[0x7f, 0xff, 0xff, 0xf0]),
                        _ if round % 5 == 0 => table.truncate(at),
                        _ => {}
                    }
                }
                for gid in [0, 1, 4, u16::MAX] {
                    for glyph in [cbdt_glyph(&t[0], &t[1], gid, 16.0), sbix_glyph(&t[0], u16::MAX, gid, 16.0)].into_iter().flatten() {
                        assert!(glyph.width <= MAX_BITMAP_SIDE && glyph.height <= MAX_BITMAP_SIDE && glyph.ppem_x > 0 && glyph.ppem_y > 0);
                    }
                }
            }
        }
    }

    /// Las dos tablas sobre los mismos bytes, y una dentro de otra.
    #[test]
    fn overlapping_tables_are_read_within_their_own_bounds() {
        let (cblc, cbdt) = tables(&[(20, &[(1, 2, 1, 17, &[1, 2])])]);
        let both = [cblc.clone(), cbdt.clone()].concat();
        for end in 0..both.len() {
            let _ = cbdt_glyph(&both[..end], &both, 1, 16.0);
            let _ = cbdt_glyph(&both, &both[..end], 1, 16.0);
        }
        let _ = sbix_glyph(&both, 4, 1, 16.0);
    }
}
