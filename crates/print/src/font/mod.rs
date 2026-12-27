//! El texto: cada glifo usado recibe un codigo de un byte en alguna fuente del documento, y al final
//! se escriben esas fuentes con solo esos glifos y con el texto del que salieron, para poder
//! seleccionar y buscar.
//!
//! - Con contornos TrueType: un TrueType recortado.
//! - CFF, variaciones y color: Type 3, con el contorno (o el dibujo) de cada glifo.
//! - Si la fuente prohibe incrustarse (`OS/2.fsType`): los contornos se dibujan como trazados y
//!   encima va el texto invisible, en una Type 3 sin dibujos.

mod truetype;
mod type3;
mod unicode;

use crate::Error;
use crate::image::Images;
use crate::object::{Pdf, Resources, num, op};
use sillar_gfx::render::Renderer;
use sillar_gfx::{Color, GlyphInstance};
use sillar_text::Font;
use sillar_text::font::Tag;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;

/// Fuentes del documento (cada una con hasta 255 glifos), como mucho.
const MAX_SUBSETS: usize = 16_384;

/// Un glifo y, si es de color, con que color de primer plano.
type Glyph = (u16, Option<[u8; 4]>);

struct Subset {
    id: u32,
    color: bool,
    glyphs: Vec<Glyph>,
}

struct Face {
    font: Font,
    restricted: bool,
    truetype: bool,
    codes: BTreeMap<Glyph, (usize, u8)>,
    /// La fuente que aun tiene codigos libres, sin color y con el.
    open: [Option<usize>; 2],
    subsets: Vec<Subset>,
}

#[derive(Default)]
pub(crate) struct Fonts {
    faces: Vec<Face>,
    by_key: BTreeMap<u64, usize>,
    subsets: usize,
    /// El formulario con el contorno de un glifo, por cara, glifo y negrita.
    forms: BTreeMap<(usize, u16, bool), u32>,
    /// Familias que salen como trazados porque no dejan incrustarse.
    pub outlined: Vec<String>,
}

/// Un tramo de glifos de la lista de dibujo.
pub(crate) struct Run<'a> {
    pub font: &'a Font,
    pub size: f32,
    pub color: Color,
    pub bold: bool,
    pub italic: bool,
    pub glyphs: &'a [GlyphInstance],
}

/// Si la fuente prohibe incrustar un recorte de sus contornos.
fn restricted(font: &Font) -> bool {
    let Some(os2) = font.table(Tag(*b"OS/2")) else { return false };
    let Some(kind) = os2.get(8..10).map(|b| u16::from_be_bytes([b[0], b[1]])) else { return false };
    // Licencia restringida y nada mas; sin recortes; o solo mapas de bits.
    kind & 0x000F == 0x0002 || kind & 0x0300 != 0
}

/// La anchura de un glifo en milesimas del em.
fn width(font: &Font, gid: u16) -> f32 {
    font.advance(gid) * 1000.0 / f32::from(font.units_per_em().max(1))
}

impl Fonts {
    fn face(&mut self, font: &Font) -> usize {
        if let Some(&i) = self.by_key.get(&font.key()) {
            return i;
        }
        let restricted = restricted(font);
        if restricted {
            let family = font.names().family;
            if !self.outlined.contains(&family) {
                self.outlined.push(family);
            }
        }
        let varied = font.is_variable() && font.coords().iter().any(|&c| c != 0.0);
        let truetype = !font.is_cff() && !varied && font.has_table(Tag(*b"glyf")) && font.has_table(Tag(*b"loca"));
        self.faces.push(Face { font: font.clone(), restricted, truetype, codes: BTreeMap::new(), open: [None; 2], subsets: Vec::new() });
        self.by_key.insert(font.key(), self.faces.len() - 1);
        self.faces.len() - 1
    }

    /// El objeto de la fuente y el codigo con los que se escribe `glyph`.
    fn code<W: Write>(&mut self, pdf: &mut Pdf<W>, face: usize, glyph: Glyph) -> Result<(u32, u8), Error> {
        let f = &mut self.faces[face];
        if let Some(&(subset, code)) = f.codes.get(&glyph) {
            return Ok((f.subsets[subset].id, code));
        }
        let color = usize::from(glyph.1.is_some());
        let subset = match f.open[color].filter(|&s| f.subsets[s].glyphs.len() < 255) {
            Some(s) => s,
            None => {
                self.subsets += 1;
                if self.subsets > MAX_SUBSETS {
                    return Err(Error::TooLarge);
                }
                f.subsets.push(Subset { id: pdf.id(), color: color == 1, glyphs: Vec::new() });
                f.open[color] = Some(f.subsets.len() - 1);
                f.subsets.len() - 1
            }
        };
        f.subsets[subset].glyphs.push(glyph);
        let code = f.subsets[subset].glyphs.len() as u8;
        f.codes.insert(glyph, (subset, code));
        Ok((f.subsets[subset].id, code))
    }

    /// Escribe un tramo en `out`, que ya tiene el origen arriba a la izquierda y `y` hacia abajo.
    pub fn show<W: Write>(&mut self, pdf: &mut Pdf<W>, resources: &mut Resources, out: &mut String, run: &Run<'_>) -> Result<(), Error> {
        let face = self.face(run.font);
        let restricted = self.faces[face].restricted;
        let rgb = [run.color.r, run.color.g, run.color.b].map(|c| f32::from(c) / 255.0);
        // Inclinacion de la cursiva fingida, con el texto de pie sobre un eje `y` hacia abajo.
        let skew = if run.italic { sillar_text::SYNTHETIC_SLANT } else { 0.0 };
        out.push_str("q\n");
        op(out, &rgb, "rg");
        if run.bold {
            op(out, &rgb, "RG");
            // La pantalla engorda `size / 24` a lo ancho; un trazo engorda tambien a lo alto, asi que
            // con la mitad queda igual de oscuro.
            op(out, &[(run.size / 48.0).max(0.25)], "w");
        }
        if restricted {
            for g in run.glyphs {
                let form = self.form(pdf, face, g.id, run.bold)?;
                resources.xobjects.insert(form);
                let s = run.size / 1000.0;
                out.push_str("q ");
                op(out, &[s, 0.0, skew * s, -s, g.x, g.y], "cm");
                let _ = writeln!(out, "/X{form} Do Q");
            }
        }
        out.push_str("BT\n");
        if restricted {
            out.push_str("3 Tr\n");
        } else if run.bold {
            out.push_str("2 Tr\n");
        }
        // La cadena pendiente y donde caeria su siguiente glifo.
        let (mut pending, mut next, mut current) = (String::new(), None::<(f32, f32)>, 0);
        for g in run.glyphs {
            let color = (!restricted && run.font.is_color_glyph(g.id)).then_some([run.color.r, run.color.g, run.color.b, 255]);
            let (font, code) = self.code(pdf, face, (g.id, color))?;
            let follows = font == current && next.is_some_and(|(x, y)| (g.x - x).abs() < 0.01 && g.y == y);
            if !follows {
                if !pending.is_empty() {
                    let _ = writeln!(out, "<{pending}> Tj");
                    pending.clear();
                }
                if font != current {
                    resources.fonts.insert(font);
                    let _ = write!(out, "/F{font} ");
                    op(out, &[run.size], "Tf");
                    current = font;
                }
                op(out, &[1.0, 0.0, skew, -1.0, g.x, g.y], "Tm");
            }
            let _ = write!(pending, "{code:02X}");
            next = Some((g.x + width(run.font, g.id) * run.size / 1000.0, g.y));
        }
        if !pending.is_empty() {
            let _ = writeln!(out, "<{pending}> Tj");
        }
        out.push_str("ET\nQ\n");
        Ok(())
    }

    fn form<W: Write>(&mut self, pdf: &mut Pdf<W>, face: usize, gid: u16, bold: bool) -> Result<u32, Error> {
        if let Some(&id) = self.forms.get(&(face, gid, bold)) {
            return Ok(id);
        }
        let font = &self.faces[face].font;
        let mut path = String::new();
        let bbox = type3::outline(font, gid, &mut path);
        // La negrita fingida engorda el contorno con un trazo del color del relleno.
        path.push_str(if bold { "B\n" } else { "f\n" });
        let mut entries = String::from("/Type /XObject /Subtype /Form /BBox [");
        for v in [bbox[0] - 50.0, bbox[1] - 50.0, bbox[2] + 50.0, bbox[3] + 50.0] {
            num(&mut entries, v);
            entries.push(' ');
        }
        entries.push_str("] /Resources << >>");
        let id = pdf.id();
        pdf.stream(id, &entries, if path.len() > 2 { path.as_bytes() } else { b"" })?;
        self.forms.insert((face, gid, bold), id);
        Ok(id)
    }

    /// Escribe las fuentes usadas. `stop` se consulta en cada fuente y en cada glifo.
    pub fn finish<W: Write>(&mut self, pdf: &mut Pdf<W>, images: &mut Images, renderer: &Renderer, stop: &mut dyn FnMut() -> bool) -> Result<(), Error> {
        for (number, face) in self.faces.iter().enumerate() {
            if face.subsets.is_empty() {
                continue;
            }
            let text = unicode::texts(&face.font);
            for (index, subset) in face.subsets.iter().enumerate() {
                if stop() {
                    return Err(Error::Cancelled);
                }
                let cmap = pdf.id();
                pdf.stream(cmap, "", to_unicode(&subset.glyphs, &text).as_bytes())?;
                let widths: Vec<f32> = subset.glyphs.iter().map(|g| width(&face.font, g.0)).collect();
                let common = {
                    let mut c = format!("/FirstChar 1 /LastChar {} /ToUnicode {cmap} 0 R /Widths [", subset.glyphs.len());
                    for &w in &widths {
                        num(&mut c, w);
                        c.push(' ');
                    }
                    c.push(']');
                    c
                };
                let gids: Vec<u16> = subset.glyphs.iter().map(|g| g.0).collect();
                let file = (face.truetype && !face.restricted && !subset.color).then(|| truetype::subset(&face.font, &gids)).flatten();
                match file {
                    Some(file) => write_truetype(pdf, subset.id, &face.font, (number, index), &file, &common)?,
                    None => {
                        let kind = if face.restricted {
                            type3::Kind::Blank
                        } else if subset.color {
                            type3::Kind::Color(images, renderer)
                        } else {
                            type3::Kind::Shapes
                        };
                        type3::write(pdf, subset.id, &face.font, &subset.glyphs, kind, &common, stop)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Las seis letras que distinguen un recorte, y el nombre de la fuente sin nada raro.
fn name(font: &Font, (face, subset): (usize, usize)) -> String {
    let mut n = face * 251 + subset;
    let mut out = String::new();
    for _ in 0..6 {
        out.push(char::from(b'A' + (n % 26) as u8));
        n /= 26;
    }
    out.push('+');
    let own: String = font.names().postscript_name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(63).collect();
    out.push_str(if own.is_empty() { "Font" } else { &own });
    out
}

fn write_truetype<W: Write>(pdf: &mut Pdf<W>, id: u32, font: &Font, number: (usize, usize), file: &[u8], common: &str) -> Result<(), Error> {
    let name = name(font, number);
    let program = pdf.id();
    pdf.stream(program, &format!("/Length1 {}", file.len()), file)?;
    let em = 1000.0 / f32::from(font.units_per_em().max(1));
    let head = font.table(Tag(*b"head")).unwrap_or_default();
    let side = |at: usize| head.get(at..at + 2).map_or(0.0, |b| f32::from(i16::from_be_bytes([b[0], b[1]])) * em);
    let metrics = font.metrics();
    let mut body = format!(
        "<< /Type /FontDescriptor /FontName /{name} /Flags 4 /ItalicAngle {} /StemV 80 /FontFile2 {program} 0 R",
        if font.style().italic { -12 } else { 0 }
    );
    for (key, v) in [("/Ascent", metrics.ascent * em), ("/Descent", -metrics.descent.abs() * em), ("/CapHeight", metrics.cap_height * em)] {
        let _ = write!(body, " {key} ");
        num(&mut body, v);
    }
    body.push_str(" /FontBBox [");
    for at in [36, 38, 40, 42] {
        num(&mut body, side(at));
        body.push(' ');
    }
    body.push_str("] >>");
    let descriptor = pdf.id();
    pdf.object(descriptor, &body)?;
    pdf.object(id, &format!("<< /Type /Font /Subtype /TrueType /BaseFont /{name} /FontDescriptor {descriptor} 0 R {common} >>"))
}

/// El CMap de codigos a texto de una fuente.
fn to_unicode(glyphs: &[Glyph], text: &BTreeMap<u16, String>) -> String {
    let mut out = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n\
         1 begincodespacerange\n<00> <FF>\nendcodespacerange\n",
    );
    for (block, chunk) in glyphs.chunks(100).enumerate() {
        let _ = writeln!(out, "{} beginbfchar", chunk.len());
        for (i, g) in chunk.iter().enumerate() {
            let _ = write!(out, "<{:02X}> <", block * 100 + i + 1);
            for unit in text.get(&g.0).map_or("\u{FFFD}", String::as_str).encode_utf16() {
                let _ = write!(out, "{unit:04X}");
            }
            out.push_str(">\n");
        }
        out.push_str("endbfchar\n");
    }
    out.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    out
}
