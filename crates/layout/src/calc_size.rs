//! `calc-size()` (css-sizing-4): la caja se mide como diria su base y el resultado pasa por la
//! cuenta.

use crate::engine::Engine;
use crate::fragment::{Constraint, Frag};
use sillar_css::values::*;

impl Engine<'_> {
    /// La caja de borde que sale de pasar por `c` la de borde `border` que mide su base; `base`
    /// es la referencia de los porcentajes.
    pub(crate) fn calc_sized(&self, b: u32, c: &CalcSize, border: f32, extra: f32, base: f32) -> f32 {
        let st = self.t.b(b).style();
        let size = if st.layout.box_sizing == BoxSizing::BorderBox { border } else { (border - extra).max(0.0) };
        self.to_border_box(st, c.apply(size, base).max(0.0), extra)
    }

    /// El minimo que pide `s` si es `calc-size(auto, ..)`, donde `auto` es el minimo automatico
    /// en caja de borde; si no lo es, ese mismo.
    pub(crate) fn calc_min(&self, b: u32, s: &Size, auto: f32, extra: f32, base: f32) -> f32 {
        match s {
            Size::Calc(c) if c.keyword() == Some(Size::Auto) => self.calc_sized(b, c, auto, extra, base),
            _ => auto,
        }
    }

    /// El alto `h` de un bloque acotado por un `min-height` o `max-height` que mida lo que su
    /// contenido (`natural`): una palabra clave de contenido (CSS Sizing 3, 3.2: en el eje de
    /// bloque equivalen al tamano de `auto`) o un `calc-size()` sobre una palabra clave.
    pub(crate) fn calc_height_limits(&self, b: u32, cs: &Constraint, h: f32, natural: f32) -> f32 {
        let l = &self.t.b(b).style().layout;
        let mut h = h;
        for (limit, max) in [(&l.max_height, true), (&l.min_height, false)] {
            let v = match limit {
                s if is_content_size(s) => natural,
                // El minimo sobre `auto` no es el del contenido: lo aplica `clamp_height`.
                // Sobre `stretch` con alto definido tambien lo aplica `height_value`.
                Size::Calc(c) if c.keyword().is_some_and(|k| (max || k != Size::Auto) && (k != Size::Stretch || cs.cb_h.is_none())) => {
                    self.calc_sized(b, c, natural, self.edges(b, cs.cb_w).ver(), cs.cb_h.unwrap_or(0.0))
                }
                _ => continue,
            };
            h = if max { h.min(v) } else { h.max(v) };
            // Un `min-height` en unidades manda sobre el maximo.
            if max && let Some(least) = self.height_value(b, &l.min_height, cs.cb_w, cs.cb_h) {
                h = h.max(least);
            }
        }
        h
    }

    /// La contribucion `(mn, mx)` acotada por un `min-width` o `max-width` que sea `calc-size()`.
    pub(crate) fn calc_width_limits(&mut self, b: u32, (mut mn, mut mx): (f32, f32)) -> (f32, f32) {
        let st = self.st(b);
        for (limit, max) in [(&st.layout.max_width, true), (&st.layout.min_width, false)] {
            let Size::Calc(c) = limit else { continue };
            let (a, z) = if c.keyword() == Some(Size::Auto) {
                if max {
                    continue;
                }
                let v = self.calc_sized(b, c, 0.0, self.edges(b, 0.0).hor(), 0.0);
                (v, v)
            } else if c.keyword().is_none() && c.resolve(None).is_none() {
                // Un porcentaje sin referencia no acota.
                continue;
            } else {
                self.calc_contribution(b, c)
            };
            (mn, mx) = if max { (mn.min(a), mx.min(z)) } else { (mn.max(a), mx.max(z)) };
        }
        (mn, mx)
    }

    /// El ancho `w`, ya medido como `auto`, por la cuenta de `width` si es `calc-size(auto, ..)`.
    pub(crate) fn calc_auto_width(&self, b: u32, w: f32, cb_w: f32) -> f32 {
        match &self.t.b(b).style().layout.width {
            Size::Calc(c) if c.keyword() == Some(Size::Auto) => self.calc_sized(b, c, w, self.edges(b, cb_w).hor(), cb_w),
            _ => w,
        }
    }

    /// El alto `natural` que pide el contenido de un bloque, por la cuenta de `height` si es
    /// `calc-size()` sobre una palabra clave (en el eje de bloque todas miden lo que `auto`).
    pub(crate) fn calc_auto_height(&self, b: u32, cs: &Constraint, natural: f32) -> f32 {
        match &self.t.b(b).style().layout.height {
            Size::Calc(c) if c.keyword().is_some() => self.calc_sized(b, c, natural, self.edges(b, cs.cb_w).ver(), cs.cb_h.unwrap_or(0.0)),
            _ => natural,
        }
    }

    /// Lo mismo en un contenedor flexible o de rejilla: con lo que mide el contenido ya se puede
    /// calcular, y se coloca otra vez con ese alto.
    pub(crate) fn calc_height(&mut self, b: u32, cs: &Constraint, natural: Frag) -> Frag {
        let wanted = self.calc_auto_height(b, cs, natural.h);
        let h = self.clamp_height(b, wanted, cs.cb_w, cs.cb_h);
        if (h - natural.h).abs() < 0.01 {
            return natural;
        }
        // Lo de dentro lo sigue viendo indefinido, como con `auto`.
        self.lay_kind(b, &Constraint { h: Some(h), soft: true, ..*cs })
    }

    /// Lo que aporta a su contenedor una caja con ancho `calc-size()`, sin referencia.
    pub(crate) fn calc_contribution(&mut self, b: u32, c: &CalcSize) -> (f32, f32) {
        let extra = self.edges(b, 0.0).hor();
        if let Some(v) = c.resolve(None) {
            let w = self.to_border_box(self.t.b(b).style(), v, extra);
            return (w, w);
        }
        let (mn, mx) = self.min_max(b);
        let (mn, mx) = match c.keyword() {
            Some(Size::MinContent) => (mn, mn),
            Some(Size::MaxContent) => (mx, mx),
            Some(_) => (mn, mx),
            None => return (mn, mx),
        };
        (self.calc_sized(b, c, mn, extra, 0.0), self.calc_sized(b, c, mx, extra, 0.0))
    }
}

/// `auto`, o `calc-size()` sobre `auto`: se estira donde `auto` lo haria.
pub(crate) fn is_auto(s: &Size) -> bool {
    match s {
        Size::Auto => true,
        Size::Calc(c) => c.keyword() == Some(Size::Auto),
        _ => false,
    }
}

/// El tamano de una palabra clave de contenido.
pub(crate) fn is_content_size(s: &Size) -> bool {
    matches!(s, Size::MinContent | Size::MaxContent | Size::FitContent)
}
