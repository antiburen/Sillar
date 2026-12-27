//! Lo que PDF no sabe decir, como imagen: se pinta con el rasterizador de pantalla a dos pixeles
//! por px CSS, sola sobre transparente cuando no depende de lo de debajo.

use crate::Error;
use crate::content::{Document, Sheet, State, closes, matrix, opens, rounded};
use crate::object::op;
use sillar_gfx::{Color, DisplayList, Filter, Image, Item, Rect, Transform};
use std::fmt::Write as _;
use std::io::Write;

/// Pixeles de una imagen, como mucho; una zona mayor sale con menos detalle.
const MAX_PIXELS: f32 = 16.0 * 1024.0 * 1024.0;
/// Zonas como imagen en un documento, como mucho.
const MAX_RASTERS: usize = 20_000;

/// Cuanto mas alla de lo que pintan llegan los filtros.
fn reach(item: &Item) -> f32 {
    let of = |f: &Filter| match f {
        Filter::Blur(s) => 3.0 * s,
        Filter::DropShadow { offset, blur, .. } => offset.x.abs().max(offset.y.abs()) + 3.0 * blur,
        _ => 0.0,
    };
    match item {
        Item::PushLayer { filters, .. } | Item::Backdrop { filters, .. } => filters.iter().map(of).sum(),
        Item::PushFilter(graph) => graph.reach() as f32,
        _ => 0.0,
    }
}

/// La caja, en coordenadas de la lista, de lo que pintan `items` bajo `ctm`.
fn bounds(items: &[Item], ctm: Transform) -> Option<Rect> {
    let mut stack = vec![ctm];
    let mut union: Option<Rect> = None;
    let mut far = 0.0f32;
    for item in items {
        let top = stack.last().copied().unwrap_or(ctm);
        far += reach(item).max(0.0) * top.mean_scale();
        if let Some(b) = item.bounds() {
            let b = top.map_rect(&b);
            if b.is_finite() && !b.is_empty() {
                union = Some(union.map_or(b, |u| u.union(&b)));
            }
        }
        if opens(item) {
            stack.push(match item {
                Item::PushTransform(t) => top.pre(t),
                _ => top,
            });
        } else if closes(item) && stack.len() > 1 {
            stack.pop();
        }
    }
    let far = if far.is_finite() { far.min(4096.0) } else { 0.0 };
    union.map(|u| u.inflate(far + 1.0, far + 1.0))
}

/// Los cierres que faltan para que `items` quede equilibrada.
fn close(items: &[Item]) -> Vec<Item> {
    let mut open = Vec::new();
    for item in items {
        if opens(item) {
            open.push(match item {
                Item::PushTransform(_) => Item::PopTransform,
                Item::PushLayer { .. } | Item::PushFilter(_) => Item::PopLayer,
                _ => Item::PopClip,
            });
        } else if closes(item) {
            open.pop();
        }
    }
    open.reverse();
    open
}

impl<W: Write> Document<W> {
    /// Las ordenes de `from` a `to`, incluidas, como imagen.
    pub(crate) fn raster(&mut self, sheet: &mut Sheet<'_>, from: usize, to: usize, state: State, out: &mut String) -> Result<(), Error> {
        let items = &sheet.list.items[from..sheet.list.items.len().min(to + 1)];
        let Some(area) = bounds(items, state.ctm) else { return Ok(()) };
        let mut own = vec![Item::PushTransform(state.ctm)];
        own.extend_from_slice(items);
        own.extend(close(items));
        own.push(Item::PopTransform);
        self.picture(sheet, own, Color::default(), area.intersect(&state.clip), state, out)
    }

    /// Las ordenes de `from` a `to` se combinan con lo de debajo: imagen opaca de todo hasta `to`.
    pub(crate) fn below(&mut self, sheet: &mut Sheet<'_>, from: usize, to: usize, state: State, out: &mut String) -> Result<(), Error> {
        let list = sheet.list;
        let end = list.items.len().min(to + 1);
        let Some(area) = bounds(&list.items[from..end], state.ctm) else { return Ok(()) };
        let Some(left) = sheet.below.checked_sub(1) else { return Ok(()) };
        sheet.below = left;
        let mut own = list.items[..end].to_vec();
        own.extend(close(&list.items[..end]));
        out.push_str("q\n");
        // Lo filtrado del fondo respeta las esquinas redondas de su caja.
        if let Item::Backdrop { rect, radii, .. } = &list.items[from] {
            rounded(out, *rect, radii);
            out.push_str("W n\n");
        }
        self.picture(sheet, own, list.background, area.intersect(&state.clip), state, out)?;
        out.push_str("Q\n");
        Ok(())
    }

    /// Pinta `items` y coloca la zona `area` del resultado.
    fn picture(&mut self, sheet: &mut Sheet<'_>, items: Vec<Item>, background: Color, area: Rect, state: State, out: &mut String) -> Result<(), Error> {
        if (sheet.stop)() {
            return Err(Error::Cancelled);
        }
        let Some(back) = state.ctm.invert() else { return Ok(()) };
        if area.is_empty() || !area.is_finite() {
            return Ok(());
        }
        // Dos pixeles por px CSS.
        let mut density = 2.0 / self.scale.max(0.01);
        let wanted = area.w * area.h * density * density;
        if wanted > MAX_PIXELS {
            density *= (MAX_PIXELS / wanted).sqrt();
        }
        let (x, y) = ((area.x * density).floor(), (area.y * density).floor());
        let width = ((area.right() * density).ceil() - x).clamp(1.0, 32768.0) as u32;
        let height = ((area.bottom() * density).ceil() - y).clamp(1.0, 32768.0) as u32;
        let bytes = width as usize * height as usize * 4;
        self.rasterized += 1;
        if self.rasterized > MAX_RASTERS || bytes as u64 > self.images.max.saturating_sub(self.images.used) {
            return Err(Error::TooLarge);
        }
        let mut list =
            DisplayList { items: Vec::with_capacity(items.len() + 2), fonts: sheet.list.fonts.clone(), images: sheet.list.images.clone(), background };
        list.items.push(Item::PushTransform(Transform::new(density, 0.0, 0.0, density, -x, -y)));
        list.items.extend(items);
        list.items.push(Item::PopTransform);
        let mut pixels = vec![0u8; bytes];
        self.renderer.render(&list, &mut pixels, width, height, width as usize * 4, &[]);
        if pixels.as_chunks::<4>().0.iter().all(|p| p[3] == 0) {
            return Ok(());
        }
        let Some(image) = Image::new(width, height, pixels) else { return Ok(()) };
        let object = self.images.add(&mut self.pdf, &image, true)?;
        sheet.resources.xobjects.insert(object);
        let (w, h) = (width as f32 / density, height as f32 / density);
        out.push_str("q\n");
        matrix(out, &back);
        op(out, &[w, 0.0, 0.0, -h, x / density, y / density + h], "cm");
        let _ = writeln!(out, "/X{object} Do\nQ");
        Ok(())
    }
}
