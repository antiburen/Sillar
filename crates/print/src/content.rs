//! La lista de dibujo de una hoja, escrita como contenido de PDF. El contenido va en las
//! coordenadas de la lista (origen arriba a la izquierda, `y` hacia abajo). Lo que PDF no sabe
//! decir (desenfoques, sombras, filtros, bordes con dibujo, algunos degradados) sale como imagen
//! de esa zona (`raster.rs`), y el texto de alrededor sigue siendo texto.

use crate::Error;
use crate::font::{Fonts, Run};
use crate::image::Images;
use crate::object::{Pdf, Resources, num, op};
use sillar_gfx::list::ImageId;
use sillar_gfx::path::Verb;
use sillar_gfx::render::Renderer;
use sillar_gfx::{
    BlendMode, BorderSide, BorderStyle, Color, DisplayList, FillRule, ImageQuality, Item, LineCap, LineJoin, Paint, Path, Radii, Rect, Stroke, Transform,
};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;

/// Grupos unos dentro de otros que se escriben como tales; mas adentro, como imagen.
const MAX_DEPTH: usize = 64;
/// Ordenes que se escriben entre una consulta de cancelacion y la siguiente.
const ORDERS_PER_STOP: u32 = 1024;

/// Lo que dura todo el documento.
pub(crate) struct Document<W> {
    pub pdf: Pdf<W>,
    pub fonts: Fonts,
    pub images: Images,
    pub renderer: Renderer,
    /// Los estados graficos ya escritos, por alfa y modo de mezcla.
    states: BTreeMap<(u8, &'static str), u32>,
    /// Los sombreados ya escritos, por su diccionario.
    pub shadings: BTreeMap<String, u32>,
    /// Zonas que han salido como imagen.
    pub rasterized: usize,
    /// Pixeles de las listas por px CSS.
    pub scale: f32,
}

/// Como se escribe una orden que abre o que necesita lo de debajo.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Direct,
    /// El grupo entero como imagen: dentro hay algo que se combina con el resto de el.
    Raster,
    /// Se combina con todo lo ya pintado, fuera de cualquier capa: imagen de todo hasta ahi.
    Below,
}

/// Donde se esta pintando.
#[derive(Clone, Copy)]
pub(crate) struct State {
    pub ctm: Transform,
    /// Lo que puede verse, en coordenadas de la lista.
    pub clip: Rect,
    depth: usize,
}

impl State {
    pub fn new(clip: Rect) -> State {
        State { ctm: Transform::IDENTITY, clip, depth: 0 }
    }
}

/// Una hoja que se esta escribiendo.
pub(crate) struct Sheet<'a> {
    pub list: &'a DisplayList,
    /// De cada orden que abre, la que la cierra (o el final).
    pub matching: Vec<usize>,
    mode: Vec<Mode>,
    pub resources: Resources,
    /// El objeto del diccionario de recursos, que comparten la hoja y sus formularios.
    pub dictionary: u32,
    /// Imagenes de todo lo de debajo que quedan para esta hoja: cada una repinta la hoja.
    pub below: usize,
    pub stop: &'a mut dyn FnMut() -> bool,
    /// Ordenes escritas.
    orders: u32,
}

pub(crate) fn opens(item: &Item) -> bool {
    matches!(
        item,
        Item::PushClipRect(_) | Item::PushClipRoundedRect(..) | Item::PushClipPath(..) | Item::PushTransform(_) | Item::PushLayer { .. } | Item::PushFilter(_)
    )
}

pub(crate) fn closes(item: &Item) -> bool {
    matches!(item, Item::PopClip | Item::PopTransform | Item::PopLayer)
}

/// Los modos que se aplican a lo que ya hay y no tienen equivalente en PDF.
fn composes(item: &Item) -> bool {
    match item {
        Item::Backdrop { .. } => true,
        Item::PushLayer { blend, .. } => pdf_blend(*blend).is_none(),
        _ => false,
    }
}

impl<'a> Sheet<'a> {
    pub fn new(list: &'a DisplayList, dictionary: u32, below: usize, stop: &'a mut dyn FnMut() -> bool) -> Sheet<'a> {
        let n = list.items.len();
        let (mut matching, mut mode) = (vec![n; n], vec![Mode::Direct; n]);
        // Las ordenes abiertas, y cuales de ellas son capas.
        let (mut open, mut layers) = (Vec::new(), Vec::new());
        for (i, item) in list.items.iter().enumerate() {
            if composes(item) {
                match layers.last() {
                    Some(&layer) => mode[layer] = Mode::Raster,
                    None => mode[i] = Mode::Below,
                }
            }
            if opens(item) {
                open.push(i);
                if matches!(item, Item::PushLayer { .. } | Item::PushFilter(_)) {
                    layers.push(i);
                }
            } else if closes(item)
                && let Some(o) = open.pop()
            {
                matching[o] = i;
                layers.pop_if(|l| *l == o);
            }
        }
        Sheet { list, matching, mode, resources: Resources::default(), dictionary, below, stop, orders: 0 }
    }
}

fn pdf_blend(blend: BlendMode) -> Option<&'static str> {
    Some(match blend {
        BlendMode::Normal => "Normal",
        BlendMode::Multiply => "Multiply",
        BlendMode::Screen => "Screen",
        BlendMode::Overlay => "Overlay",
        BlendMode::Darken => "Darken",
        BlendMode::Lighten => "Lighten",
        BlendMode::ColorDodge => "ColorDodge",
        BlendMode::ColorBurn => "ColorBurn",
        BlendMode::HardLight => "HardLight",
        BlendMode::SoftLight => "SoftLight",
        BlendMode::Difference => "Difference",
        BlendMode::Exclusion => "Exclusion",
        BlendMode::Hue => "Hue",
        BlendMode::Saturation => "Saturation",
        BlendMode::Color => "Color",
        BlendMode::Luminosity => "Luminosity",
        BlendMode::PlusLighter | BlendMode::DestinationIn | BlendMode::SourceOut | BlendMode::Xor => return None,
    })
}

/// El trazado de `path` con los operadores de PDF.
pub(crate) fn write_path(out: &mut String, path: &Path) {
    let mut points = path.points.iter();
    let mut next = || points.next().map_or((0.0, 0.0), |p| (p.x, p.y));
    let (mut at, mut start) = ((0.0, 0.0), (0.0, 0.0));
    for verb in &path.verbs {
        match verb {
            Verb::Move => {
                at = next();
                start = at;
                op(out, &[at.0, at.1], "m");
            }
            Verb::Line => {
                at = next();
                op(out, &[at.0, at.1], "l");
            }
            Verb::Quad => {
                let (q, to) = (next(), next());
                let toward = |a: (f32, f32)| (a.0 + (q.0 - a.0) * 2.0 / 3.0, a.1 + (q.1 - a.1) * 2.0 / 3.0);
                let (c1, c2) = (toward(at), toward(to));
                op(out, &[c1.0, c1.1, c2.0, c2.1, to.0, to.1], "c");
                at = to;
            }
            Verb::Cubic => {
                let (a, b, to) = (next(), next(), next());
                op(out, &[a.0, a.1, b.0, b.1, to.0, to.1], "c");
                at = to;
            }
            Verb::Close => {
                out.push_str("h\n");
                at = start;
            }
        }
    }
}

fn rectangle(out: &mut String, r: Rect) {
    op(out, &[r.x, r.y, r.w.max(0.0), r.h.max(0.0)], "re");
}

pub(crate) fn rounded(out: &mut String, r: Rect, radii: &Radii) {
    if radii.is_zero() {
        rectangle(out, r);
    } else {
        write_path(out, &Path::rounded_rect(r, radii.normalized(&r)));
    }
}

pub(crate) fn matrix(out: &mut String, t: &Transform) {
    op(out, &[t.a, t.b, t.c, t.d, t.e, t.f], "cm");
}

/// Los cuatro lados de un borde sin esquinas redondas, cada uno como poligono.
fn sides_of(r: Rect, w: [f32; 4]) -> [[(f32, f32); 4]; 4] {
    let split = |a: f32, z: f32, wa: f32, wz: f32| {
        if wa + wz <= z - a {
            (a + wa, z - wz)
        } else {
            let m = a + (z - a) * wa / (wa + wz);
            (m, m)
        }
    };
    let (l, t, right, b) = (r.x, r.y, r.right(), r.bottom());
    let (x0, x1) = split(l, right, w[3], w[1]);
    let (y0, y1) = split(t, b, w[0], w[2]);
    [
        [(l, t), (right, t), (x1, y0), (x0, y0)],
        [(right, t), (right, b), (x1, y1), (x1, y0)],
        [(right, b), (l, b), (x0, y1), (x1, y1)],
        [(l, b), (l, t), (x0, y0), (x0, y1)],
    ]
}

impl<W: Write> Document<W> {
    pub fn new(pdf: Pdf<W>, images: Images, renderer: Renderer, scale: f32) -> Self {
        Document { pdf, fonts: Fonts::default(), images, renderer, states: BTreeMap::new(), shadings: BTreeMap::new(), rasterized: 0, scale }
    }

    /// Pone el alfa y la mezcla que siguen (dentro de un `q`).
    fn state(&mut self, sheet: &mut Sheet<'_>, out: &mut String, alpha: u8, blend: &'static str) -> Result<(), Error> {
        if alpha == 255 && blend == "Normal" {
            return Ok(());
        }
        let id = match self.states.get(&(alpha, blend)) {
            Some(&id) => id,
            None => {
                let id = self.pdf.id();
                let mut body = String::from("<< /Type /ExtGState /ca ");
                num(&mut body, f32::from(alpha) / 255.0);
                body.push_str(" /CA ");
                num(&mut body, f32::from(alpha) / 255.0);
                let _ = write!(body, " /BM /{blend} >>");
                self.pdf.object(id, &body)?;
                self.states.insert((alpha, blend), id);
                id
            }
        };
        sheet.resources.states.insert(id);
        let _ = writeln!(out, "/G{id} gs");
        Ok(())
    }

    /// Rellena lo que trace `shape`.
    fn fill(&mut self, sheet: &mut Sheet<'_>, out: &mut String, color: Color, even_odd: bool, shape: impl FnOnce(&mut String)) -> Result<(), Error> {
        if color.a == 0 {
            return Ok(());
        }
        out.push_str("q\n");
        self.state(sheet, out, color.a, "Normal")?;
        op(out, &[color.r, color.g, color.b].map(|c| f32::from(c) / 255.0), "rg");
        shape(out);
        out.push_str(if even_odd { "f*\nQ\n" } else { "f\nQ\n" });
        Ok(())
    }

    fn stroke(&mut self, sheet: &mut Sheet<'_>, out: &mut String, color: Color, stroke: &Stroke, path: &Path) -> Result<(), Error> {
        if color.a == 0 || stroke.width.is_nan() || stroke.width <= 0.0 {
            return Ok(());
        }
        out.push_str("q\n");
        self.state(sheet, out, color.a, "Normal")?;
        op(out, &[color.r, color.g, color.b].map(|c| f32::from(c) / 255.0), "RG");
        op(out, &[stroke.width], "w");
        op(
            out,
            &[match stroke.cap {
                LineCap::Butt => 0.0,
                LineCap::Round => 1.0,
                LineCap::Square => 2.0,
            }],
            "J",
        );
        op(
            out,
            &[match stroke.join {
                LineJoin::Miter => 0.0,
                LineJoin::Round => 1.0,
                LineJoin::Bevel => 2.0,
            }],
            "j",
        );
        op(out, &[stroke.miter_limit.max(1.0)], "M");
        let dashes = &stroke.dashes;
        if dashes.iter().all(|d| d.is_finite() && *d >= 0.0) && dashes.iter().any(|d| *d > 0.0) {
            out.push('[');
            for &d in dashes.iter().take(64) {
                num(out, d);
                out.push(' ');
            }
            out.push_str("] ");
            op(out, &[stroke.dash_offset], "d");
        }
        write_path(out, path);
        out.push_str("S\nQ\n");
        Ok(())
    }

    /// Bordes de un color y continuos; `false` si hay que sacarlos como imagen.
    fn border(&mut self, sheet: &mut Sheet<'_>, out: &mut String, rect: Rect, radii: &Radii, sides: &[BorderSide; 4]) -> Result<bool, Error> {
        let widths = sides.map(|s| if matches!(s.style, BorderStyle::None | BorderStyle::Hidden) { 0.0 } else { s.width.max(0.0) });
        let shown: Vec<&BorderSide> = sides.iter().zip(widths).filter(|(s, w)| *w > 0.0 && s.color.a > 0).map(|(s, _)| s).collect();
        let Some(first) = shown.first() else { return Ok(true) };
        if shown.iter().any(|s| s.style != BorderStyle::Solid) {
            return Ok(false);
        }
        let painted = sides.iter().zip(widths).filter(|(_, w)| *w > 0.0);
        if painted.clone().all(|(s, _)| s.color == first.color) {
            let inner = Rect::new(rect.x + widths[3], rect.y + widths[0], (rect.w - widths[1] - widths[3]).max(0.0), (rect.h - widths[0] - widths[2]).max(0.0));
            let outer_radii = radii.normalized(&rect);
            self.fill(sheet, out, first.color, true, |out| {
                rounded(out, rect, &outer_radii);
                if inner.w > 0.0 && inner.h > 0.0 {
                    rounded(out, inner, &outer_radii.adjusted(widths));
                }
            })?;
            return Ok(true);
        }
        if !radii.is_zero() {
            return Ok(false);
        }
        for ((side, width), corners) in sides.iter().zip(widths).zip(sides_of(rect, widths)) {
            if width > 0.0 {
                self.fill(sheet, out, side.color, false, |out| {
                    for (i, p) in corners.iter().enumerate() {
                        op(out, &[p.0, p.1], if i == 0 { "m" } else { "l" });
                    }
                    out.push_str("h\n");
                })?;
            }
        }
        Ok(true)
    }

    fn image(&mut self, sheet: &mut Sheet<'_>, out: &mut String, id: ImageId, dest: Rect, src: Rect, quality: ImageQuality) -> Result<(), Error> {
        let Some(image) = sheet.list.images.get(id.0 as usize) else { return Ok(()) };
        if !(src.w > 0.0 && src.h > 0.0 && dest.w > 0.0 && dest.h > 0.0) {
            return Ok(());
        }
        let object = self.images.add(&mut self.pdf, image, quality != ImageQuality::Pixelated)?;
        sheet.resources.xobjects.insert(object);
        let (sx, sy) = (dest.w / src.w, dest.h / src.h);
        let (width, height) = (image.width as f32 * sx, image.height as f32 * sy);
        let (x, y) = (dest.x - src.x * sx, dest.y - src.y * sy);
        out.push_str("q\n");
        if src != Rect::new(0.0, 0.0, image.width as f32, image.height as f32) {
            rectangle(out, dest);
            out.push_str("W n\n");
        }
        op(out, &[width, 0.0, 0.0, -height, x, y + height], "cm");
        let _ = writeln!(out, "/X{object} Do\nQ");
        Ok(())
    }

    /// Escribe en `out` las ordenes de `from` a `to` (sin incluirla).
    pub fn walk(&mut self, sheet: &mut Sheet<'_>, from: usize, to: usize, state: State, out: &mut String) -> Result<(), Error> {
        let list = sheet.list;
        let mut i = from;
        while i < to {
            let Some(item) = list.items.get(i) else { break };
            sheet.orders = sheet.orders.wrapping_add(1);
            if sheet.orders.is_multiple_of(ORDERS_PER_STOP) && (sheet.stop)() {
                return Err(Error::Cancelled);
            }
            let end = if opens(item) { sheet.matching[i] } else { i };
            if sheet.mode[i] == Mode::Below {
                self.below(sheet, i, end, state, out)?;
                i = end + 1;
                continue;
            }
            match item {
                Item::Rect { rect, paint: Paint::Solid(c) } => self.fill(sheet, out, *c, false, |out| rectangle(out, *rect))?,
                Item::RoundedRect { rect, radii, paint: Paint::Solid(c) } => self.fill(sheet, out, *c, false, |out| rounded(out, *rect, radii))?,
                Item::FillPath { path, rule, paint: Paint::Solid(c) } if !path.verbs.is_empty() => {
                    self.fill(sheet, out, *c, *rule == FillRule::EvenOdd, |out| write_path(out, path))?;
                }
                Item::StrokePath { path, stroke, paint: Paint::Solid(c) } if !path.verbs.is_empty() => self.stroke(sheet, out, *c, stroke, path)?,
                Item::Rect { rect, paint: Paint::Gradient(g) } => {
                    if !self.gradient(sheet, out, g, false, |out| rectangle(out, *rect))? {
                        self.raster(sheet, i, i, state, out)?;
                    }
                }
                Item::RoundedRect { rect, radii, paint: Paint::Gradient(g) } => {
                    if !self.gradient(sheet, out, g, false, |out| rounded(out, *rect, radii))? {
                        self.raster(sheet, i, i, state, out)?;
                    }
                }
                Item::FillPath { path, rule, paint: Paint::Gradient(g) } if !path.verbs.is_empty() => {
                    if !self.gradient(sheet, out, g, *rule == FillRule::EvenOdd, |out| write_path(out, path))? {
                        self.raster(sheet, i, i, state, out)?;
                    }
                }
                Item::FillPath { .. } | Item::StrokePath { .. } | Item::BoxShadow { .. } | Item::Pattern { .. } => {
                    self.raster(sheet, i, i, state, out)?;
                }
                Item::Border { rect, radii, sides } => {
                    if !self.border(sheet, out, *rect, radii, sides)? {
                        self.raster(sheet, i, i, state, out)?;
                    }
                }
                Item::Image { image, dest, src, quality } => self.image(sheet, out, *image, *dest, *src, *quality)?,
                Item::Glyphs { font, size, color, bold, italic, glyphs } => {
                    if let Some(font) = list.fonts.get(font.0 as usize)
                        && color.a > 0
                        && *size > 0.0
                        && size.is_finite()
                    {
                        out.push_str("q\n");
                        self.state(sheet, out, color.a, "Normal")?;
                        let run = Run { font, size: *size, color: *color, bold: *bold, italic: *italic, glyphs };
                        self.fonts.show(&mut self.pdf, &mut sheet.resources, out, &run)?;
                        out.push_str("Q\n");
                    }
                }
                _ if opens(item) => self.group(sheet, i, state, out)?,
                // Los cierres los consume quien abrio; lo de debajo, su capa.
                _ => {}
            }
            i = end + 1;
        }
        Ok(())
    }

    /// La orden que abre en `i`, con todo lo de dentro.
    fn group(&mut self, sheet: &mut Sheet<'_>, i: usize, state: State, out: &mut String) -> Result<(), Error> {
        let list = sheet.list;
        let end = sheet.matching[i];
        if state.depth >= MAX_DEPTH || sheet.mode[i] == Mode::Raster {
            return self.raster(sheet, i, end, state, out);
        }
        let inner = State { depth: state.depth + 1, ..state };
        let clipped = |shape: Rect| State { clip: state.clip.intersect(&state.ctm.map_rect(&shape)), ..inner };
        match &list.items[i] {
            Item::PushTransform(t) => {
                // Una matriz sin vuelta o que no es de numeros no deja ver nada.
                if t.is_finite() && t.invert().is_some() {
                    out.push_str("q\n");
                    matrix(out, t);
                    self.walk(sheet, i + 1, end, State { ctm: state.ctm.pre(t), ..inner }, out)?;
                    out.push_str("Q\n");
                }
            }
            Item::PushClipRect(r) => {
                out.push_str("q\n");
                rectangle(out, *r);
                out.push_str("W n\n");
                self.walk(sheet, i + 1, end, clipped(*r), out)?;
                out.push_str("Q\n");
            }
            Item::PushClipRoundedRect(r, radii) => {
                out.push_str("q\n");
                rounded(out, *r, radii);
                out.push_str("W n\n");
                self.walk(sheet, i + 1, end, clipped(*r), out)?;
                out.push_str("Q\n");
            }
            Item::PushClipPath(path, rule) => {
                // Un trazado vacio no deja ver nada.
                if !path.verbs.is_empty() {
                    out.push_str("q\n");
                    write_path(out, path);
                    out.push_str(if *rule == FillRule::EvenOdd { "W* n\n" } else { "W n\n" });
                    self.walk(sheet, i + 1, end, clipped(path.bounds()), out)?;
                    out.push_str("Q\n");
                }
            }
            Item::PushLayer { opacity, blend, filters } => {
                let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
                match pdf_blend(*blend) {
                    _ if !filters.is_empty() => self.raster(sheet, i, end, state, out)?,
                    Some("Normal") if alpha == 255 => self.walk(sheet, i + 1, end, inner, out)?,
                    Some(_) if alpha == 0 => {}
                    Some(mode) => self.transparent(sheet, i, inner, alpha, mode, out)?,
                    None => self.raster(sheet, i, end, state, out)?,
                }
            }
            _ => self.raster(sheet, i, end, state, out)?,
        }
        Ok(())
    }

    /// Una capa con opacidad o mezcla: un grupo de transparencia.
    fn transparent(&mut self, sheet: &mut Sheet<'_>, i: usize, inner: State, alpha: u8, mode: &'static str, out: &mut String) -> Result<(), Error> {
        // La caja del grupo, en las coordenadas de dentro; si la matriz no tiene vuelta, no se ve.
        let Some(back) = inner.ctm.invert() else { return Ok(()) };
        let bbox = back.map_rect(&inner.clip);
        if inner.clip.is_empty() || !bbox.is_finite() {
            return Ok(());
        }
        let mut content = String::new();
        self.walk(sheet, i + 1, sheet.matching[i], inner, &mut content)?;
        let id = self.pdf.id();
        let mut entries = String::from("/Type /XObject /Subtype /Form /BBox [");
        for v in [bbox.x, bbox.y, bbox.right(), bbox.bottom()] {
            num(&mut entries, v);
            entries.push(' ');
        }
        let _ = write!(entries, "] /Group << /S /Transparency >> /Resources {} 0 R", sheet.dictionary);
        self.pdf.stream(id, &entries, content.as_bytes())?;
        sheet.resources.xobjects.insert(id);
        out.push_str("q\n");
        self.state(sheet, out, alpha, mode)?;
        let _ = writeln!(out, "/X{id} Do\nQ");
        Ok(())
    }
}
