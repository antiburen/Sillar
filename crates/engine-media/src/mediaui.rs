//! Disposicion y dibujo de los controles nativos de `<audio>` y `<video>` (atributo
//! `controls`). El raton y el teclado son del motor.

use crate::Canvas;
use crate::media::{Media, playable};
use sillar_css::ComputedStyle;
use sillar_dom::{Document, NodeId};
use sillar_gfx::{Color, FillRule, Path, Point, Radii};
use sillar_layout::Rect as LRect;
use sillar_strings::{CAPTIONS_OFF, CAPTIONS_UNKNOWN};

/// Alto de la barra y lado de sus botones, en px CSS.
pub const BAR: f32 = 40.0;
const SLIDER: f32 = 56.0;
const PAD: f32 = 10.0;
const TIME: f32 = 84.0;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Play,
    Track,
    Time,
    Mute,
    Volume,
    Full,
    /// La imagen del video.
    Picture,
    /// El boton de los subtitulos y una fila de su menu: cero, desactivados; luego las pistas.
    Captions,
    Choice(u8),
}

/// Fila del menu de subtitulos y su ancho.
const ROW: f32 = 28.0;
const MENU: f32 = 200.0;

/// A pantalla completa siempre; si no, lo que diga el usuario y, sin eso, el atributo.
pub fn has_controls(doc: &Document, n: NodeId, full: bool, wanted: Option<bool>) -> bool {
    full || wanted.unwrap_or_else(|| doc.attr(n, "controls").is_some())
}

/// Partes de los controles dentro de la caja `r`; las que no caben se omiten.
pub fn parts(r: LRect, m: &Media, video: bool) -> Vec<(Part, LRect)> {
    let h = BAR.min(r.h);
    let bar = LRect::new(r.x, if video { r.bottom() - h } else { r.y + (r.h - h) / 2.0 }, r.w, h);
    let mut out = Vec::new();
    let (mut left, mut right) = (bar.x + 4.0, bar.right() - 4.0);
    let button = |x: f32| LRect::new(x, bar.y, h, h);
    if right - left < h {
        return out;
    }
    out.push((Part::Play, button(left)));
    left += h;
    if video && !m.no_fullscreen && right - left >= h {
        right -= h;
        out.push((Part::Full, button(right)));
    }
    if video && !m.choices.is_empty() && right - left >= h {
        right -= h;
        out.push((Part::Captions, button(right)));
        if m.choosing {
            // Encima de la barra, lo que quepa dentro del video.
            let rows = (m.choices.len() + 1).min(((r.h - h) / ROW).max(0.0) as usize);
            let w = MENU.min(r.w - 8.0);
            let top = bar.y - rows as f32 * ROW;
            out.extend((0..rows).map(|i| (Part::Choice(i as u8), LRect::new(r.right() - 4.0 - w, top + i as f32 * ROW, w, ROW))));
        }
    }
    let sound = m.el.ready == 0 || m.el.has_audio;
    if sound && right - left >= h {
        if right - left >= h + SLIDER + TIME + 120.0 {
            right -= SLIDER + PAD;
            out.push((Part::Volume, LRect::new(right, bar.y, SLIDER, h)));
        }
        right -= h;
        out.push((Part::Mute, button(right)));
    }
    if right - left >= TIME + 40.0 {
        out.push((Part::Time, LRect::new(left, bar.y, TIME, h)));
        left += TIME;
    }
    if right - left >= 30.0 {
        out.push((Part::Track, LRect::new(left + PAD, bar.y, right - left - 2.0 * PAD, h)));
    }
    out
}

/// `m:ss` o `h:mm:ss`.
pub fn clock_text(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "--:--".into();
    }
    let s = seconds.clamp(0.0, 360_000_000.0) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn polygon(points: &[(f32, f32)]) -> Path {
    let mut p = Path::new();
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 {
            p.move_to(*x, *y)
        } else {
            p.line_to(*x, *y)
        };
    }
    p.close();
    p
}

/// Los controles de un video se ven: parado, con el raton encima hace poco o con el foco
/// (`focused`, el visible).
pub fn shown(m: &Media, focused: bool) -> bool {
    m.el.paused || m.touched.is_some() || focused || m.choosing
}

/// Dibuja los controles de `m` sobre la caja `r` del elemento.
pub fn paint(p: &mut impl Canvas, m: &Media, video: bool, st: &ComputedStyle, r: LRect, full: bool) {
    let list = parts(r, m, video);
    let s = p.scale();
    let (ink, dim) = if video { (Color::WHITE, Color::rgba(255, 255, 255, 90)) } else { (Color::rgb(32, 33, 36), Color::rgba(32, 33, 36, 60)) };
    if video {
        let h = BAR.min(r.h);
        let back = p.snap(LRect::new(r.x, r.bottom() - h, r.w, h));
        p.recorder().rect(back, Color::rgba(0, 0, 0, 150));
    } else {
        let q = p.snap(r);
        p.recorder().rounded_rect(q, Radii::uniform(q.h / 2.0), Color::rgb(241, 243, 244));
    }
    let on = playable(&m.el);
    let faded = if on { ink } else { dim };
    for (part, b) in list {
        let (cx, cy) = ((b.x + b.w / 2.0) * s, (b.y + b.h / 2.0) * s);
        let at = |x: f32, y: f32| (cx + x * s, cy + y * s);
        match part {
            Part::Play => {
                if m.el.paused {
                    p.recorder().fill_path(polygon(&[at(-5.0, -7.0), at(7.0, 0.0), at(-5.0, 7.0)]), FillRule::NonZero, faded);
                } else {
                    for x in [-5.5, 1.5] {
                        p.recorder().fill_path(polygon(&[at(x, -7.0), at(x + 4.0, -7.0), at(x + 4.0, 7.0), at(x, 7.0)]), FillRule::NonZero, faded);
                    }
                }
            }
            Part::Time => {
                let mut st = st.clone();
                st.set(sillar_css::PropertyValue::font_size(sillar_css::values::Length(12.0)));
                let text = format!("{} / {}", clock_text(m.time()), clock_text(if m.el.duration.is_nan() { 0.0 } else { m.el.duration }));
                p.label(&st, &text, b.x + 2.0, b.y + b.h / 2.0 + 4.0, ink);
            }
            Part::Track => {
                let bar = |x0: f32, x1: f32| LRect::new(x0, b.y + b.h / 2.0 - 2.0, (x1 - x0).max(0.0), 4.0);
                let d = m.el.duration;
                let place = |t: f64| b.x + b.w * if d.is_finite() && d > 0.0 { (t / d).clamp(0.0, 1.0) as f32 } else { 0.0 };
                let radii = Radii::uniform(2.0 * s);
                let whole = p.snap(bar(b.x, b.right()));
                p.recorder().rounded_rect(whole, radii, dim);
                for (from, to) in m.el.buffered.iter() {
                    let q = p.snap(bar(place(from), place(to)));
                    p.recorder().rounded_rect(q, radii, dim);
                }
                let x = place(m.time());
                let done = p.snap(bar(b.x, x));
                p.recorder().rounded_rect(done, radii, ink);
                p.recorder().fill_path(Path::ellipse(Point::new(x * s, cy), 6.0 * s, 6.0 * s), FillRule::NonZero, faded);
            }
            Part::Mute => {
                p.recorder().fill_path(
                    polygon(&[at(-8.0, -3.0), at(-4.0, -3.0), at(1.0, -7.0), at(1.0, 7.0), at(-4.0, 3.0), at(-8.0, 3.0)]),
                    FillRule::NonZero,
                    ink,
                );
                if m.el.muted || m.el.volume == 0.0 {
                    for k in [1.0, -1.0] {
                        p.recorder().fill_path(polygon(&[at(3.0, -3.5 * k), at(4.0, -4.5 * k), at(9.0, 3.5 * k), at(8.0, 4.5 * k)]), FillRule::NonZero, ink);
                    }
                } else {
                    p.recorder().fill_path(polygon(&[at(3.0, -4.0), at(5.0, -4.0), at(5.0, 4.0), at(3.0, 4.0)]), FillRule::NonZero, ink);
                    if m.el.volume > 0.5 {
                        p.recorder().fill_path(polygon(&[at(7.0, -6.5), at(9.0, -6.5), at(9.0, 6.5), at(7.0, 6.5)]), FillRule::NonZero, ink);
                    }
                }
            }
            Part::Volume => {
                let v = if m.el.muted { 0.0 } else { m.el.volume as f32 };
                let bar = |w: f32| LRect::new(b.x, b.y + b.h / 2.0 - 2.0, w, 4.0);
                let radii = Radii::uniform(2.0 * s);
                let (whole, done) = (p.snap(bar(b.w)), p.snap(bar(b.w * v)));
                p.recorder().rounded_rect(whole, radii, dim);
                p.recorder().rounded_rect(done, radii, ink);
                p.recorder().fill_path(Path::ellipse(Point::new((b.x + b.w * v) * s, cy), 5.0 * s, 5.0 * s), FillRule::NonZero, ink);
            }
            Part::Full => {
                // Cuatro esquinas; hacia dentro cuando ya esta a pantalla completa.
                for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    let (o, i) = if full { (3.0, 7.0) } else { (7.0, 3.0) };
                    let t = if full { 1.5 } else { -1.5 };
                    let (ox, oy) = (o * sx, o * sy);
                    let path = [at(ox, oy), at(i * sx, oy), at(i * sx, oy + t * sy), at(ox + t * sx, oy + t * sy), at(ox + t * sx, i * sy), at(ox, i * sy)];
                    p.recorder().fill_path(polygon(&path), FillRule::NonZero, ink);
                }
            }
            Part::Picture => {}
            Part::Captions => {
                let q = p.snap(LRect::new(b.x + b.w / 2.0 - 10.0, b.y + b.h / 2.0 - 7.0, 20.0, 14.0));
                let on = m.choices.iter().any(|c| c.showing);
                let (box_ink, text_ink) = if on { (ink, Color::rgb(0, 0, 0)) } else { (dim, ink) };
                p.recorder().rounded_rect(q, Radii::uniform(3.0 * s), box_ink);
                let mut small = st.clone();
                small.set(sillar_css::PropertyValue::font_size(sillar_css::values::Length(10.0)));
                p.label(&small, "CC", b.x + b.w / 2.0 - 7.0, b.y + b.h / 2.0 + 3.5, text_ink);
            }
            Part::Choice(i) => {
                let q = p.snap(b);
                let back = if m.highlight == Some(i) { Color::rgba(88, 88, 88, 245) } else { Color::rgba(28, 28, 28, 235) };
                p.recorder().rect(q, back);
                let (name, chosen) = match i.checked_sub(1).map(|k| m.choices.get(usize::from(k))) {
                    Some(Some(c)) if c.name.is_empty() => (CAPTIONS_UNKNOWN.get().to_string(), c.showing),
                    Some(Some(c)) => (c.name.clone(), c.showing),
                    Some(None) => continue,
                    None => (CAPTIONS_OFF.get().to_string(), m.choices.iter().all(|c| !c.showing)),
                };
                if chosen {
                    let (mx, my) = ((b.x + 12.0) * s, cy);
                    let tick = [(mx - 5.0 * s, my), (mx - 2.0 * s, my + 3.0 * s), (mx + 5.0 * s, my - 4.0 * s), (mx + 4.0 * s, my - 5.0 * s)];
                    let tick = [tick[0], tick[1], tick[2], tick[3], (mx - 2.0 * s, my + s), (mx - 4.0 * s, my - s)];
                    p.recorder().fill_path(polygon(&tick), FillRule::NonZero, Color::WHITE);
                }
                let mut small = st.clone();
                small.set(sillar_css::PropertyValue::font_size(sillar_css::values::Length(13.0)));
                p.recorder().push_clip(q, Radii::uniform(0.0));
                p.label(&small, &name, b.x + 24.0, b.y + b.h / 2.0 + 4.5, Color::WHITE);
                p.recorder().pop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times() {
        assert_eq!(clock_text(0.0), "0:00");
        assert_eq!(clock_text(75.9), "1:15");
        assert_eq!(clock_text(3725.0), "1:02:05");
        assert_eq!(clock_text(f64::INFINITY), "--:--");
        assert_eq!(clock_text(f64::NAN), "--:--");
    }
}
