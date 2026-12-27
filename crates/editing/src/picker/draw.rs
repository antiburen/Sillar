//! Con que se pinta un desplegable: cajas y textos en px CSS y sus colores, los de una lista, o
//! los del selector en claro u oscuro. sillar-engine los pasa a la pantalla.

use super::Shown;
use sillar_css::values::{FontFamily, GenericFamily, Length, List};
use sillar_css::{ComputedStyle, PropertyValue};
use sillar_layout::Rect;

pub type Rgb = (u8, u8, u8);

/// El aspecto de lo desplegado.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    List,
    /// La lista de un campo con `color-scheme` oscuro.
    DarkList,
    Light,
    Dark,
}

impl Look {
    /// Radio de las esquinas de su caja.
    pub fn radius(self) -> f32 {
        if matches!(self, Look::List | Look::DarkList) { 0.0 } else { 4.0 }
    }

    /// Papel, tinta, apagado, borde, bajo el raton, elegido y su tinta.
    pub(super) fn colors(self) -> [Rgb; 7] {
        match self {
            Look::List => [(255, 255, 255), (0, 0, 0), (118, 118, 118), (118, 118, 118), (255, 255, 255), (25, 103, 210), (255, 255, 255)],
            Look::DarkList => [(59, 59, 59), (255, 255, 255), (170, 170, 170), (133, 133, 133), (59, 59, 59), (153, 200, 255), (0, 0, 0)],
            Look::Light => [(255, 255, 255), (32, 33, 36), (128, 134, 139), (190, 190, 190), (232, 240, 254), (25, 103, 210), (255, 255, 255)],
            Look::Dark => [(41, 42, 45), (232, 234, 237), (128, 134, 139), (95, 99, 104), (60, 64, 67), (138, 180, 248), (32, 33, 36)],
        }
    }
}

/// Algo que pintar.
pub enum Op {
    /// Caja rellena, con el radio de sus esquinas.
    Fill(Rect, f32, Rgb),
    /// Borde de una caja: radio y grosor.
    Line(Rect, f32, f32, Rgb),
    /// Texto desde `x`, con la linea base en `y`.
    Text(f32, f32, String, Rgb),
    /// Gradiente de izquierda a derecha, o de arriba abajo: paradas con su color y su alfa.
    Shade(Rect, Vec<(f32, Rgb, u8)>, bool),
}

/// La letra del selector. No es la de la pagina: con una suya podria enseñar otras cifras.
pub fn font() -> ComputedStyle {
    let mut st = (*ComputedStyle::initial()).clone();
    st.set(PropertyValue::font_family(List::one(FontFamily::Generic(GenericFamily::SansSerif))));
    st.set(PropertyValue::font_size(Length(13.0)));
    st
}

/// Lo que se pinta de `shown`, en orden. `hover` es lo que esta bajo el raton; `lh` y `base`,
/// el alto de linea y la linea base de la letra, y `measure`, el ancho de un texto.
pub fn draw(shown: &Shown, look: Look, hover: Option<usize>, (lh, base): (f32, f32), measure: &dyn Fn(&str) -> f32) -> Vec<Op> {
    let [paper, ink, muted, edge, over, accent, on_accent] = look.colors();
    let mut ops = vec![Op::Fill(shown.rect, look.radius(), paper), Op::Line(shown.rect, look.radius(), 1.0, edge)];
    for (i, item) in shown.items.iter().enumerate() {
        // Una fila de lista se llena entera; una casilla, redondeada y con margen.
        let r = item.rect;
        let (at, radius) = match item.left {
            Some(_) => (r, 0.0),
            None => (Rect::new(r.x + 1.0, r.y + 1.0, r.w - 2.0, r.h - 2.0), 3.0),
        };
        if item.selected {
            ops.push(Op::Fill(at, radius, accent));
        } else if hover == Some(i) && item.act.is_some() {
            ops.push(Op::Fill(at, radius, over));
        }
        if item.today && !item.selected {
            ops.push(Op::Line(at, radius, 1.0, accent));
        }
        let (color, dim) = match (item.selected, item.muted) {
            (true, _) => (on_accent, on_accent),
            (false, true) => (muted, muted),
            (false, false) => (ink, muted),
        };
        let baseline = r.y + ((r.h - lh) / 2.0).floor() + base;
        let x = r.x + item.left.unwrap_or_else(|| ((r.w - measure(&item.text)) / 2.0).floor());
        ops.push(Op::Text(x, baseline, item.text.clone(), color));
        if !item.detail.is_empty() {
            let x = r.right() - 4.0 - measure(&item.detail);
            ops.push(Op::Text(x, baseline, item.detail.clone(), dim));
        }
    }
    // El anillo del teclado, del color del texto: se ve tambien sobre la casilla elegida.
    if let Some(f) = shown.focus {
        ops.push(Op::Line(Rect::new(f.x - 1.0, f.y - 1.0, f.w + 2.0, f.h + 2.0), 4.0, 2.0, ink));
    }
    ops
}
