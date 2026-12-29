//! Programas Type1 incrustados (`/FontFile`, Adobe Type 1 Font Format): descifrado `eexec` y de los
//! charstrings, codificacion propia, matriz y el interprete de contornos (Subrs, flex, `seac`,
//! `hsbw`/`sbw` y `callothersubr`).
//!
//! El programa es entrada hostil: topes de glifos, subrutinas, profundidad de llamadas, pila y
//! operaciones por glifo; un programa danado da `None`, nunca un panico.

use crate::names;
use sillar_text::font::OutlineSink;
use std::collections::HashMap;

/// Glifos y subrutinas que se leen como mucho.
const MAX_ENTRIES: usize = 1 << 16;
/// Anidamiento de `callsubr` (la especificacion fija 10).
const MAX_SUBR_DEPTH: u32 = 10;
/// Numeros y operadores interpretados por glifo, contando sus subrutinas y su `seac`.
pub(crate) const MAX_GLYPH_OPS: u64 = 20_000;
/// Operandos en la pila (la especificacion fija 24).
const MAX_STACK: usize = 48;

pub(crate) struct Type1 {
    pub(crate) matrix: [f64; 6],
    /// Nombre de glifo de cada codigo segun la codificacion propia de la fuente.
    pub(crate) encoding: Vec<Option<Vec<u8>>>,
    by_name: HashMap<Vec<u8>, u16>,
    /// Charstrings descifrados; el 0 esta vacio (ningun glifo).
    glyphs: Vec<Vec<u8>>,
    subrs: Vec<Vec<u8>>,
}

/// Cifrado de `eexec` (R = 55665) y de charstrings (R = 4330).
fn decrypt(data: &[u8], mut r: u16, skip: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len().saturating_sub(skip));
    for (i, &c) in data.iter().enumerate() {
        let p = c ^ (r >> 8) as u8;
        r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
        if i >= skip {
            out.push(p);
        }
    }
    out
}

fn is_space(b: u8) -> bool {
    matches!(b, 0 | b'\t' | b'\n' | 0x0c | b'\r' | b' ')
}

/// Palabras de PostScript: lo justo para recorrer el diccionario sin ejecutarlo.
struct Words<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Words<'a> {
    fn next(&mut self) -> Option<&'a [u8]> {
        let d = self.data;
        loop {
            while self.pos < d.len() && is_space(d[self.pos]) {
                self.pos += 1;
            }
            if d.get(self.pos) != Some(&b'%') {
                break;
            }
            while self.pos < d.len() && !matches!(d[self.pos], b'\r' | b'\n') {
                self.pos += 1;
            }
        }
        let start = self.pos;
        let first = *d.get(start)?;
        self.pos += 1;
        if matches!(first, b'[' | b']' | b'{' | b'}' | b'(' | b')' | b'<' | b'>') {
            return Some(&d[start..self.pos]);
        }
        while self.pos < d.len() && !is_space(d[self.pos]) && !matches!(d[self.pos], b'[' | b']' | b'{' | b'}' | b'(' | b')' | b'<' | b'>' | b'/' | b'%') {
            self.pos += 1;
        }
        Some(&d[start..self.pos])
    }

    fn int(&mut self) -> Option<usize> {
        std::str::from_utf8(self.next()?).ok()?.parse().ok()
    }

    /// Los `len` bytes binarios que siguen a `RD` (o `-|`) y un solo espacio.
    fn binary(&mut self, len: usize) -> Option<&'a [u8]> {
        self.next()?;
        let start = self.pos.checked_add(1)?;
        let b = self.data.get(start..start.checked_add(len)?)?;
        self.pos = start + len;
        Some(b)
    }
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|w| w == what)
}

/// Quita las cabeceras de segmento de un PFB, si las trae.
fn unpack_pfb(data: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut p = 0;
    while data.get(p) == Some(&0x80) && matches!(data.get(p + 1), Some(1 | 2)) {
        let len = u32::from_le_bytes(data.get(p + 2..p + 6)?.try_into().ok()?) as usize;
        // Los ultimos segmentos llegan a veces recortados.
        let seg = data.get(p + 6..)?;
        out.extend_from_slice(&seg[..len.min(seg.len())]);
        p = p.saturating_add(6).saturating_add(len);
    }
    Some(out)
}

/// La parte privada descifrada de lo que sigue a `eexec` (binaria o en hexadecimal).
fn eexec(data: &[u8]) -> Vec<u8> {
    let start = data.iter().position(|&b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n')).unwrap_or(data.len());
    let data = &data[start..];
    if data.len() >= 4 && data[..4].iter().all(u8::is_ascii_hexdigit) {
        let mut bin = Vec::with_capacity(data.len() / 2);
        let mut high = None;
        for &b in data {
            let v = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ if is_space(b) => continue,
                _ => break,
            };
            match high.take() {
                None => high = Some(v),
                Some(h) => bin.push(h << 4 | v),
            }
        }
        decrypt(&bin, 55665, 4)
    } else {
        decrypt(data, 55665, 4)
    }
}

fn clear_matrix(clear: &[u8]) -> Option<[f64; 6]> {
    let mut w = Words { data: clear, pos: find(clear, b"/FontMatrix")? + b"/FontMatrix".len() };
    w.next()?;
    let mut m = [0.0; 6];
    for v in &mut m {
        *v = std::str::from_utf8(w.next()?).ok()?.parse().ok().filter(|v: &f64| v.is_finite())?;
    }
    Some(m)
}

fn clear_encoding(clear: &[u8]) -> Vec<Option<Vec<u8>>> {
    let standard = || names::STANDARD.iter().map(|n| Some(n.as_bytes().to_vec()).filter(|n| !n.is_empty())).collect();
    let Some(at) = find(clear, b"/Encoding") else { return standard() };
    let mut w = Words { data: clear, pos: at + b"/Encoding".len() };
    let mut enc = vec![None; 256];
    let mut any = false;
    while let Some(t) = w.next() {
        match t {
            b"StandardEncoding" if !any => return standard(),
            b"dup" => {
                let code = w.int();
                let name = w.next().and_then(|n| n.strip_prefix(b"/"));
                if let (Some(c @ 0..256), Some(n)) = (code, name) {
                    enc[c] = Some(n.to_vec());
                    any = true;
                }
            }
            b"readonly" | b"def" => break,
            _ => {}
        }
    }
    enc
}

impl Type1 {
    pub(crate) fn parse(data: &[u8]) -> Option<Type1> {
        let unpacked;
        let data = if data.first() == Some(&0x80) {
            unpacked = unpack_pfb(data)?;
            &unpacked[..]
        } else {
            data
        };
        let at = find(data, b"eexec")?;
        let (clear, private) = (&data[..at], eexec(&data[at + 5..]));
        let mut f = Type1 {
            matrix: clear_matrix(clear).unwrap_or([0.001, 0.0, 0.0, 0.001, 0.0, 0.0]),
            encoding: clear_encoding(clear),
            by_name: HashMap::new(),
            glyphs: vec![Vec::new()],
            subrs: Vec::new(),
        };
        let mut len_iv = 4i64;
        let charstring = |b: &[u8], len_iv: i64| if len_iv < 0 { b.to_vec() } else { decrypt(b, 4330, len_iv as usize) };
        let mut w = Words { data: &private, pos: 0 };
        while let Some(t) = w.next() {
            match t {
                b"/lenIV" => len_iv = w.next().and_then(|v| std::str::from_utf8(v).ok()?.parse().ok()).unwrap_or(4).clamp(-1, 64),
                b"/Subrs" if f.subrs.is_empty() => {
                    let Some(count) = w.int() else { continue };
                    f.subrs = vec![Vec::new(); count.min(MAX_ENTRIES)];
                    let mut left = f.subrs.len();
                    while left > 0 {
                        let back = w.pos;
                        match w.next() {
                            Some(b"dup") => {
                                let (Some(i), Some(len)) = (w.int(), w.int()) else { break };
                                let Some(bytes) = w.binary(len) else { break };
                                if let Some(s) = f.subrs.get_mut(i) {
                                    *s = charstring(bytes, len_iv);
                                }
                                left -= 1;
                            }
                            Some(b"array" | b"NP" | b"|" | b"noaccess" | b"put" | b"readonly" | b"executeonly") => {}
                            _ => {
                                w.pos = back;
                                break;
                            }
                        }
                    }
                }
                b"/CharStrings" => {
                    if w.int().is_none() {
                        continue;
                    }
                    while let Some(t) = w.next() {
                        if let Some(name) = t.strip_prefix(b"/") {
                            // Un programa cortado sirve hasta donde llega.
                            let Some(bytes) = w.int().and_then(|len| w.binary(len)) else { break };
                            if f.glyphs.len() < MAX_ENTRIES {
                                f.by_name.entry(name.to_vec()).or_insert(f.glyphs.len() as u16);
                                f.glyphs.push(charstring(bytes, len_iv));
                            }
                        } else if t == b"end" {
                            break;
                        }
                    }
                    break;
                }
                _ => {}
            }
        }
        (f.glyphs.len() > 1).then_some(f)
    }

    /// Indice del glifo de nombre `name` (0 = no esta).
    pub(crate) fn glyph(&self, name: &[u8]) -> u16 {
        self.by_name.get(name).copied().unwrap_or(0)
    }

    /// Traza el glifo `gid`: su anchura de `hsbw` (o `None` si el charstring no vale) y el trabajo
    /// hecho.
    pub(crate) fn outline(&self, gid: u16, sink: &mut dyn OutlineSink) -> (Option<f64>, u64) {
        let mut st = State {
            font: self,
            sink,
            stack: Vec::with_capacity(MAX_STACK),
            ps: Vec::new(),
            x: 0.0,
            y: 0.0,
            origin: (0.0, 0.0),
            sbx: 0.0,
            width: 0.0,
            open: false,
            flex: None,
            ops: 0,
            done: false,
            accented: false,
        };
        let ok = gid != 0 && self.glyphs.get(gid as usize).is_some_and(|c| st.run(c, 0).is_some());
        st.close();
        (ok.then_some(st.width), st.ops)
    }
}

struct State<'a, 's> {
    font: &'a Type1,
    sink: &'s mut dyn OutlineSink,
    stack: Vec<f64>,
    /// Pila de PostScript de `callothersubr`/`pop`.
    ps: Vec<f64>,
    x: f64,
    y: f64,
    /// Desplazamiento del acento de `seac`.
    origin: (f64, f64),
    sbx: f64,
    width: f64,
    open: bool,
    /// Punto de partida y puntos de referencia de un flex en curso.
    flex: Option<Vec<(f64, f64)>>,
    ops: u64,
    done: bool,
    accented: bool,
}

impl State<'_, '_> {
    fn close(&mut self) {
        if self.open {
            self.sink.close();
            self.open = false;
        }
    }

    fn start(&mut self) {
        if !self.open {
            self.sink.move_to(self.x as f32, self.y as f32);
            self.open = true;
        }
    }

    fn move_by(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        // Dentro de un flex los movimientos solo marcan puntos.
        if self.flex.is_none() {
            self.close();
            self.start();
        }
    }

    fn line_by(&mut self, dx: f64, dy: f64) {
        self.start();
        self.x += dx;
        self.y += dy;
        self.sink.line_to(self.x as f32, self.y as f32);
    }

    fn curve(&mut self, a: (f64, f64), b: (f64, f64), c: (f64, f64)) {
        self.start();
        (self.x, self.y) = c;
        self.sink.cubic_to(a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32, c.0 as f32, c.1 as f32);
    }

    fn curve_by(&mut self, d: [f64; 6]) {
        let a = (self.x + d[0], self.y + d[1]);
        let b = (a.0 + d[2], a.1 + d[3]);
        self.curve(a, b, (b.0 + d[4], b.1 + d[5]));
    }

    /// Los primeros `N` operandos; vacia la pila.
    fn args<const N: usize>(&mut self) -> Option<[f64; N]> {
        let a = self.stack.get(..N)?.try_into().ok()?;
        self.stack.clear();
        Some(a)
    }

    fn push(&mut self, v: f64) -> Option<()> {
        if self.stack.len() >= MAX_STACK || !v.is_finite() {
            return None;
        }
        self.stack.push(v);
        Some(())
    }

    fn run(&mut self, code: &[u8], depth: u32) -> Option<()> {
        if depth > MAX_SUBR_DEPTH {
            return None;
        }
        let mut p = 0;
        while p < code.len() && !self.done {
            self.ops += 1;
            if self.ops > MAX_GLYPH_OPS {
                return None;
            }
            let b = code[p];
            p += 1;
            match b {
                32..=246 => self.push(b as f64 - 139.0)?,
                247..=254 => {
                    let v = (b as f64 - if b <= 250 { 247.0 } else { 251.0 }) * 256.0 + *code.get(p)? as f64 + 108.0;
                    p += 1;
                    self.push(if b <= 250 { v } else { -v })?;
                }
                255 => {
                    let v = i32::from_be_bytes(code.get(p..p + 4)?.try_into().ok()?);
                    p += 4;
                    self.push(v as f64)?;
                }
                13 => {
                    let [sbx, wx] = self.args()?;
                    (self.sbx, self.width) = (sbx, wx);
                    (self.x, self.y) = (self.origin.0 + sbx, self.origin.1);
                }
                21 => {
                    let [dx, dy] = self.args()?;
                    self.move_by(dx, dy);
                }
                22 => {
                    let [dx] = self.args()?;
                    self.move_by(dx, 0.0);
                }
                4 => {
                    let [dy] = self.args()?;
                    self.move_by(0.0, dy);
                }
                5 => {
                    let [dx, dy] = self.args()?;
                    self.line_by(dx, dy);
                }
                6 => {
                    let [dx] = self.args()?;
                    self.line_by(dx, 0.0);
                }
                7 => {
                    let [dy] = self.args()?;
                    self.line_by(0.0, dy);
                }
                8 => {
                    let d = self.args()?;
                    self.curve_by(d);
                }
                30 => {
                    let [dy1, dx2, dy2, dx3] = self.args()?;
                    self.curve_by([0.0, dy1, dx2, dy2, dx3, 0.0]);
                }
                31 => {
                    let [dx1, dx2, dy2, dy3] = self.args()?;
                    self.curve_by([dx1, 0.0, dx2, dy2, 0.0, dy3]);
                }
                9 => {
                    self.close();
                    self.stack.clear();
                }
                // Instrucciones de ajuste a la rejilla: no cambian el contorno.
                1 | 3 => self.stack.clear(),
                10 => {
                    let i = self.stack.pop()?;
                    let font = self.font;
                    self.run(font.subrs.get(usize::try_from(i as i64).ok()?)?, depth + 1)?;
                }
                11 => return Some(()),
                14 => self.done = true,
                12 => {
                    let b1 = *code.get(p)?;
                    p += 1;
                    match b1 {
                        0..=2 => self.stack.clear(),
                        6 => {
                            let [asb, adx, ady, base, accent] = self.args()?;
                            self.seac(asb, adx, ady, base, accent, depth)?;
                        }
                        7 => {
                            let [sbx, sby, wx, _] = self.args()?;
                            (self.sbx, self.width) = (sbx, wx);
                            (self.x, self.y) = (self.origin.0 + sbx, self.origin.1 + sby);
                        }
                        12 => {
                            let (b, a) = (self.stack.pop()?, self.stack.pop()?);
                            if b == 0.0 {
                                return None;
                            }
                            self.push(a / b)?;
                        }
                        16 => self.other_subr()?,
                        17 => {
                            let v = self.ps.pop().unwrap_or(0.0);
                            self.push(v)?;
                        }
                        33 => {
                            let [x, y] = self.args()?;
                            (self.x, self.y) = (self.origin.0 + x, self.origin.1 + y);
                        }
                        _ => return None,
                    }
                }
                _ => return None,
            }
        }
        Some(())
    }

    fn other_subr(&mut self) -> Option<()> {
        let (which, n) = (self.stack.pop()? as i64, self.stack.pop()?);
        let n = usize::try_from(n as i64).ok()?;
        let first = self.stack.len().checked_sub(n)?;
        let args: Vec<f64> = self.stack.split_off(first);
        self.ps.clear();
        match which {
            // Fin de flex: dos curvas por los seis puntos; el primero es solo de referencia.
            0 => {
                let pts = self.flex.take()?;
                let &[start, _, a, b, c, d, e, f] = pts.as_slice() else { return None };
                if !self.open {
                    self.sink.move_to(start.0 as f32, start.1 as f32);
                    self.open = true;
                }
                self.curve(a, b, c);
                self.curve(d, e, f);
                // `pop pop setcurrentpoint` recupera x e y.
                self.ps.extend([*args.get(2)?, *args.get(1)?]);
            }
            1 => self.flex = Some(vec![(self.x, self.y)]),
            2 => {
                let at = (self.x, self.y);
                let pts = self.flex.as_mut()?;
                if pts.len() >= 8 {
                    return None;
                }
                pts.push(at);
            }
            // Sustitucion de instrucciones (3) y desconocidas: `pop` devuelve los argumentos.
            _ => self.ps.extend(args.iter().rev()),
        }
        Some(())
    }

    /// Letra acentuada: la base y, desplazado, el acento, ambos por su codigo estandar.
    fn seac(&mut self, asb: f64, adx: f64, ady: f64, base: f64, accent: f64, depth: u32) -> Option<()> {
        if self.accented {
            return None;
        }
        self.accented = true;
        let font = self.font;
        let glyph = |code: f64| {
            let name = names::STANDARD.get(usize::try_from(code as i64).ok()?)?;
            font.glyphs.get(font.glyph(name.as_bytes()) as usize).filter(|g| !g.is_empty())
        };
        let (width, sbx) = (self.width, self.sbx);
        for (code, origin) in [(base, (0.0, 0.0)), (accent, (sbx + adx - asb, ady))] {
            self.close();
            self.stack.clear();
            self.flex = None;
            self.origin = origin;
            self.done = false;
            self.run(glyph(code)?, depth + 1)?;
        }
        self.width = width;
        self.done = true;
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eexec_round_trip_and_hex() {
        // Cifrado segun 7.2 de la especificacion, para comprobar el descifrado.
        let encrypt = |plain: &[u8]| {
            let mut r = 55665u16;
            plain
                .iter()
                .map(|&p| {
                    let c = p ^ (r >> 8) as u8;
                    r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
                    c
                })
                .collect::<Vec<u8>>()
        };
        let c = encrypt(b"XXXXdup /Private");
        assert_eq!(decrypt(&c, 55665, 4), b"dup /Private");
        let hex: String = c.iter().map(|b| format!("{b:02X}")).collect();
        assert_eq!(eexec(format!("\r\n{hex}\n0000").as_bytes())[..12], *b"dup /Private");
    }

    #[test]
    fn broken_programs_are_none() {
        assert!(Type1::parse(b"").is_none());
        assert!(Type1::parse(b"eexec").is_none());
        assert!(Type1::parse(&[0x80, 1, 0xff, 0xff, 0xff, 0xff]).is_none());
        // Longitudes que mienten.
        let mut w = Words { data: b"RD abc", pos: 0 };
        assert!(w.binary(usize::MAX).is_none());
        assert!(w.binary(10).is_none());
    }
}
