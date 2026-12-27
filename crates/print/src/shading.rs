//! Degradados lineales y radiales como sombreados de PDF. Los repetidos, los conicos y los que
//! tienen transparencia salen como imagen (`raster.rs`).

use crate::Error;
use crate::content::{Document, Sheet, matrix};
use crate::object::num;
use sillar_gfx::list::{GradientKind, Spread};
use sillar_gfx::{Color, Gradient};
use std::fmt::Write as _;
use std::io::Write;

/// Paradas de un degradado que se escribe como sombreado, como mucho.
const MAX_STOPS: usize = 1024;

fn color(out: &mut String, c: Color) {
    out.push('[');
    for v in [c.r, c.g, c.b] {
        num(out, f32::from(v) / 255.0);
        out.push(' ');
    }
    out.push(']');
}

/// La funcion de 0..1 a color que dan las paradas: un tramo lineal entre cada dos, seguidos.
fn function(stops: &[(f32, Color)]) -> Option<String> {
    if stops.len() > MAX_STOPS || stops.iter().any(|s| !s.0.is_finite() || s.1.a != 255) {
        return None;
    }
    let (first, last) = (stops.first()?, stops.last()?);
    let padded = std::iter::once((0.0, first.1)).chain(stops.iter().copied()).chain(std::iter::once((1.0, last.1)));
    let (mut parts, mut bounds, mut count) = (String::new(), String::new(), 0);
    let mut before: Option<(u16, Color)> = None;
    for (at, c) in padded {
        // En las diezmilesimas que escribe `num`: los limites tienen que salir crecientes.
        let at = (at.clamp(0.0, 1.0) * 10_000.0).round() as u16;
        if let Some((from, start)) = before {
            // Dos paradas en el mismo sitio son un corte: no hay tramo entre ellas.
            if at > from {
                if count > 0 {
                    num(&mut bounds, f32::from(from) / 10_000.0);
                    bounds.push(' ');
                }
                parts.push_str("<< /FunctionType 2 /Domain [0 1] /N 1 /C0 ");
                color(&mut parts, start);
                parts.push_str(" /C1 ");
                color(&mut parts, c);
                parts.push_str(" >> ");
                count += 1;
                before = Some((at, c));
            } else {
                before = Some((from, c));
            }
        } else {
            before = Some((at, c));
        }
    }
    (count > 0).then(|| format!("<< /FunctionType 3 /Domain [0 1] /Functions [{parts}] /Bounds [{bounds}] /Encode [{}] >>", "0 1 ".repeat(count)))
}

/// El diccionario del sombreado, si el degradado se puede decir asi.
fn dictionary(g: &Gradient) -> Option<String> {
    if g.spread != Spread::Pad || !g.transform.is_finite() || g.transform.invert().is_none() {
        return None;
    }
    let (kind, coords) = match g.kind {
        GradientKind::Linear { start, end } if start != end => (2, vec![start.x, start.y, end.x, end.y]),
        GradientKind::Radial { c0, r0, c1, r1 } if r0 >= 0.0 && r1 >= 0.0 && (c0 != c1 || r0 != r1) => (3, vec![c0.x, c0.y, r0, c1.x, c1.y, r1]),
        _ => return None,
    };
    if coords.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let mut out = format!("<< /ShadingType {kind} /ColorSpace /DeviceRGB /Extend [true true] /Coords [");
    for v in coords {
        num(&mut out, v);
        out.push(' ');
    }
    let _ = write!(out, "] /Function {} >>", function(&g.stops)?);
    Some(out)
}

impl<W: Write> Document<W> {
    /// Rellena con `g` lo que trace `shape`; `false` si hay que sacarlo como imagen.
    pub(crate) fn gradient(
        &mut self,
        sheet: &mut Sheet<'_>,
        out: &mut String,
        g: &Gradient,
        even_odd: bool,
        shape: impl FnOnce(&mut String),
    ) -> Result<bool, Error> {
        let Some(body) = dictionary(g) else { return Ok(false) };
        let id = match self.shadings.get(&body) {
            Some(&id) => id,
            None => {
                let id = self.pdf.id();
                self.pdf.object(id, &body)?;
                self.shadings.insert(body, id);
                id
            }
        };
        sheet.resources.shadings.insert(id);
        out.push_str("q\n");
        shape(out);
        out.push_str(if even_odd { "W* n\n" } else { "W n\n" });
        matrix(out, &g.transform);
        let _ = writeln!(out, "/S{id} sh\nQ");
        Ok(true)
    }
}
