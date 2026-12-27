//! Hojas de papel: con que se pide imprimir, que sale, y como se graba cada hoja a partir de la
//! lista de pintado de un documento colocado al ancho de la hoja.

use crate::display::Recorder;
use sillar_css::PageBox;
use sillar_gfx::{Color, DisplayList, Radii, Rect, Transform};
use sillar_layout::{Anchor, PageSlice, PaintItem, PaintKind};
use std::sync::Arc;

/// El papel.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PrintSetup {
    /// El papel y los margenes si el documento no dice otros en `@page`.
    pub paper: PageBox,
    /// Pixeles de las listas por px CSS.
    pub scale: f32,
    /// Con los «graficos de fondo»: sin ellos, ver `sillar_css::Device::economy`.
    pub backgrounds: bool,
}

/// Una hoja pintada.
#[derive(Debug, Clone)]
pub struct PrintedPage {
    /// Sobre el papel entero, en px CSS por [`PrintSetup::scale`].
    pub list: Arc<DisplayList>,
    pub paper: PageBox,
}

/// Por que no salieron las hojas.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrintError {
    Cancelled,
    /// Demasiados nodos, hojas, memoria o tiempo.
    TooLarge,
    /// No hay documento que paginar.
    Unavailable,
}

/// De que pasada de la hoja es cada orden.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pass {
    /// El fondo del lienzo: cubre cada hoja por igual.
    Canvas,
    Flow,
    /// Fijo al viewport: se repite en todas.
    Fixed,
}

/// La pasada de cada orden de `items`. Las de lo fijo son grupos enteros.
pub fn passes(items: &[PaintItem]) -> Vec<Pass> {
    let (mut open, mut inside) = (Vec::new(), 0usize);
    items
        .iter()
        .map(|i| match i.kind {
            PaintKind::PushAnchor(a) => {
                open.push(matches!(a, Anchor::Fixed));
                inside += usize::from(matches!(a, Anchor::Fixed));
                if inside > 0 { Pass::Fixed } else { Pass::Flow }
            }
            PaintKind::PopAnchor => {
                let was = if inside > 0 { Pass::Fixed } else { Pass::Flow };
                inside -= usize::from(open.pop() == Some(true));
                was
            }
            PaintKind::Canvas => Pass::Canvas,
            _ if inside > 0 => Pass::Fixed,
            _ => Pass::Flow,
        })
        .collect()
}

/// La lista de una hoja, con `scale` pixeles por px CSS: el fondo, su trozo de lo que fluye y,
/// encima, lo fijo. `paint` graba las ordenes de una pasada.
pub fn sheet(paper: PageBox, scale: f32, slice: PageSlice, mut paint: impl FnMut(Recorder, Pass) -> Recorder) -> Arc<DisplayList> {
    let px = |v: f32| (v * scale).round();
    let whole = Rect::new(0.0, 0.0, px(paper.width), px(paper.height));
    let (width, height) = paper.content();
    let area = Rect::new(0.0, 0.0, px(width), px(height));
    let shift = |x: f32, y: f32| Transform::new(1.0, 0.0, 0.0, 1.0, x, y);
    let mut rec = Recorder::new(whole, whole, Color::WHITE);
    rec.push_transform(shift(px(paper.margin[3]), px(paper.margin[0])));
    rec.push_clip(area, Radii::default());
    rec = paint(rec, Pass::Canvas);
    rec.pop();
    rec.push_clip(Rect::new(0.0, 0.0, px(width), px(slice.bottom - slice.top)), Radii::default());
    rec.push_transform(shift(0.0, -px(slice.top)));
    rec = paint(rec, Pass::Flow);
    rec.pop();
    rec.pop();
    rec.push_clip(area, Radii::default());
    rec = paint(rec, Pass::Fixed);
    rec.pop();
    rec.pop();
    rec.finish().list
}
