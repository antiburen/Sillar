//! Pegamento de las transiciones de vista: lo que solo sabe hacer quien pinta (grabar la imagen
//! quieta, pintar el arbol de `::view-transition`, decir a quien va el raton). Que toca en cada
//! fotograma lo decide `sillar-view-transition`.

use super::Painter;
use crate::controls;
use crate::display::Recorder;
use crate::host::Host;
use crate::limits::UNLOAD_BUDGET;
use crate::page::Doc;
use crate::view::View;
use sillar_css::{ComputedStyle, StateFlags};
use sillar_dom::{Document, NodeId};
use sillar_gfx::{Color, DisplayList, Rect, Transform};
use sillar_layout::{Affine, Hit, Part};
use sillar_view_transition::{Captured, MARGIN, Shot, Stage, Surface};
use sillar_webapi::view_transition::{ViewTransitionEvent, ViewTransitionRequest};
use std::time::Instant;

impl View {
    /// Graba el fotograma que toque.
    pub(super) fn record(&mut self, doc: &Document, now: Instant) {
        if self.transition.stage() == Stage::Idle {
            return self.record_frame(doc, now);
        }
        let px = self.env.px();
        let viewport = (self.env.width as f32 / px, self.env.height as f32 / px);
        if self.transition.resized(doc, &mut self.styles, viewport) {
            self.restyle_transition(doc, now);
        }
        match self.transition.stage() {
            Stage::Idle => self.record_frame(doc, now),
            Stage::Capture => self.capture_still(doc, now, viewport),
            Stage::Frozen if self.canvas.frame.is_some() => self.canvas.stale = false,
            Stage::Frozen => self.record_frame(doc, now),
            Stage::Activate => {
                self.transition.activate(doc, &mut self.styles, &self.layout, self.layout_passes);
                self.restyle_transition(doc, now);
                self.record_frame(doc, now);
            }
            Stage::Animate => {
                self.transition.follow(doc, &mut self.styles, &self.layout, self.layout_passes);
                self.flush(doc, now);
                // Con respuestas por dar, el guion aun no pudo animar nada.
                if !self.anims.view_transition_pending() && !self.transition.has_events() {
                    self.transition.finish(doc, &mut self.styles);
                    self.restyle_transition(doc, now);
                }
                self.record_frame(doc, now);
            }
        }
    }

    /// El arbol se puso o se quito: los estilos se rehacen y lo que un guion animaba de una
    /// transicion que acabo se va.
    fn transition_changed(&mut self) {
        if self.transition.take_ended() {
            self.anims.end_view_transition();
        }
        self.invalidate_styles();
    }

    fn restyle_transition(&mut self, doc: &Document, now: Instant) {
        self.transition_changed();
        self.flush(doc, now);
    }

    /// Graba lo que hay sin huecos que otro siga rellenando (video, WebGL) ni desplazamiento del
    /// compositor, que es lo que se queda en pantalla, y saca las imagenes de antes.
    fn capture_still(&mut self, doc: &Document, now: Instant, viewport: (f32, f32)) {
        let was = (self.env.composited, self.env.video_overlay, self.env.gl_overlay, self.printing);
        (self.env.composited, self.env.video_overlay, self.env.gl_overlay, self.printing) = (false, false, false, true);
        self.record_frame(doc, now);
        match self.transition.to_capture(doc, &mut self.styles, &self.layout, viewport, self.env.px()) {
            Some(named) => {
                let split = sillar_view_transition::split(doc, &self.layout, &named);
                let images = named.iter().zip(split.of).zip(0u64..);
                let old = images.filter_map(|((n, items), i)| Some((n.clone(), self.shoot(doc, now, (n.node, i), &items, viewport)?))).collect();
                self.transition.captured(viewport, old, now);
            }
            // No se puede: el siguiente fotograma, como siempre.
            None => self.canvas.stale = true,
        }
        (self.env.composited, self.env.video_overlay, self.env.gl_overlay, self.printing) = was;
    }

    /// La imagen de `node`: sus ordenes (`items`), con el origen de su caja en (`margin`, `margin`).
    fn shoot(&mut self, doc: &Document, now: Instant, (node, index): (NodeId, u64), items: &[u32], viewport: (f32, f32)) -> Option<Shot> {
        let px = self.env.px();
        let place = sillar_view_transition::place(doc, &self.layout, node, viewport)?;
        let margin = MARGIN * px;
        let [a, b, c, d, e, f] = place.matrix;
        let back = (Affine { a, b, c, d, e: e * px, f: f * px }).inverse()?;
        let size = (place.width * px, place.height * px);
        let area = Rect::new(0.0, 0.0, size.0 + 2.0 * margin, size.1 + 2.0 * margin);
        let mut rec = Recorder::new(area, area, Color::TRANSPARENT);
        if doc.document_element() == Some(node) {
            // La de la raiz lleva el color del lienzo, que no es de ninguna orden.
            rec.rect(Rect::new(margin, margin, size.0, size.1), self.backdrop(doc));
        }
        rec.push_transform(Transform::translate(margin, margin).pre(&Transform::new(back.a, back.b, back.c, back.d, back.e, back.f)));
        let rec = self.paint_with(doc, now, rec, &mut |p| p.live(items));
        // Distinto en cada transicion: es lo que dice si la imagen cambio.
        let id = (self.canvas.records << 16) | index;
        Some(Shot { place, list: rec.finish().list, margin, id })
    }

    /// Lo que pide el guion.
    pub(crate) fn transition_request(&mut self, doc: &Document, request: ViewTransitionRequest) {
        // La transicion en curso, o sus tipos, cambian lo que casa en la raiz.
        if request == ViewTransitionRequest::Marked
            && let Some(root) = doc.document_element()
        {
            self.styles.state_changed(doc, root, StateFlags::ACTIVE_VIEW_TRANSITION);
        }
        self.transition.request(doc, &mut self.styles, request);
        self.transition_changed();
        self.canvas.stale = true;
    }

    /// La transicion necesita otro fotograma.
    pub(crate) fn transition_wants_frame(&mut self) -> bool {
        let wants = self.transition.wants_frame(self.anims.view_transition_pending());
        self.canvas.stale |= wants;
        wants
    }

    /// El `width` o `height` usado de una imagen del arbol (`pseudo` es `view-transition-old(x)`).
    pub(crate) fn transition_used_size(&self, doc: &Document, pseudo: &str, property: &str) -> Option<String> {
        let pseudo = self.styles.transition_pseudo(pseudo)?;
        let (width, height) = self.transition.image_size(&self.styles, doc.document_element()?, pseudo)?;
        let px = if property == "width" { width } else { height };
        Some(format!("{}px", (f64::from(px) * 1000.0).round() / 1000.0))
    }

    /// Lo que hay bajo el raton mientras una transicion tapa el documento: la raiz.
    pub(crate) fn transition_hit(&self, doc: &Document, x: f32, y: f32) -> Option<Hit> {
        let root = doc.document_element().filter(|_| self.transition.covers_input(doc, &self.styles))?;
        Some(Hit { node: root, element: root, part: Part::Element, x, y, scrollbar: false })
    }
}

impl Doc {
    /// Antes de grabar: los lienzos WebGL que van como capa dan la imagen que muestran.
    pub(crate) fn transition_stills(&mut self) {
        if self.view.transition.stage() == Stage::Capture {
            self.layer_stills();
        }
    }

    /// Los lienzos WebGL que van como capa dejan su imagen donde se pintan sin ella.
    pub(crate) fn layer_stills(&mut self) {
        let nodes: Vec<NodeId> = self.view.shared.gl_layers.borrow().keys().copied().collect();
        if nodes.is_empty() {
            return;
        }
        let Some(stills) = self.js(|w| w.gl_stills(&nodes)) else { return };
        let mut shown = self.view.shared.canvases.borrow_mut();
        shown.extend(stills.iter().filter_map(|(n, b)| Some((*n, sillar_canvas::canvas2d::image_of(b)?))));
    }

    /// La transicion entre documentos del que se va (HTML, «deactivate a document for a
    /// cross-document navigation»): `pageswap`, un paso de renderizado entero con la captura en su
    /// punto y lo capturado. `None`, sin haber hecho nada, si no la pide o no se ha ensenado.
    pub(crate) fn outbound_transition(&mut self, host: &mut dyn Host) -> Option<Captured> {
        if !self.view.env.visible || self.hid || self.dom.script().is_none_or(|s| s.window.wants_reveal()) {
            return None;
        }
        let now = self.now();
        self.view.flush(self.dom.doc(), now);
        let types = self.view.styles.view_transition_rule().filter(|r| r.navigation == Some(true))?.types.clone();
        self.js(move |w| w.page_swap_now(&types.unwrap_or_default(), UNLOAD_BUDGET));
        self.drain(host);
        // Plazo de salida agotado: sin transicion (como Chrome), y el aviso espera en la cola.
        if self.dom.script().is_some_and(|s| s.window.leave_spent()) {
            let view: &mut View = &mut self.view;
            view.transition.abort(self.dom.doc(), &mut view.styles, ViewTransitionEvent::Timeout);
            self.js(|w| w.left_for_transition());
            return None;
        }
        // Saltada en `pageswap` (`skipTransition()`), se sigue sin mas.
        if self.view.transition.stage() == Stage::Capture {
            self.anim_events();
            self.frame(host, now, true);
            self.prepare(host, now);
            self.view.frame(self.dom.doc(), now);
            // Lo grabado para la captura no lleva lo que va como capa: el siguiente, como siempre.
            self.view.canvas.stale = true;
        }
        self.transition_tick(now);
        self.drain(host);
        self.js(|w| w.left_for_transition());
        let origin = self.document_origin();
        self.view.transition.take_captured(origin)
    }

    /// Los tipos de su `@view-transition` para la transicion que trae el anterior; `None`, ninguna.
    pub(crate) fn arrival_types(&mut self, now: Instant) -> Option<Vec<Box<str>>> {
        if !self.view.transition.arriving() {
            return None;
        }
        self.view.flush(self.dom.doc(), now);
        let rule = self.view.styles.view_transition_rule().filter(|r| r.navigation == Some(true))?;
        Some(rule.types.clone().unwrap_or_default())
    }

    /// Tras `pagereveal`, el arbol en el acto y `ready` (HTML, «reveal»); lo no tomado se suelta.
    pub(crate) fn after_reveal(&mut self, host: &mut dyn Host, now: Instant) {
        self.view.transition.drop_inbound();
        if self.view.transition.stage() == Stage::Activate {
            self.prepare(host, now);
            self.view.frame(self.dom.doc(), now);
            self.view.canvas.stale = true;
            self.transition_tick(now);
            self.drain(host);
        }
    }

    /// El origen del documento, como lo compara una transicion entre documentos.
    pub(crate) fn document_origin(&self) -> String {
        if self.view.env.opaque_origin { "null".to_string() } else { self.url.origin().serialize() }
    }

    /// Plazos y respuestas de la transicion. Devuelve cuando volver a mirar.
    pub(crate) fn transition_tick(&mut self, now: Instant) -> Option<Instant> {
        let doc = self.dom.doc();
        let view: &mut View = &mut self.view;
        if view.transition.expire(doc, &mut view.styles, view.env.visible && !self.hid, now) {
            view.transition_changed();
            view.canvas.stale = true;
        }
        for (id, event) in self.view.transition.take_events() {
            self.js(|w| w.view_transition_event(id, event));
            // Lo que el guion haga con la respuesta se ve en el siguiente fotograma.
            self.view.canvas.stale = true;
        }
        self.view.transition.next_deadline()
    }
}

impl Painter<'_> {
    /// El documento y, durante una transicion, lo que no captura y encima su arbol.
    pub(super) fn run_document(&mut self) {
        let v = self.v;
        let Some(rest) = v.transition.rest() else { return self.run(&|_| true) };
        self.run_items(&|i| rest.get(i).copied().unwrap_or(true));
        if let Some(root) = self.doc.document_element() {
            let depth = self.rec.depth();
            let px = self.s;
            v.transition.compose(&v.styles, root, px, self);
            self.rec.pop_to(depth);
        }
        controls::paint_overlays(self);
    }
}

impl Surface for Painter<'_> {
    fn mark(&mut self) -> usize {
        self.rec.depth()
    }

    fn close(&mut self, mark: usize) {
        self.rec.pop_to(mark);
    }

    fn transform(&mut self, m: Affine) {
        self.rec.push_transform(Transform::new(m.a, m.b, m.c, m.d, m.e, m.f));
    }

    fn effects(&mut self, st: &ComputedStyle, r: sillar_layout::Rect) -> bool {
        let open = self.layer(st, r, None);
        self.cover = None;
        open
    }

    fn snapshot(&mut self, list: &DisplayList, dest: sillar_layout::Rect, id: u64) {
        self.rec.embed(list, Rect::new(dest.x, dest.y, dest.w, dest.h), (1.0, 1.0), id);
    }

    fn live(&mut self, items: &[u32]) {
        self.run_items(&|i| u32::try_from(i).is_ok_and(|i| items.binary_search(&i).is_ok()));
    }
}
