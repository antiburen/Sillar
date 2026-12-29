//! Fuentes compuestas (ISO 32000-1, 9.7): `Type0` con su CIDFont (`CIDFontType0` o
//! `CIDFontType2`), la codificacion (`Identity-H/V`, CMap incrustado o `Uni*` predefinido), las
//! metricas `W`/`DW`/`W2`/`DW2` y el paso de cada codigo a CID, glifo y caracter.
//!
//! Los CMaps predefinidos que necesitan las tablas de las colecciones de Adobe (`90ms-RKSJ`,
//! `GBK-EUC`, `ETen-B5`...) no estan: solo se leen si la fuente trae `ToUnicode`.

use crate::Error;
use crate::cmap::{self, CMap};
use crate::document::Document;
use crate::font::{self, Face, FontSource, PdfFont, Program, Programs};
use crate::fontfile::CffInfo;
use crate::object::{Dict, Object};
use sillar_text::Font;
use std::rc::Rc;

/// Tramos de anchuras o de metricas verticales que se leen como mucho.
const MAX_METRICS: usize = 1 << 17;
/// Letras del sistema de reserva para lo que la sustituta no tiene.
const MAX_FALLBACKS: usize = 3;

#[derive(Clone, Copy)]
enum Utf {
    Ucs2,
    Utf8,
    Utf16,
    Utf32,
}

enum Encoding {
    Identity,
    /// `Uni*-...`: el codigo es el caracter; su CID no se conoce.
    Unicode(Utf),
    CMap(Box<CMap>),
    /// Predefinido sin tabla: codigos y caracteres salen del `ToUnicode`.
    ByToUnicode,
}

/// Valores por tramos de CID, ordenados por el primero.
struct Metrics<T>(Vec<(u32, u32, T)>);

impl<T: Copy> Metrics<T> {
    fn get(&self, cid: u32) -> Option<T> {
        let i = self.0.partition_point(|r| r.0 <= cid).checked_sub(1)?;
        let r = self.0[i];
        (cid <= r.1).then_some(r.2)
    }
}

/// Lee `W` (`N` = 1) o `W2` (`N` = 3): `c [v...]` o `primero ultimo v...`.
fn metrics<const N: usize>(doc: &Document, a: &[Object]) -> Result<Metrics<[f32; N]>, Error> {
    let mut out: Vec<(u32, u32, [f32; N])> = Vec::new();
    let cid = |v: f64| v.clamp(0.0, 65_535.0) as u32;
    let mut i = 0;
    while i + 1 < a.len() && out.len() < MAX_METRICS {
        let Some(first) = doc.resolve(&a[i])?.as_f64().map(cid) else { break };
        match doc.resolve(&a[i + 1])? {
            Object::Array(list) => {
                doc.budget().steps(list.len() as u64)?;
                for (k, group) in list.as_chunks::<N>().0.iter().enumerate().take(MAX_METRICS - out.len()) {
                    let mut v = [0.0; N];
                    for (v, o) in v.iter_mut().zip(group) {
                        *v = (doc.resolve(o)?.as_f64().unwrap_or(0.0) / 1000.0) as f32;
                    }
                    let c = first.saturating_add(k as u32);
                    out.push((c, c, v));
                }
                i += 2;
            }
            last => {
                let (Some(last), Some(values)) = (last.as_f64().map(cid), a.get(i + 2..i + 2 + N)) else { break };
                let mut v = [0.0; N];
                for (v, o) in v.iter_mut().zip(values) {
                    *v = (doc.resolve(o)?.as_f64().unwrap_or(0.0) / 1000.0) as f32;
                }
                out.push((first, last, v));
                i += 2 + N;
            }
        }
    }
    out.sort_by_key(|r| r.0);
    Ok(Metrics(out))
}

/// De CID a glifo del programa.
enum GidMap {
    Identity,
    /// `CIDToGIDMap`.
    Table(Vec<u16>),
    /// Juego de caracteres de un CFF por CID.
    Charset(Rc<CffInfo>),
}

pub(crate) struct Composite {
    encoding: Encoding,
    pub(crate) vertical: bool,
    to_unicode: Option<CMap>,
    widths: Metrics<[f32; 1]>,
    default_width: f32,
    vmetrics: Metrics<[f32; 3]>,
    /// `DW2`: altura del origen vertical y avance.
    default_vertical: [f32; 2],
    gids: GidMap,
}

impl Composite {
    /// El codigo (con su longitud, ver [`cmap::key`]) con el que empieza `s`, y los bytes que ocupa.
    pub(crate) fn decode(&self, s: &[u8]) -> (u64, usize) {
        let len = match &self.encoding {
            Encoding::Identity => 2,
            Encoding::Unicode(Utf::Ucs2) => 2,
            Encoding::Unicode(Utf::Utf32) => 4,
            Encoding::Unicode(Utf::Utf16) => {
                if s.first().is_some_and(|b| (0xD8..0xDC).contains(b)) {
                    4
                } else {
                    2
                }
            }
            Encoding::Unicode(Utf::Utf8) => match s.first().copied().unwrap_or(0) {
                0xF0.. => 4,
                0xE0.. => 3,
                0xC0.. => 2,
                _ => 1,
            },
            Encoding::CMap(m) => m.code_len(s).unwrap_or(if m.identity { 2 } else { 1 }),
            Encoding::ByToUnicode => self.to_unicode.as_ref().and_then(|m| m.code_len(s)).unwrap_or(1),
        };
        let len = len.min(s.len()).max(1);
        (cmap::key(len, cmap::code_of(&s[..len.min(s.len())])), len)
    }

    fn cid(&self, key: u64) -> Option<u32> {
        let (len, code) = ((key >> 32) as usize, key as u32);
        match &self.encoding {
            Encoding::Identity => Some(code),
            Encoding::Unicode(_) | Encoding::ByToUnicode => None,
            Encoding::CMap(m) => m.cid(len, code).or_else(|| m.identity.then_some(code)),
        }
    }

    pub(crate) fn unicode(&self, key: u64) -> Option<char> {
        let (len, code) = ((key >> 32) as usize, key as u32);
        if let Some(c) = self.to_unicode.as_ref().and_then(|m| m.unicode(len, code)) {
            return Some(c);
        }
        match &self.encoding {
            Encoding::Unicode(Utf::Ucs2 | Utf::Utf32) => char::from_u32(code),
            Encoding::Unicode(Utf::Utf16) if len == 2 => char::from_u32(code),
            Encoding::Unicode(Utf::Utf16) => char::decode_utf16([(code >> 16) as u16, code as u16]).next()?.ok(),
            Encoding::Unicode(Utf::Utf8) => std::str::from_utf8(&code.to_be_bytes()[4 - len.clamp(1, 4)..]).ok()?.chars().next(),
            _ => None,
        }
    }

    /// Glifo del programa incrustado para `key`, si se sabe su CID.
    pub(crate) fn gid(&self, key: u64) -> Option<u16> {
        let cid = self.cid(key)?;
        Some(match &self.gids {
            GidMap::Identity => u16::try_from(cid).unwrap_or(0),
            GidMap::Table(t) => t.get(cid as usize).copied().unwrap_or(0),
            GidMap::Charset(c) => c.cid_glyph(cid),
        })
    }

    /// Anchura en espacio de texto, o `None` si no se sabe el CID.
    pub(crate) fn width(&self, key: u64) -> Option<f32> {
        self.cid(key).map(|c| self.widths.get(c).map_or(self.default_width, |w| w[0]))
    }

    /// Vector de posicion y avance vertical, en espacio de texto.
    pub(crate) fn vertical_metrics(&self, key: u64, width: f32) -> [f32; 3] {
        let [vy, w1] = self.default_vertical;
        match self.cid(key).and_then(|c| self.vmetrics.get(c)) {
            Some([w1, vx, vy]) => [vx, vy, w1],
            None => [width / 2.0, vy, w1],
        }
    }
}

/// Codificacion por nombre predefinido.
fn predefined(name: &[u8]) -> Option<Encoding> {
    if matches!(name, b"Identity-H" | b"Identity-V") {
        return Some(Encoding::Identity);
    }
    let has = |w: &[u8]| name.windows(w.len()).any(|x| x == w);
    if !name.starts_with(b"Uni") {
        return None;
    }
    let utf = if has(b"-UCS2-") {
        Utf::Ucs2
    } else if has(b"-UTF16-") {
        Utf::Utf16
    } else if has(b"-UTF32-") {
        Utf::Utf32
    } else if has(b"-UTF8-") {
        Utf::Utf8
    } else {
        return None;
    };
    Some(Encoding::Unicode(utf))
}

/// Familias con los caracteres de una coleccion, y si es de ideogramas.
fn families(ordering: &[u8]) -> (&'static [&'static str], bool) {
    match ordering {
        b"Japan1" => (&["Yu Gothic", "MS Gothic", "Meiryo", "Noto Sans CJK JP"], true),
        b"GB1" => (&["Microsoft YaHei", "SimSun", "Noto Sans CJK SC"], true),
        b"CNS1" => (&["Microsoft JhengHei", "MingLiU", "Noto Sans CJK TC"], true),
        b"Korea1" => (&["Malgun Gothic", "Noto Sans CJK KR"], true),
        _ => (&["Segoe UI Symbol", "Segoe UI", "Microsoft YaHei", "Malgun Gothic", "Nirmala UI", "DejaVu Sans"], false),
    }
}

pub(crate) fn load(doc: &Document, d: &Dict, fonts: &dyn FontSource, programs: &mut Programs) -> Result<PdfFont, Error> {
    let descendant = match doc.get_key(d, "DescendantFonts")? {
        Some(Object::Array(a)) => match a.first() {
            Some(o) => doc.resolve(o)?.as_dict().cloned(),
            None => None,
        },
        _ => None,
    };
    let Some(cid_font) = descendant else { return Err(Error::Unsupported("fuente compuesta sin descendiente")) };
    let to_unicode = match doc.get_key(d, "ToUnicode")? {
        Some(Object::Stream(s)) => Some(read_cmap(doc, &s)?),
        _ => None,
    };

    let vertical;
    let encoding = match doc.get_key(d, "Encoding")? {
        Some(Object::Name(n)) => {
            vertical = n.ends_with(b"-V");
            match predefined(&n) {
                Some(e) => e,
                None if to_unicode.is_some() => Encoding::ByToUnicode,
                None => return Err(Error::Unsupported("CMap predefinido")),
            }
        }
        Some(Object::Stream(s)) => {
            let mut m = read_cmap(doc, &s)?;
            if let Some(base) = doc.get_key(&s.dict, "UseCMap")? {
                m.identity |= base.as_name().is_some_and(|n| n.starts_with(b"Identity-"));
            }
            vertical = m.vertical || doc.get_key(&s.dict, "WMode")?.and_then(|w| w.as_int()) == Some(1);
            Encoding::CMap(Box::new(m))
        }
        _ => return Err(Error::Unsupported("fuente compuesta sin codificacion")),
    };

    let number = |k: &str| -> Result<Option<f64>, Error> { Ok(doc.get_key(&cid_font, k)?.and_then(|v| v.as_f64())) };
    let default_width = (number("DW")?.unwrap_or(1000.0) / 1000.0) as f32;
    let array =
        |k: &str| -> Result<Vec<Object>, Error> { Ok(doc.get_key(&cid_font, k)?.and_then(|w| w.as_array().map(<[Object]>::to_vec)).unwrap_or_default()) };
    let widths = metrics::<1>(doc, &array("W")?)?;
    let vmetrics = metrics::<3>(doc, &array("W2")?)?;
    let mut default_vertical = [0.88, -1.0];
    for (v, o) in default_vertical.iter_mut().zip(&array("DW2")?) {
        *v = doc.resolve(o)?.as_f64().map_or(*v, |x| (x / 1000.0) as f32);
    }

    let base = doc.get_key(&cid_font, "BaseFont")?.and_then(|b| b.as_name().map(font::clean_name)).unwrap_or_default();
    let desc = doc.get_key(&cid_font, "FontDescriptor")?.and_then(|o| o.as_dict().cloned()).unwrap_or_default();
    let mut gids = GidMap::Identity;
    let mut face = None;
    let mut matrix = [0.001, 0.0, 0.0, 0.001, 0.0, 0.0];
    let mut fallbacks = Vec::new();
    match font::embedded(doc, &desc, programs)? {
        Some((Face::Sfnt(f), prog, info)) => {
            let u = 1.0 / f.units_per_em().max(1) as f64;
            matrix = [u, 0.0, 0.0, u, 0.0, 0.0];
            match info {
                Some(info) if info.cid => {
                    if prog == Program::Cff {
                        matrix = info.matrix;
                    }
                    gids = GidMap::Charset(info);
                }
                info => {
                    if let (Program::Cff, Some(info)) = (prog, info) {
                        matrix = info.matrix;
                    } else if let Some(Object::Stream(s)) = doc.get_key(&cid_font, "CIDToGIDMap")? {
                        let bytes = doc.stream_bytes(&s)?;
                        gids = GidMap::Table(bytes.as_chunks::<2>().0.iter().take(65_536).map(|c| u16::from_be_bytes(*c)).collect());
                    }
                }
            }
            face = Some((Face::Sfnt(f), prog));
        }
        Some(_) => {}
        None => {
            // Sin programa solo se puede pintar lo que se sabe que caracter es.
            if to_unicode.is_some() || matches!(encoding, Encoding::Unicode(_)) {
                let flags = doc.get_key(&desc, "Flags")?.and_then(|f| f.as_int()).unwrap_or(0);
                let weight = doc.get_key(&desc, "FontWeight")?.and_then(|v| v.as_f64());
                let angle = doc.get_key(&desc, "ItalicAngle")?.and_then(|v| v.as_f64()).unwrap_or(0.0);
                let (family, bold, italic) = font::substitute(&base, flags, weight, angle);
                let ordering = match doc.get_key(&cid_font, "CIDSystemInfo")? {
                    Some(Object::Dict(i)) => doc.get_key(&i, "Ordering")?.and_then(|o| match o {
                        Object::Str(s) => Some(s),
                        _ => None,
                    }),
                    _ => None,
                }
                .unwrap_or_default();
                let primary = fonts.font(&font::family_of(&base), bold, italic).or_else(|| fonts.font(family, bold, italic));
                if let Some(f) = primary {
                    let u = 1.0 / f.units_per_em().max(1) as f64;
                    matrix = [u, 0.0, 0.0, u, 0.0, 0.0];
                    fallbacks = fallback_fonts(&f, fonts, &ordering, to_unicode.as_ref(), bold, italic);
                    face = Some((Face::Sfnt(f), Program::System));
                }
            }
        }
    }
    let composite = Composite { encoding, vertical, to_unicode, widths, default_width, vmetrics, default_vertical, gids };
    Ok(PdfFont::composite(composite, face, matrix, fallbacks))
}

/// Las letras de reserva: solo se cargan si la sustituta no tiene algun caracter del documento o
/// la coleccion es de ideogramas.
fn fallback_fonts(primary: &Font, fonts: &dyn FontSource, ordering: &[u8], to_unicode: Option<&CMap>, bold: bool, italic: bool) -> Vec<Font> {
    let (names, ideographs) = families(ordering);
    let mut missing: Vec<char> = to_unicode
        .map(|m| m.samples().take(4096).filter(|&c| !c.is_whitespace() && !c.is_control() && primary.glyph_index(c) == 0).take(64).collect())
        .unwrap_or_default();
    let mut out = Vec::new();
    if missing.is_empty() && !ideographs {
        return out;
    }
    for name in names {
        if out.len() >= MAX_FALLBACKS || (!ideographs && missing.is_empty()) {
            break;
        }
        if let Some(f) = fonts.font(name, bold, italic) {
            let before = missing.len();
            missing.retain(|&c| f.glyph_index(c) == 0);
            if ideographs || missing.len() < before {
                out.push(f);
            }
        }
    }
    out
}

fn read_cmap(doc: &Document, s: &crate::object::Stream) -> Result<CMap, Error> {
    let bytes = match doc.stream_bytes(s) {
        Ok(b) => b,
        Err(Error::Limit(m)) => return Err(Error::Limit(m)),
        Err(_) => Default::default(),
    };
    let bytes = &bytes[..bytes.len().min(4 << 20)];
    // Analizarlo y ordenarlo cuesta lo que ocupa.
    doc.budget().steps(1 + bytes.len() as u64 / 2)?;
    Ok(CMap::parse(bytes, doc.limits()))
}
