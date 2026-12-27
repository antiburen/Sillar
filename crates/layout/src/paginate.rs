//! Donde se corta en hojas lo ya colocado para el papel. El documento se coloca una vez, al ancho
//! de la hoja, y se corta a lo alto: no se vuelve a colocar nada, y cada hoja pinta su trozo.
//!
//! Se respetan `break-before`, `break-after`, `break-inside`, `orphans` y `widows`; una linea, una
//! imagen, una fila de tabla o una caja con desplazamiento solo se parten si no caben en una hoja.
//! Lo que continua en la hoja siguiente no repite bordes, rellenos ni cabeceras de tabla.

use crate::Layout;
use crate::classify::is_scroller;
use crate::engine::{contained, margins};
use crate::fragment::frag_flag;
use crate::tree::{Kind, flag};
use sillar_css::values::{BreakBetween, BreakInside, Size};

/// Hasta donde se baja buscando sitios donde cortar; mas abajo, la caja va entera.
const MAX_DEPTH: usize = 400;

/// El trozo del documento que va en una hoja, en px CSS desde arriba.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PageSlice {
    pub top: f32,
    pub bottom: f32,
}

#[derive(Default)]
struct Cuts {
    /// Tramos que no se parten si caben en una hoja.
    keep: Vec<(f32, f32)>,
    /// Saltos de hoja obligados.
    forced: Vec<f32>,
    /// Margenes sobre una caja: un corte que cae dentro salta hasta ella.
    margins: Vec<(f32, f32)>,
    /// Hasta donde llega el contenido.
    end: f32,
    /// Un salto tras una caja que aun no tiene nada detras: si lo hay, saca otra hoja aunque
    /// no ocupe.
    pending: Option<f32>,
}

fn forces(b: BreakBetween) -> bool {
    use BreakBetween::{All, Left, Page, Recto, Right, Verso};
    matches!(b, Page | Left | Right | Recto | Verso | All)
}

fn avoids(b: BreakBetween) -> bool {
    matches!(b, BreakBetween::Avoid | BreakBetween::AvoidPage)
}

impl Layout {
    /// Las hojas de lo colocado, con `height(n)` px utiles la hoja `n` (desde 0). Lo fijo al
    /// viewport no cuenta: va en todas. `None` si salen mas de `max`.
    pub fn paginate(&self, max: usize, height: impl Fn(usize) -> f32) -> Option<Vec<PageSlice>> {
        let mut c = Cuts::default();
        self.cuts(self.root, 0.0, 0, &mut c);
        c.keep.sort_by(|a, b| a.0.total_cmp(&b.0));
        c.margins.sort_by(|a, b| a.0.total_cmp(&b.0));
        c.forced.sort_by(f32::total_cmp);
        slices(&c, max, height)
    }

    /// Apunta en `c` lo que dice de los cortes el fragmento `id`, colocado a la altura `y`.
    fn cuts(&self, id: u32, y: f32, depth: usize, c: &mut Cuts) {
        let f = self.store.get(id);
        if let Some(l) = &f.lines {
            // `orphans` y `widows`: las primeras y las ultimas lineas van juntas.
            let st = &self.tree.paint_style(f.bx).inherited;
            let (head, tail) = (st.orphans.0.max(1) as usize, st.widows.0.max(1) as usize);
            let n = l.lines.len();
            let mut i = 0;
            while i < n {
                let mut end = if i == 0 { head } else { i + 1 };
                if end + tail > n {
                    end = n;
                }
                let bottom = y + l.lines[end.min(n) - 1].rect.bottom();
                c.keep.push((y + l.lines[i].rect.y, bottom));
                c.end = c.end.max(bottom);
                i = end;
            }
        }
        let width = (f.w - f.border.l - f.border.r - f.padding.l - f.padding.r).max(0.0);
        // La anterior en el flujo: desde donde va con la siguiente si no se separan, donde
        // acaba y si lo pide.
        let mut before: Option<(f32, f32, bool)> = None;
        for k in &f.kids {
            let child = self.store.get(k.frag);
            let x = self.tree.b(child.bx);
            // Lo que va en linea ya esta en las lineas.
            if child.flags & frag_flag::FIXED != 0 || x.is(flag::MARKER_OUT | flag::INLINE_LEVEL) {
                continue;
            }
            let (top, bottom) = (y + k.y, y + k.y + child.h);
            let st = self.tree.paint_style(child.bx);
            let empty = child.kids.is_empty() && child.lines.is_none();
            // El margen de lo ultimo se queda dentro de `html` o `body` y no saca una hoja: de
            // ellos solo cuenta el alto propio.
            if depth > 1 || empty || child.border.b + child.padding.b > 0.0 || st.layout.height != Size::Auto {
                c.end = c.end.max(bottom);
            }
            let margin = margins(st, width).t.unwrap_or(0.0).max(0.0);
            let flows = !x.is(flag::OOF | flag::FLOAT);
            if flows {
                // Solo lo que fluye: en el margen de lo sacado del flujo puede haber contenido.
                if margin > 0.0 {
                    c.margins.push((top - margin, top));
                }
                if let Some(at) = c.pending.take() {
                    c.end = c.end.max(at + 1.0);
                }
                if forces(st.misc.break_before) {
                    // Tras un salto obligado el margen se conserva, como en Chrome.
                    let at = (top - margin).max(before.map_or(0.0, |b| b.1));
                    c.forced.push(at);
                    c.end = c.end.max(if before.is_some() { at + 1.0 } else { at });
                }
                if let Some((from, _, avoid)) = before
                    && (avoid || avoids(st.misc.break_before))
                {
                    c.keep.push((from, top + 1.0));
                }
                // De una caja vacia va entera; de otra, lo que acaba en su final.
                before = Some((if empty { top } else { bottom - 1.0 }, bottom, avoids(st.misc.break_after)));
            }
            let whole = matches!(st.misc.break_inside, BreakInside::Avoid | BreakInside::AvoidPage)
                || matches!(x.kind, Kind::Replaced | Kind::Row)
                || contained(st).1
                || x.is(flag::CELL)
                || is_scroller(st);
            if whole {
                c.keep.push((top, bottom));
            } else {
                // El borde y el relleno van con lo primero y lo ultimo de dentro.
                let (head, tail) = (child.border.t + child.padding.t, child.border.b + child.padding.b);
                if head > 0.0 {
                    c.keep.push((top, top + head + 1.0));
                }
                if tail > 0.0 {
                    c.keep.push((bottom - tail - 1.0, bottom));
                }
            }
            if depth < MAX_DEPTH {
                self.cuts(k.frag, top, depth + 1, c);
            }
            if flows && forces(st.misc.break_after) {
                c.forced.push(bottom);
                c.pending = Some(bottom);
            }
        }
    }
}

/// Reparte en hojas. Las listas de `c` van ordenadas por donde empiezan.
fn slices(c: &Cuts, max: usize, height: impl Fn(usize) -> f32) -> Option<Vec<PageSlice>> {
    let mut pages = Vec::new();
    let mut start = 0.0f32;
    loop {
        if pages.len() >= max {
            return None;
        }
        let full = start + height(pages.len()).max(1.0);
        let mut end = full;
        let forced = c.forced.get(c.forced.partition_point(|&f| f <= start + 0.5));
        let next = match forced.filter(|&&f| f <= full + 0.5 && f < c.end - 0.5) {
            Some(&f) => {
                end = f;
                f
            }
            None if full < c.end - 0.5 => {
                // Se sube el corte hasta que no parta nada de lo que empezo en esta hoja. De atras
                // adelante basta una pasada: lo ya visto empieza debajo de cada corte nuevo.
                let top = c.keep.partition_point(|k| k.0 <= start + 0.5);
                let before = top + c.keep[top..].partition_point(|k| k.0 < full - 0.5);
                for k in c.keep[top..before].iter().rev() {
                    if k.0 < end - 0.5 && k.1 > end + 0.5 {
                        end = k.0;
                    }
                }
                // Si una cadena que se pisa llega hasta lo alto de la hoja, no hay corte limpio.
                let mut first = c.keep[..top].iter().rev().take_while(|k| k.0 >= start - 0.5);
                if end < full && first.any(|k| k.1 > end + 0.5 && k.1 - k.0 <= full - start) {
                    end = full;
                }
                let margins = &c.margins[c.margins.partition_point(|m| m.0 < start)..];
                margins.iter().take_while(|m| m.0 < end + 0.5).filter(|m| m.1 > end).fold(end, |a, m| a.max(m.1))
            }
            None => full,
        };
        pages.push(PageSlice { top: start, bottom: end.min(full) });
        if next >= c.end - 0.5 {
            return Some(pages);
        }
        start = next;
    }
}
