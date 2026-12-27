//! Lo que un marco no puede saber solo de como se muestra.
//!
//! Donde queda respecto al viewport de la pestana, que es la raiz implicita de
//! `IntersectionObserver` y la referencia de la carga diferida: se lo dice quien lo contiene
//! (`frame_place`), recortado por todo lo que haya en medio.
//!
//! `trackVisibility` de `IntersectionObserver`: que se ve de verdad. Un documento comprueba sus
//! elementos con [`sillar_layout::Layout::unoccluded`]; si es el de un marco, ademas solo vale lo
//! que quien lo contiene le deja ver. Ese comprueba el elemento del marco (igual que cualquier
//! otro) y le manda por el anfitrion la parte visible, o nada: al marco no le llega que lo tapa.
//!
//! Solo se trabaja cuando alguien lo pide: el documento que lo necesita se lo dice al anfitrion
//! (`visibility_wanted`), y el anfitrion a quien lo contiene (`watch_frame`).

use crate::host::{FramePlace, Host, sight};
use crate::page::Doc;
use crate::view::View;
use sillar_css::values::{FontStyle, SvgPaint, Visibility};
use sillar_dom::{Document, Namespace, NodeId};
use sillar_gfx::IRect;
use sillar_layout::Rect;
use std::cell::Cell;

/// Mas lejos que esto ya no distingue nada, y el protocolo no lo admite.
const FAR: i32 = 1 << 14;
/// Elementos de un `<svg>` sin recorte que se miran para saber hasta donde dibuja.
const MAX_SPILL: usize = 2_000;

/// Lo que se le dice a un marco: lo que se ve sin dudas y donde queda.
type Told = (Option<IRect>, Option<FramePlace>);

/// Los marcos de un documento por los que pregunta el anfitrion.
#[derive(Default)]
pub(crate) struct Sight {
    /// En un marco, la parte de su viewport (en pixeles fisicos) que deja ver quien lo contiene.
    pub given: Option<IRect>,
    /// En un marco, donde queda respecto al viewport de la pestana. `None`: aun no se sabe.
    pub place: Option<FramePlace>,
    /// Algo diferido pregunto si estaba cerca: en un marco hace falta `place`.
    pub lazy_asked: Cell<bool>,
    /// Marcos propios por los que se pregunta, que se pide de cada uno y lo ultimo que se le dijo.
    pub watched: Vec<(u32, u8, Option<Told>)>,
    /// Lo ultimo que se dijo al anfitrion que hace falta saber (bits de [`sight`]).
    pub told_wanted: u8,
}

impl View {
    /// De cada elemento y la parte de el que se ve en el viewport (px CSS), si se ve sin dudas.
    pub(crate) fn unoccluded(&self, doc: &Document, targets: &[(NodeId, Rect)]) -> Vec<bool> {
        let none = || vec![false; targets.len()];
        // Un marco del que aun no se sabe como se muestra no afirma nada.
        let shown = if !self.env.subframe {
            None
        } else {
            let Some(r) = self.sight.given else { return none() };
            let px = self.env.px().max(f32::EPSILON);
            Some(Rect::new(r.x as f32 / px, r.y as f32 / px, r.w as f32 / px, r.h as f32 / px))
        };
        // Lo que el motor pinta encima de la pagina: un desplegable abierto. El selector de fechas
        // o de color no dice cuanto ocupa.
        let list = match &self.popup {
            Some(p) if p.picker() => return none(),
            Some(p) => crate::picker::rect(self, doc, p),
            None => None,
        };
        let areas: Vec<(NodeId, Rect)> = targets
            .iter()
            .map(|&(n, a)| {
                let a = shown.map_or(a, |s| a.intersect(s));
                let hidden = !self.on_screen(a) || list.is_some_and(|l| l.intersect(a).w > 0.0 && l.intersect(a).h > 0.0);
                (n, if hidden { Rect::default() } else { a })
            })
            .collect();
        self.layout.unoccluded(&areas, &|n| self.svg_ink(doc, n))
    }

    /// La zona cae entera dentro de la pantalla: una ventana mayor que ella, o en parte fuera, no
    /// deja ver lo que sobra. Sin datos de la pantalla no hay con que comprobarlo.
    fn on_screen(&self, a: Rect) -> bool {
        let Some(s) = self.env.screen else { return true };
        // A pantalla completa la ventana tapa tambien la barra de tareas.
        let full = s.window.x <= s.screen.x
            && s.window.y <= s.screen.y
            && s.window.x + s.window.width >= s.screen.x + s.screen.width
            && s.window.y + s.window.height >= s.screen.y + s.screen.height;
        let limit = if full { s.screen } else { s.avail };
        if limit.width <= 0.0 || limit.height <= 0.0 {
            return true;
        }
        let px = f64::from(self.env.px());
        let (x, y) = (s.view.x + f64::from(a.x) * px, s.view.y + f64::from(a.y) * px);
        x >= limit.x - 1.0
            && y >= limit.y - 1.0
            && x + f64::from(a.w) * px <= limit.x + limit.width + 1.0
            && y + f64::from(a.h) * px <= limit.y + limit.height + 1.0
    }

    /// De un `<svg>`, hasta donde dibujan sus elementos visibles, con margen si llevan trazo o van en cursiva:
    /// `Some(None)` si lleva filtros o es demasiado grande para mirarlo. `None` si no es un `<svg>`.
    fn svg_ink(&self, doc: &Document, svg: NodeId) -> Option<Option<Rect>> {
        doc.element(svg).filter(|e| e.namespace == Namespace::Svg && &*e.name.as_str() == "svg")?;
        let page = crate::svg::page(self, doc);
        let mut all: Option<Rect> = None;
        let mut stroked = false;
        for (k, n) in doc.descendants(svg).enumerate() {
            if k >= MAX_SPILL {
                return Some(None);
            }
            let Some(e) = doc.element(n) else { continue };
            let style = self.styles.style(n);
            let marked = ["marker-start", "marker-mid", "marker-end", "marker"].iter().any(|a| e.attr(a).is_some());
            if marked || e.attr("filter").is_some() || style.as_ref().is_some_and(|s| !s.effects.filter.is_empty()) {
                return Some(None);
            }
            stroked |= e.attr("stroke").is_some() || style.as_ref().is_some_and(|s| s.rare.stroke != SvgPaint::None);
            if style.is_some_and(|s| s.inherited.visibility != Visibility::Visible) {
                continue;
            }
            if let Some(mut r) = page.client_rect(n) {
                // La cursiva se sale de su caja, como en el texto de HTML.
                if let Some(s) = self.styles.style(n).filter(|s| s.font.font_style != FontStyle::Normal) {
                    let m = s.font.font_size.0 * 0.15;
                    r = Rect::new(r.x - m, r.y, r.w + 2.0 * m, r.h);
                }
                all = Some(all.map_or(r, |a| a.union(r)));
            }
        }
        Some(Some(all.map_or_else(Rect::default, |r| {
            let m = if stroked { (r.w.max(r.h) * 0.1).max(8.0) } else { 0.0 };
            Rect::new(r.x - m, r.y - m, r.w + 2.0 * m, r.h + 2.0 * m)
        })))
    }

    /// Donde queda respecto al viewport de la pestana el marco cuyo elemento es `n`, para
    /// decirselo a su documento. `None` si este, que es a su vez un marco, aun no sabe donde esta.
    pub(crate) fn frame_place(&self, n: NodeId) -> Option<FramePlace> {
        let mine = match self.env.subframe {
            true => Some(self.sight.place?),
            false => None,
        };
        let px = self.env.px().max(f32::EPSILON);
        let nothing = FramePlace::default();
        // La caja de contenido del elemento, que es el viewport del marco.
        let Some((b, style)) = self.layout.bounding_client_rect(n).zip(self.styles.style(n)) else { return Some(nothing) };
        let edge = |side: &str| crate::script::px(&style, side);
        let origin = (b.x + edge("border-left-width") + edge("padding-left"), b.y + edge("border-top-width") + edge("padding-top"));
        let inner = Rect::new(
            origin.0,
            origin.1,
            b.w - (origin.0 - b.x) - edge("border-right-width") - edge("padding-right"),
            b.h - (origin.1 - b.y) - edge("border-bottom-width") - edge("padding-bottom"),
        );
        let Some(seen) = self.layout.clip_to_root(n, false, None, inner, &|_, _| [0.0; 4])? else { return Some(nothing) };
        let css = |r: IRect| Rect::new(r.x as f32 / px, r.y as f32 / px, r.w as f32 / px, r.h as f32 / px);
        let (w, h) = self.env.css_size();
        let c = self.root.map(|r| self.layout.client_rect(r)).unwrap_or_default();
        let inside = |c: f32, full: f32| if c > 0.0 { c.min(full) } else { full };
        let port = Rect::new(0.0, 0.0, inside(c.w, w), inside(c.h, h));
        // En la pestana recorta su viewport, que `rootMargin` puede ampliar; en un marco recortan
        // ademas el suyo y lo que le llego.
        let (clip, root) = match mine {
            None => (Some(seen), Some(port)),
            Some(p) => {
                let given = p.clip.or(p.shown).map(css);
                (given.and_then(|g| touching(touching(seen, port)?, g)), p.clip.and(p.root).map(css))
            }
        };
        let shown = match (clip, root) {
            (Some(c), Some(r)) => touching(c, r),
            (c, None) => c,
            (None, _) => None,
        };
        let near = match (clip, root) {
            (Some(c), Some(r)) => {
                let m = crate::view::LAZY_MARGIN;
                touching(c, Rect::new(r.x - m, r.y - m, r.w + 2.0 * m, r.h + 2.0 * m)).is_some()
            }
            // Sin saber donde esta la pestana, lo que diga quien contiene a este documento.
            _ => shown.is_some() && mine.is_none_or(|p| p.near),
        };
        // De vuelta a pixeles fisicos, desde la esquina del marco.
        let at = |r: Rect| {
            let (x0, y0) = (((r.x - origin.0) * px).round() as i32, ((r.y - origin.1) * px).round() as i32);
            let (x1, y1) = (((r.x + r.w - origin.0) * px).round() as i32, ((r.y + r.h - origin.1) * px).round() as i32);
            IRect::new(x0.clamp(-FAR, FAR), y0.clamp(-FAR, FAR), (x1 - x0).clamp(0, FAR), (y1 - y0).clamp(0, FAR))
        };
        // Lo que se ve es del viewport del marco; los recortes y la pestana, sin recortar.
        Some(FramePlace { shown: shown.and_then(|s| touching(s, inner)).map(at), clip: clip.map(at), root: root.map(at), near })
    }

    /// Lo que se deja ver del marco `key`, cuyo elemento es `n`: la parte visible de su
    /// contenido, en pixeles fisicos desde su esquina. `None` si hay cualquier duda.
    pub(crate) fn frame_sight(&mut self, doc: &Document, key: u32, n: NodeId) -> Option<IRect> {
        let slot = self.canvas.frame.as_ref()?.slots.iter().find(|s| s.key == key)?.rect;
        let b = self.layout.bounding_client_rect(n)?;
        let (w, h) = self.env.css_size();
        // Sin las barras del viewport: la caja de relleno de la raiz ya las resta.
        let c = self.root.map(|r| self.layout.client_rect(r)).unwrap_or_default();
        let inner = |c: f32, full: f32| if c > 0.0 { c.min(full) } else { full };
        let port = (inner(c.w, w), inner(c.h, h));
        let seen = self.layout.clip_to_root(n, false, None, b, &|_, _| [0.0; 4])??;
        let area = seen.intersect(Rect::new(0.0, 0.0, port.0, port.1));
        if !self.unoccluded(doc, &[(n, area)])[0] {
            return None;
        }
        // Solo vale lo que ademas deja ver quien contiene a este documento.
        let area = match self.sight.given.filter(|_| self.env.subframe) {
            Some(r) => {
                let px = self.env.px().max(f32::EPSILON);
                area.intersect(Rect::new(r.x as f32 / px, r.y as f32 / px, r.w as f32 / px, r.h as f32 / px))
            }
            None => area,
        };
        let px = self.env.px();
        let (x0, y0) = ((area.x * px - 0.01).ceil() as i32, (area.y * px - 0.01).ceil() as i32);
        let (x1, y1) = (((area.x + area.w) * px + 0.01).floor() as i32, ((area.y + area.h) * px + 0.01).floor() as i32);
        let (x0, y0, x1, y1) = (x0.max(slot.x), y0.max(slot.y), x1.min(slot.x + slot.w), y1.min(slot.y + slot.h));
        (x1 > x0 && y1 > y0).then(|| IRect::new(x0 - slot.x, y0 - slot.y, x1 - x0, y1 - y0))
    }
}

/// La interseccion de dos rectangulos; tocarse por un borde cuenta.
pub(crate) fn touching(a: Rect, b: Rect) -> Option<Rect> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let (x1, y1) = ((a.x + a.w).min(b.x + b.w), (a.y + a.h).min(b.y + b.h));
    (x1 >= x0 && y1 >= y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
}

impl Doc {
    pub(crate) fn watch_frame(&mut self, key: u32, watch: u8) {
        let list = &mut self.view.sight.watched;
        // Preguntar otra vez (un documento nuevo en el marco) pide la respuesta de nuevo.
        list.retain(|w| w.0 != key);
        if watch != 0 && list.len() < crate::limits::MAX_FRAMES {
            list.push((key, watch, None));
        }
    }

    pub(crate) fn set_sight(&mut self, given: Option<IRect>, place: Option<FramePlace>) {
        if self.view.sight.given != given || self.view.sight.place != place {
            (self.view.sight.given, self.view.sight.place) = (given, place);
            if let Some(s) = self.dom.script() {
                s.window.revisit_observers();
            }
        }
    }

    /// Un marco que no se ve no tiene fotogramas, pero lo que depende de la raiz implicita tiene
    /// que saberlo igual (como en Chrome): los avisos de interseccion y lo diferido que ya quede cerca.
    pub(crate) fn observe_hidden(&mut self, host: &mut dyn Host) {
        let due = self.view.env.subframe && self.view.sight.place.is_some() && self.dom.script().is_some_and(|s| s.window.has_new_observations());
        if !due {
            return;
        }
        let now = self.now();
        self.prepare(host, now);
        self.js(|w| w.run_intersection_observers());
        self.drain(host);
    }

    /// Dice al anfitrion, cuando cambia, que hace falta saber de como se muestra el documento.
    pub(crate) fn tell_wanted(&mut self, host: &mut dyn Host) {
        let mut wanted = self.dom.script().map_or(0, |s| {
            let (root, margin) = s.window.implicit_root();
            let seen = if s.window.tracks_visibility() { sight::SEEN } else { 0 };
            seen | if root { sight::ROOT } else { 0 } | if margin { sight::MARGIN } else { 0 }
        });
        if self.view.sight.lazy_asked.get() {
            wanted |= sight::ROOT;
        }
        for w in &self.view.sight.watched {
            // Para decirle a un marco donde queda hace falta saberlo entero.
            wanted |= w.1 | if w.1 & sight::ROOT != 0 { sight::MARGIN } else { 0 };
        }
        // En la pestana no hay a quien preguntar.
        if !self.view.env.subframe {
            wanted &= sight::SEEN;
        }
        if wanted != self.view.sight.told_wanted {
            self.view.sight.told_wanted = wanted;
            // Sin preguntar no llegan cambios: lo dicho dejaria de valer.
            if wanted & sight::SEEN == 0 {
                self.view.sight.given = None;
            }
            if wanted & sight::ROOT == 0 {
                self.view.sight.place = None;
            }
            host.visibility_wanted(wanted);
        }
    }

    /// Con lo recien grabado, lo que se sabe de cada marco por el que preguntan.
    pub(crate) fn tell_sights(&mut self, host: &mut dyn Host) {
        let mut i = 0;
        while let Some(&(key, asked, last)) = self.view.sight.watched.get(i) {
            let now = match self.frames.node(key) {
                Some(n) => {
                    let seen = if asked & sight::SEEN != 0 { self.view.frame_sight(self.dom.doc(), key, n) } else { None };
                    let place = if asked & sight::ROOT != 0 { self.view.frame_place(n) } else { None };
                    // Sin `rootMargin` basta el tamano de la pestana: desplazar no lo cambia.
                    let place = place.map(|p| match asked & sight::MARGIN != 0 {
                        true => p,
                        false => FramePlace { clip: None, root: p.root.map(|r| IRect::new(0, 0, r.w, r.h)), ..p },
                    });
                    (seen, place)
                }
                None => (None, None),
            };
            if last != Some(now) {
                self.view.sight.watched[i].2 = Some(now);
                host.frame_sight(key, now.0, now.1);
            }
            i += 1;
        }
    }
}
