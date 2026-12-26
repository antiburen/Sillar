//! `trackVisibility` de `IntersectionObserver`: que se ve de verdad. Un documento comprueba sus
//! elementos con [`rsm_layout::Layout::unoccluded`]; si es el de un marco, ademas solo vale lo
//! que quien lo contiene le deja ver. Ese comprueba el elemento del marco (igual que cualquier
//! otro) y le manda por el anfitrion la parte visible, o nada: al marco no le llega que lo tapa.
//!
//! Solo se trabaja cuando alguien lo pide: el documento con un observador de visibilidad se lo
//! dice al anfitrion (`visibility_wanted`), y el anfitrion a quien lo contiene (`watch_frame`).

use crate::host::Host;
use crate::page::Doc;
use crate::view::View;
use rsm_css::values::{FontStyle, SvgPaint, Visibility};
use rsm_dom::{Document, Namespace, NodeId};
use rsm_gfx::IRect;
use rsm_layout::Rect;

/// Elementos de un `<svg>` sin recorte que se miran para saber hasta donde dibuja.
const MAX_SPILL: usize = 2_000;

/// Los marcos de un documento por los que pregunta el anfitrion.
#[derive(Default)]
pub(crate) struct Sight {
    /// En un marco, la parte de su viewport (en pixeles fisicos) que deja ver quien lo contiene.
    pub given: Option<IRect>,
    /// Marcos propios por los que se pregunta, y lo ultimo que se dijo de cada uno.
    pub watched: Vec<(u32, Option<Option<IRect>>)>,
    /// Lo ultimo que se dijo al anfitrion de si hace falta saber como se ve el documento.
    pub told_wanted: bool,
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
            Some(p) if p.picker.is_some() => return none(),
            Some(p) => crate::controls::popup_layout(self, doc, p).map(|(r, _, _)| r),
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

impl Doc {
    pub(crate) fn watch_frame(&mut self, key: u32, watch: bool) {
        let list = &mut self.view.sight.watched;
        // Preguntar otra vez (un documento nuevo en el marco) pide la respuesta de nuevo.
        list.retain(|w| w.0 != key);
        if watch && list.len() < crate::limits::MAX_FRAMES {
            list.push((key, None));
        }
    }

    pub(crate) fn set_sight(&mut self, given: Option<IRect>) {
        if self.view.sight.given != given {
            self.view.sight.given = given;
            if let Some(s) = self.dom.script() {
                s.window.revisit_observers();
            }
        }
    }

    /// Dice al anfitrion, cuando cambia, si hace falta saber como se ve este documento.
    pub(crate) fn tell_wanted(&mut self, host: &mut dyn Host) {
        let wanted = !self.view.sight.watched.is_empty() || self.dom.script().is_some_and(|s| s.window.tracks_visibility());
        if wanted != self.view.sight.told_wanted {
            self.view.sight.told_wanted = wanted;
            // Sin preguntar no llegan cambios: lo dicho dejaria de valer.
            if !wanted {
                self.view.sight.given = None;
            }
            host.visibility_wanted(wanted);
        }
    }

    /// Con lo recien grabado, lo que se ve de cada marco por el que preguntan.
    pub(crate) fn tell_sights(&mut self, host: &mut dyn Host) {
        let mut i = 0;
        while let Some(&(key, last)) = self.view.sight.watched.get(i) {
            let now = match self.frames.node(key) {
                Some(n) => self.view.frame_sight(self.dom.doc(), key, n),
                None => None,
            };
            if last != Some(now) {
                self.view.sight.watched[i].1 = Some(now);
                host.frame_sight(key, now);
            }
            i += 1;
        }
    }
}
