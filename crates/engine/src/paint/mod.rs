//! De la lista de pintado del layout a la display list del rasterizador.
//!
//! Todo se emite en pixeles fisicos. Las cajas se ajustan a la rejilla de pixeles y las
//! transformaciones se aplican encima, como hacen los demas navegadores.
//!
//! No soportado: `mask-image` de un `<mask>` y `clip-path` de un `<clipPath>` de otro archivo, y
//! lineas `dashed`/`dotted` ajustadas a las esquinas.

pub(crate) mod blankframe;
mod text;
mod transition;

pub(crate) use sillar_engine_paint::draw_run;

use crate::compose::{Composer, Composition, Frame, ScrollOrder, Space};
use crate::controls;
use crate::display::{Recorded, Recorder};
use crate::forms::Kind;
use crate::images::Status;
use crate::limits::LIST_BUDGET;
use crate::mediaui;
use crate::svg;
use crate::util;
use crate::view::View;
use sillar_css::values::*;
use sillar_css::{ComputedStyle, VisitedColors};
use sillar_dom::{Document, Namespace, NodeId};
use sillar_engine_paint::{Boxes, Cover, Cut, FAR, Mosaics, Near, Scene, blend_mode, content_radii, inner_radii, mask_is_clip, outer_radii, quality, reach};
pub(crate) use sillar_engine_paint::{content_box, padding_box, whole};
use sillar_gfx::{BlendMode, BorderSide, Color, DisplayList, FillRule, Filter, IRect, Image as Bitmap, ImageQuality, Path, Point, Radii, Rect, Transform};
use sillar_layout::{Affine, Anchor, MAX_LEN, PaintItem, PaintKind, Part};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `<svg>` convertido.
struct Vector {
    /// Generaciones de estilos, del documento y de sus animaciones SMIL.
    key: (u64, u64, u64),
    /// Ancho, alto, pixeles por unidad y esquema oscuro.
    shape: (u32, u32, u32, bool),
    list: Arc<DisplayList>,
    foreign: Foreign,
    /// De que depende, para saber si un cambio en otra parte del documento lo deja igual; `None` si
    /// puede cambiar sin que cambie nada de eso (imagenes).
    deps: Option<Deps>,
}

/// Lo que mira la conversion de un `<svg>`.
struct Deps {
    /// Las referencias por `id` que siguio y a que llevaron.
    refs: Vec<(Box<str>, Option<NodeId>)>,
    /// Los nodos del `<svg>` y de lo que cita, con el estilo de cada elemento.
    styles: Vec<(NodeId, Option<Rc<ComputedStyle>>)>,
}

/// Nodos que se vigilan por `<svg>`: con mas, se convierte en cada cambio del documento.
const MAX_DEPS: usize = 4096;

/// El estilo con el que `sillar-svg` mira `n`, tenga caja o no.
fn svg_style(v: &View, n: NodeId) -> Option<Rc<ComputedStyle>> {
    v.styles.style(n).or_else(|| v.svg_hidden.1.get(&n).cloned())
}

impl Deps {
    fn of(v: &View, doc: &Document, svg: NodeId, refs: Vec<(Box<str>, Option<NodeId>)>) -> Option<Deps> {
        let mut styles = Vec::new();
        let inside = |n: NodeId| std::iter::once(n).chain(doc.ancestors(n)).any(|a| a == svg);
        let cited = refs.iter().filter_map(|r| r.1).filter(|&t| !inside(t));
        for root in std::iter::once(svg).chain(cited) {
            for n in std::iter::once(root).chain(doc.descendants(root)) {
                if styles.len() == MAX_DEPS {
                    return None;
                }
                styles.push((n, svg_style(v, n)));
            }
        }
        Some(Deps { refs, styles })
    }

    /// Nada de lo que miro la conversion cambio desde la version `since` del documento.
    fn hold(&mut self, v: &View, doc: &Document, svg: NodeId, since: u64) -> bool {
        self.refs.iter().all(|(id, target)| sillar_svg::resolve(doc, svg, id) == *target)
            && self.styles.iter_mut().all(|(n, old)| {
                if doc.node_changed_since(*n, since) {
                    return false;
                }
                let new = svg_style(v, *n);
                let same = match (&old, &new) {
                    (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
                    (None, None) => true,
                    _ => false,
                };
                *old = new;
                same
            })
    }

    fn bytes(&self) -> usize {
        self.refs.capacity() * size_of::<(Box<str>, Option<NodeId>)>() + self.styles.capacity() * size_of::<(NodeId, Option<Rc<ComputedStyle>>)>()
    }
}
/// Lo pintado de cada `<foreignObject>` de un `<svg>`.
type Foreign = HashMap<NodeId, Arc<DisplayList>>;
/// Dos listas que se ven igual.
fn same(a: &DisplayList, b: &DisplayList) -> bool {
    a.items == b.items
        && a.fonts.len() == b.fonts.len()
        && a.fonts.iter().zip(&b.fonts).all(|(a, b)| a.key() == b.key())
        && a.images.len() == b.images.len()
        && a.images.iter().zip(&b.images).all(|(a, b)| Arc::ptr_eq(a, b))
}

/// Viewports que abarca la lista por encima y por debajo de lo visible, para que el
/// compositor pueda desplazar sin esperar a la pagina.
const OVERSCAN: f32 = 1.5;
/// Se vuelve a grabar cuando quedan menos viewports por delante.
const REFILL: f32 = 0.6;

/// Ultimo fotograma y caches de pintura.
#[derive(Default)]
pub(crate) struct Canvas {
    /// Hay que volver a generar la lista.
    pub stale: bool,
    pub frame: Option<Arc<Frame>>,
    /// Desplazamiento que el compositor aun no conoce, y el numero de la ultima orden.
    pub order: Option<ScrollOrder>,
    pub serial: u32,
    /// Fotogramas grabados.
    pub records: u64,
    /// Fotograma ya entregado al compositor.
    handed: bool,
    /// Parte de [`OVERSCAN`] que se usa: baja si la lista grabada ocupa demasiado.
    shrink: u8,
    /// Compositor propio, cuando el anfitrion no tiene uno.
    local: Composer,
    ready: Option<Composition>,
    /// `<svg>` del documento ya convertidos: (generacion de estilos, version del documento).
    vectors: HashMap<NodeId, Vector>,
    /// `<svg>` convertidos desde que se abrio la pagina (para medir el trabajo en las pruebas).
    pub converted: u64,
    /// Mosaicos de imagenes de fondo pequenas.
    tiles: Mosaics,
    near: Near,
}

impl Canvas {
    /// Los pixeles anteriores ya no valen.
    pub fn forget(&mut self) {
        self.local.forget();
        self.stale = true;
    }

    /// Los `<svg>` ya convertidos no valen: ha llegado algo que citan.
    pub fn forget_vectors(&mut self) {
        self.vectors.clear();
        self.stale = true;
    }

    /// El desplazamiento lo decidio la pagina: el compositor debe adoptarlo.
    pub fn order(&mut self, to: (f32, f32), glide: Option<Duration>) {
        self.serial = self.serial.wrapping_add(1);
        self.order = Some(ScrollOrder { serial: self.serial, to, glide, by: None });
    }

    /// Avance animado de `by`, que acabaria en `to` segun lo que sabe la pagina.
    pub fn order_by(&mut self, to: (f32, f32), by: (f32, f32), glide: Duration) {
        let by = match &self.order {
            // Una orden fija que aun no ha salido manda: se le suma el avance.
            Some(ScrollOrder { to: t, by: None, .. }) => return self.order((t.0 + by.0, t.1 + by.1), Some(glide)),
            Some(ScrollOrder { by: Some(b), .. }) => (b.0 + by.0, b.1 + by.1),
            None => by,
        };
        self.order(to, Some(glide));
        if let Some(o) = &mut self.order {
            o.by = Some(by);
        }
    }

    pub fn memory(&self) -> usize {
        let size = |v: &Vector| v.list.bytes() + v.foreign.values().map(|f| f.bytes()).sum::<usize>() + v.deps.as_ref().map_or(0, Deps::bytes);
        let vectors: usize = self.vectors.values().map(size).sum();
        let tiles: usize = self.tiles.values().map(|t| t.1.bytes()).sum();
        vectors + tiles + self.near.bytes() + self.frame.as_ref().map_or(0, |f| f.memory())
    }
}

/// Resaltados por nodo de texto: rectangulos en px CSS del viewport y sus colores.
type Highlights = HashMap<NodeId, Vec<(sillar_layout::Rect, Color)>>;

pub(crate) struct Painter<'a> {
    pub v: &'a View,
    pub doc: &'a Document,
    pub rec: Recorder,
    /// El alfa que pide el `clip-path` del grupo que se acaba de abrir.
    cover: Option<Cover>,
    /// Pixeles fisicos por px CSS.
    pub s: f32,
    pub now: Instant,
    canvas: Canvas,
    highlights: Highlights,
    /// Lo que los `::highlight()` cambian en las letras.
    inks: sillar_engine_highlight::Inks,
    /// Imagenes de los estilos que aun no se han pedido.
    missing: Vec<Rc<str>>,
    /// Cajas con `background-clip: text` por su nodo: sus letras, en pixeles.
    hidden_fonts: HashMap<*const sillar_css::Font, bool>,
    decorations: HashMap<NodeId, Rc<[text::Decoration]>>,
    /// Capas abiertas cuyos pixeles pasan por un filtro.
    filtered: usize,
    /// El `<foreignObject>` que se esta pintando y su lista, si no es la de la pagina.
    island: Option<(NodeId, Rc<[PaintItem]>)>,
}

impl View {
    /// Genera la lista si hace falta y devuelve las zonas que cambian respecto a lo entregado.
    /// `None`: hay que repintar todo. Con un compositor fuera, las zonas las decide el: solo se
    /// avisa de que hay algo nuevo.
    pub fn frame(&mut self, doc: &Document, now: Instant) -> Option<Vec<IRect>> {
        if self.canvas.stale || self.canvas.frame.is_none() {
            self.record(doc, now);
        }
        let c = &mut self.canvas;
        if self.env.composited {
            return if c.handed && c.order.is_none() { Some(Vec::new()) } else { None };
        }
        let fresh = !c.local.has_shown();
        if let Some(f) = &c.frame {
            // Sin compositor, el desplazamiento es siempre el de la pagina.
            let serial = c.local.position().1.wrapping_add(1);
            c.local.commit(f.clone(), Some(ScrollOrder { serial, to: f.scroll, glide: None, by: None }), now);
        }
        if let Some(n) = c.local.compose() {
            match &mut c.ready {
                // Lo preparado y no entregado se acumula.
                Some(p) => p.merge(n),
                None => c.ready = Some(n),
            }
        }
        if fresh {
            return None;
        }
        Some(c.ready.as_ref().map_or(Vec::new(), |r| r.damage.clone()))
    }

    /// Lista para rasterizar y desplazamiento previo. A partir de aqui se da por mostrada.
    pub fn present(&mut self, doc: &Document, now: Instant) -> (Arc<DisplayList>, Option<(i32, i32, IRect)>) {
        self.frame(doc, now);
        let c = &mut self.canvas;
        let scroll = c.ready.take().and_then(|r| r.scroll);
        (c.frame.as_ref().map(|f| f.list.clone()).unwrap_or_default(), scroll)
    }

    /// [`View::hand_over`] tendria algo que dar.
    pub fn owes_commit(&self) -> bool {
        let c = &self.canvas;
        c.stale || c.frame.is_none() || !c.handed || c.order.is_some()
    }

    /// Lo que el compositor aun no tiene: el fotograma, si cambio, y la orden de desplazamiento.
    pub fn hand_over(&mut self, doc: &Document, now: Instant) -> (Option<Arc<Frame>>, Option<ScrollOrder>) {
        if self.canvas.stale || self.canvas.frame.is_none() {
            self.record(doc, now);
        }
        let c = &mut self.canvas;
        let frame = if std::mem::replace(&mut c.handed, true) { None } else { c.frame.clone() };
        (frame, c.order.take())
    }

    /// El compositor desplazo el documento por su cuenta.
    pub fn follow(&mut self, doc: &Document, to: (f32, f32), serial: u32) -> bool {
        let Some(root) = doc.document_element() else { return false };
        if serial != self.canvas.serial {
            return false;
        }
        let s = self.env.px();
        let was = self.root_scroll(doc);
        let at = self.layout.set_scroll(root, to.0 / s, to.1 / s);
        self.scrolls += 1;
        self.scroll_gesture |= at != was;
        let margin = REFILL * self.env.height as f32;
        if self.canvas.frame.as_ref().is_none_or(|f| f.rigid || !f.covers(to, margin)) {
            self.canvas.stale = true;
        }
        at != was
    }

    fn record_frame(&mut self, doc: &Document, now: Instant) {
        let mut canvas = std::mem::take(&mut self.canvas);
        let (w, h) = (self.env.width as f32, self.env.height as f32);
        self.shared.images.borrow_mut().begin_frame();
        let background = self.backdrop(doc);
        let (highlights, inks) = self.highlights(doc);
        let s = self.env.px();
        let root = doc.document_element();
        let m = root.map(|r| self.layout.scroll_metrics(r)).unwrap_or_default();
        canvas.vectors.retain(|n, _| doc.get(*n).is_some());
        self.smil.forget_painted();
        let port = Rect::new(0.0, 0.0, w, h);
        let view = if self.env.composited {
            // Solo crece en los ejes que se desplazan, y nada mas que hasta donde se llega.
            let k = OVERSCAN / f32::from(1u8 << canvas.shrink.min(3));
            let (x, y) = (w * k / 3.0, (h * k).round());
            let reach = |v: f32, max: f32| v.max(0.0).min(max.max(0.0)).ceil();
            let (l, r) = (reach((m.left - m.min_left) * s, x), reach((m.max_left - m.left) * s, x));
            Rect::from_ltrb(-l, -reach((m.top - m.min_top) * s, y), w + r, h + reach((m.max_top - m.top) * s, y))
        } else {
            port
        };
        let mut p = Painter {
            v: self,
            doc,
            rec: Recorder::new(view, port, background),
            cover: None,
            s,
            now,
            canvas: std::mem::take(&mut canvas),
            highlights,
            inks,
            missing: Vec::new(),
            hidden_fonts: HashMap::new(),
            decorations: HashMap::new(),
            filtered: 0,
            island: None,
        };
        p.run_document();
        let Painter { rec, canvas: c, missing, .. } = p;
        canvas = c;
        let Recorded { list, marks, slots, spaces, moves, rigid, videos } = rec.finish();
        self.shared.images.borrow_mut().end_frame();
        missing.iter().for_each(|k| self.request_image(k));
        let client = root.map(|r| self.layout.client_rect(r)).unwrap_or_default();
        let frame = Frame {
            list,
            width: self.env.width,
            height: self.env.height,
            marks,
            slots,
            spaces,
            moves,
            scroll: (m.left * s, m.top * s),
            range: [(m.min_left * s, (m.max_left * s).floor()), (m.min_top * s, (m.max_top * s).floor())],
            area: IRect::new(0, 0, ((client.w * s).round() as i32).min(w as i32), ((client.h * s).round() as i32).min(h as i32)),
            cover: view.round_out(),
            rigid: rigid || !self.ui.fullscreen.is_empty() || self.transition.stage() != sillar_view_transition::Stage::Idle,
            own_wheel: if self.env.composited { self.own_wheel() } else { Vec::new() },
            scale: s,
            reduced_motion: self.env.reduced_motion,
            videos,
        };
        // Presupuesto en bytes: una pagina muy densa se graba con menos margen.
        let bytes = frame.memory();
        if bytes > LIST_BUDGET {
            canvas.shrink = (canvas.shrink + 1).min(3);
        } else if bytes < LIST_BUDGET / 4 {
            canvas.shrink = canvas.shrink.saturating_sub(1);
        }
        (canvas.frame, canvas.stale, canvas.handed) = (Some(Arc::new(frame)), false, false);
        canvas.records += 1;
        self.canvas = canvas;
    }

    /// Graba en `rec` las ordenes del layout que acepte `keep`, sin nada de la interaccion ni
    /// pedir imagenes: para el papel.
    pub(crate) fn paint_sheet(&mut self, doc: &Document, now: Instant, rec: Recorder, keep: &dyn Fn(usize) -> bool) -> Recorder {
        self.paint_with(doc, now, rec, &mut |p| p.run(keep))
    }

    /// Pinta en `rec` con un pintor como el del papel.
    fn paint_with(&mut self, doc: &Document, now: Instant, rec: Recorder, paint: &mut dyn FnMut(&mut Painter)) -> Recorder {
        let canvas = std::mem::take(&mut self.canvas);
        let mut p = Painter {
            s: self.env.px(),
            v: self,
            doc,
            rec,
            cover: None,
            now,
            canvas,
            highlights: HashMap::new(),
            inks: HashMap::new(),
            missing: Vec::new(),
            hidden_fonts: HashMap::new(),
            decorations: HashMap::new(),
            filtered: 0,
            island: None,
        };
        paint(&mut p);
        let Painter { rec, canvas, .. } = p;
        self.canvas = canvas;
        rec
    }

    /// Color del lienzo sin fondo propio.
    fn backdrop(&self, doc: &Document) -> Color {
        let root = doc.document_element().and_then(|r| self.styles.style(r));
        if self.env.subframe {
            // Un marco sin fondo propio deja ver el documento que lo contiene.
            return Color::TRANSPARENT;
        }
        if root.is_some_and(|s| s.inherited.color_scheme.use_dark(self.env.dark)) { Color::rgb(18, 18, 18) } else { Color::WHITE }
    }

    /// Zonas de texto resaltadas: las de `CSS.highlights`, debajo de las coincidencias de busqueda
    /// y de la seleccion, con lo que cambien en sus letras.
    fn highlights(&self, doc: &Document) -> (Highlights, sillar_engine_highlight::Inks) {
        let mut out: Highlights = HashMap::new();
        let mut inks = sillar_engine_highlight::Inks::new();
        if !self.custom_highlights.is_empty() {
            let state = crate::view::state(&self.ui, &self.shared, doc);
            sillar_engine_highlight::gather(&self.custom_highlights, &self.styles, &self.layout, &state, doc, &mut out, &mut inks);
        }
        for (m, active) in self.find.marks() {
            let c = if active { Color::rgb(255, 150, 50) } else { Color::rgb(255, 255, 0) };
            for (n, r) in m {
                let v = self.layout.range_rects(*n, r.clone());
                out.entry(*n).or_default().extend(v.into_iter().map(|r| (r, c)));
            }
        }
        if let Some(s) = &self.selection {
            let c = controls::selection_color(self.ui.window_focus);
            for (n, r) in s.ranges(doc) {
                let parent = doc.get(n).and_then(|x| x.parent());
                let own = parent.and_then(|p| self.styles.pseudo_style(p, sillar_css::PseudoElement::Selection));
                let c = own.map(|s| util::color(s.resolve_color(&s.background.background_color))).filter(|c| c.a > 0).unwrap_or(c);
                let v = self.layout.range_rects(n, r);
                out.entry(n).or_default().extend(v.into_iter().map(|r| (r, c)));
            }
        }
        (out, inks)
    }
}

impl<'a> Painter<'a> {
    /// Rectangulo en pixeles fisicos ajustado a la rejilla.
    pub fn snap(&self, r: sillar_layout::Rect) -> Rect {
        sillar_engine_paint::snap(self.s, r)
    }

    /// Como [`Self::snap`], sin ajustar.
    pub fn scaled(&self, r: sillar_layout::Rect) -> Rect {
        sillar_engine_paint::scaled(self.s, r)
    }

    /// Grosor de un borde en pixeles enteros, de al menos uno.
    pub fn line(&self, w: f32) -> f32 {
        sillar_engine_paint::line(self.s, w)
    }

    fn matrix(&self, m: &Affine) -> Transform {
        Transform::new(m.a, m.b, m.c, m.d, m.e * self.s, m.f * self.s)
    }

    /// Colores de enlace visitado del elemento. Solo se usan para pintar.
    pub fn visited(&self, n: NodeId) -> Option<VisitedColors> {
        visited(self.v, self.filtered, n)
    }

    /// Las cajas se pintan con lo que hay aqui.
    fn boxes(&mut self) -> Boxes<'_, Source<'_>> {
        Boxes {
            v: scene(self.v),
            doc: self.doc,
            rec: &mut self.rec,
            s: self.s,
            viewport: self.v.env.css_size(),
            mosaics: &mut self.canvas.tiles,
            host: Source { v: self.v, missing: &mut self.missing, filtered: self.filtered },
        }
    }

    fn run(&mut self, keep: &dyn Fn(usize) -> bool) {
        self.run_items(keep);
        controls::paint_overlays(self);
    }

    /// Las ordenes del layout que acepte `keep`.
    fn run_items(&mut self, keep: &dyn Fn(usize) -> bool) {
        let v = self.v;
        // Lo que ya estaba abierto al empezar sigue abierto al acabar.
        let depth = self.rec.depth();
        // Los grupos abiertos que no se emitieron por quedar fuera.
        let mut skipped = 0usize;
        // De cada grupo abierto: el elemento con mascara del que es, si pasa por un filtro, y el
        // alfa de su `clip-path` si no basta un trazado.
        let mut masks: Vec<(Option<&PaintItem>, bool, Option<Cover>)> = Vec::new();
        let island = self.island.clone();
        let mut far = self.canvas.near.skipper(&v.layout, self.s, island.is_none() && self.highlights.is_empty());
        // Lo que `keep` deja fuera son grupos enteros.
        for (at, i) in island.as_ref().map(|i| &*i.1).unwrap_or_else(|| v.layout.paint()).iter().enumerate().filter(|i| keep(i.0)) {
            let opens = matches!(i.kind, PaintKind::PushTransform(_) | PaintKind::PushClip | PaintKind::PushLayer | PaintKind::PushAnchor(_));
            let closes = matches!(i.kind, PaintKind::PopTransform | PaintKind::PopClip | PaintKind::PopLayer | PaintKind::PopAnchor);
            if skipped > 0 {
                skipped = (skipped + usize::from(opens)) - usize::from(closes);
                continue;
            }
            if closes {
                let (mask, filtered, cover) = masks.pop().unwrap_or_default();
                if let Some(m) = mask
                    && let Some(st) = v.layout.paint_style(m)
                {
                    self.boxes().mask(st, m.rect, v.layout.paint_source(m).map(|s| s.0));
                }
                self.filtered -= usize::from(filtered);
                self.rec.pop();
                if let Some(c) = cover {
                    self.boxes().uncover(c);
                }
                continue;
            }
            if opens {
                if self.open(i) {
                    let layer = v.layout.paint_style(i).filter(|_| i.kind == PaintKind::PushLayer);
                    let own = layer.is_some_and(|st| sillar_layout::masked(st) && !mask_is_clip(st));
                    let filtered = layer.is_some_and(|st| !st.effects.filter.is_empty() || !st.effects.backdrop_filter.is_empty());
                    self.filtered += usize::from(filtered);
                    masks.push((own.then_some(i), filtered, self.cover.take()));
                } else {
                    skipped = 1;
                }
                continue;
            }
            if !far.skips(at, |r| self.rec.visible(r)) {
                self.item(i, at);
            }
        }
        self.rec.pop_to(depth);
    }

    /// Abre un recorte, transformacion o capa. `false` si nada de dentro puede verse.
    fn open(&mut self, i: &PaintItem) -> bool {
        match i.kind {
            PaintKind::PushTransform(m) => {
                if m.a * m.d - m.b * m.c == 0.0 {
                    return false;
                }
                self.rec.push_transform(self.matrix(&m));
                true
            }
            PaintKind::PushClip => {
                let Some(st) = self.v.layout.paint_style(i) else { return false };
                let r = self.snap(i.rect);
                let open = i.rect.w > MAX_LEN || i.rect.h > MAX_LEN;
                let radii = if open { Default::default() } else { inner_radii(st, i.rect, self.s) };
                // Un campo de texto recorta su contenido por su cuenta.
                if !self.rec.visible(&r) {
                    return false;
                }
                self.rec.push_clip(r, radii);
                true
            }
            PaintKind::PushLayer => {
                let Some(st) = self.v.layout.paint_style(i) else { return false };
                self.layer(st, i.rect, self.v.layout.paint_source(i).map(|s| s.0))
            }
            PaintKind::PushAnchor(a) => {
                let space = match a {
                    Anchor::Fixed => Space::Fixed,
                    Anchor::Sticky(s) => Space::Sticky(s, self.s),
                    Anchor::Complex => {
                        self.rec.rigid = true;
                        Space::Fixed
                    }
                };
                self.rec.push_space(space);
                true
            }
            _ => true,
        }
    }

    fn layer(&mut self, st: &ComputedStyle, r: sillar_layout::Rect, node: Option<NodeId>) -> bool {
        let e = &st.effects;
        if e.opacity.0 <= 0.0 {
            return false;
        }
        let convert = |list: &[FilterOp], k: f32| {
            let mut filters = Vec::new();
            for f in list.iter().take(32) {
                filters.push(match f {
                    FilterOp::Blur(v) => Filter::Blur(v * k),
                    FilterOp::Brightness(v) => Filter::Brightness(*v),
                    FilterOp::Contrast(v) => Filter::Contrast(*v),
                    FilterOp::Grayscale(v) => Filter::Grayscale(*v),
                    FilterOp::HueRotate(v) => Filter::HueRotate(*v),
                    FilterOp::Invert(v) => Filter::Invert(*v),
                    FilterOp::Opacity(v) => Filter::Opacity(*v),
                    FilterOp::Saturate(v) => Filter::Saturate(*v),
                    FilterOp::Sepia(v) => Filter::Sepia(*v),
                    FilterOp::DropShadow(d) => {
                        Filter::DropShadow { offset: Point::new(d.x * k, d.y * k), blur: d.blur * k, color: util::color(st.resolve_color(&d.color)) }
                    }
                    FilterOp::Url(_) => continue,
                });
            }
            filters
        };
        if mask_is_clip(st) {
            // Sin capa: un video dentro puede seguir componiendose debajo de la pagina.
            let q = self.snap(r);
            self.rec.push_clip(q, outer_radii(st, r, self.s));
            return true;
        }
        // Con un `url()`, cada filtro va en su capa, por dentro de la de la opacidad.
        let referenced = e.filter.iter().any(|f| matches!(f, FilterOp::Url(_)));
        let (filters, stages) = if referenced {
            let shaper = self.v.shared.shaper();
            let at = self.scaled(r);
            let to_device = Transform::translate(at.x, at.y).pre(&Transform::scale(self.s, self.s));
            let styles = Some((&self.v.styles, &self.v.svg_hidden.1));
            let size = (r.w, r.h);
            let stages = svg::stages(
                &e.filter,
                // En las unidades del elemento; se escalan abajo.
                |f| convert(std::slice::from_ref(f), 1.0).pop(),
                |id| match svg::html_filter(self.doc, styles, &shaper, Some(&*self.v.shared), id, size) {
                    svg::Reference::Graph(g) => svg::Reference::Graph(g.mapped(&to_device)),
                    other => other,
                },
            );
            let Some(stages) = stages else { return false };
            (Vec::new(), stages)
        } else {
            (convert(&e.filter, self.s), Vec::new())
        };
        let behind = convert(&e.backdrop_filter, self.s);
        if !behind.is_empty() {
            let q = self.snap(r);
            self.rec.backdrop(q, outer_radii(st, r, self.s), behind);
        }
        let mut blend = blend_mode(e.mix_blend_mode);
        let shown = sillar_layout::clip_rect(st, r);
        if shown.is_some_and(|c| c.w <= 0.0 || c.h <= 0.0) {
            return false;
        }
        // El rectangulo de `clip`, como un trazado mas.
        let Cut { paths, cover } = self
            .boxes()
            .clip_path(st, r, node)
            .unwrap_or_else(|| Cut { paths: shown.map(|c| (Path::rect(self.snap(c)), FillRule::NonZero)).into_iter().collect(), cover: None });
        // Un recorte de alfa envuelve al grupo entero, que entonces se mezcla a traves de el.
        if cover.is_some() {
            self.rec.push_layer(1.0, blend, Vec::new());
            blend = BlendMode::Normal;
        }
        // Una capa se cierra con un solo `pop`: el recorte va dentro de una capa neutra.
        let group = cover.is_some()
            || e.opacity.0 < 1.0
            || blend != BlendMode::Normal
            || !filters.is_empty()
            || referenced
            || e.isolation == Isolation::Isolate
            || sillar_layout::masked(st);
        self.cover = cover;
        let mut paths = paths.into_iter();
        match paths.next() {
            Some((p, rule)) if !group => self.rec.push_clip_path(p, rule),
            first => {
                self.rec.push_layer(e.opacity.0, blend, filters);
                if let Some((p, rule)) = first {
                    self.rec.push_clip_path(p, rule);
                    self.rec.join();
                }
            }
        }
        for (p, rule) in paths {
            self.rec.push_clip_path(p, rule);
            self.rec.join();
        }
        // La capa de fuera es la del ultimo filtro que se aplica; un solo `pop` las cierra todas.
        for stage in stages.into_iter().rev() {
            match stage {
                svg::Stage::Graph(g) => {
                    let at = self.scaled(r);
                    self.rec.push_filter(g, at);
                }
                svg::Stage::Functions(f) => {
                    // Las funciones van en px: se escalan aqui.
                    let f = f.into_iter().map(|f| match f {
                        Filter::Blur(v) => Filter::Blur(v * self.s),
                        Filter::DropShadow { offset, blur, color } => {
                            Filter::DropShadow { offset: Point::new(offset.x * self.s, offset.y * self.s), blur: blur * self.s, color }
                        }
                        other => other,
                    });
                    self.rec.push_layer(1.0, BlendMode::Normal, f.collect());
                }
            }
            self.rec.join();
        }
        true
    }

    fn item(&mut self, i: &PaintItem, at: usize) {
        let l = &self.v.layout;
        let Some(st) = l.paint_style(i) else { return };
        match i.kind {
            PaintKind::Canvas => self.boxes().canvas_background(st, i),
            PaintKind::Box { on_canvas } => {
                let r = self.snap(i.rect);
                if !self.rec.visible(&reach(st, r, self.s)) {
                    return;
                }
                let node = l.paint_source(i);
                let control = node.filter(|(_, p)| *p == Part::Element).and_then(|(n, _)| Some((n, self.v.shared.forms.borrow().kind(n)?)));
                if let Some((n, k)) = control
                    && controls::paint_box(self, n, k, st, r)
                {
                    return;
                }
                let clip_text = st.background.background_clip.contains(&BgBox::Text);
                let letters = clip_text.then(|| self.letters(at));
                self.boxes().decorate(st, i.rect, node.map(|n| n.0), [true; 4], on_canvas, letters);
            }
            PaintKind::InlineBox { open, close } => {
                let r = self.snap(i.rect);
                if self.rec.visible(&reach(st, r, self.s)) {
                    let clip_text = st.background.background_clip.contains(&BgBox::Text);
                    let letters = clip_text.then(|| self.letters(at));
                    let ends = if l.turned(i) { [open, true, close, true] } else { [true, close, true, open] };
                    self.boxes().decorate(st, i.rect, l.paint_source(i).map(|n| n.0), ends, false, letters);
                    // El layout solo anuncia los contornos de las cajas de bloque.
                    self.boxes().outline(i, st);
                }
            }
            PaintKind::Text => self.text(i, st),
            PaintKind::Extra { hyphen } => self.extra(i, st, hyphen),
            PaintKind::Replaced => {
                if self.rec.visible(&self.scaled(i.rect)) {
                    self.replaced(i, st);
                }
            }
            PaintKind::Symbol => self.symbol(i, st),
            PaintKind::CollapsedBorders => {
                if self.rec.visible(&self.snap(i.rect).inflate(16.0, 16.0)) {
                    self.boxes().collapsed(i);
                }
            }
            PaintKind::ColumnRules => {
                for r in l.gap_rules(i) {
                    let mut q = self.snap(r.rect);
                    let width = self.line(if r.upright { r.rect.w } else { r.rect.h });
                    if r.upright {
                        q.w = width;
                    } else {
                        q.h = width;
                    }
                    let color = util::color(st.resolve_color(&r.color));
                    if r.style == BorderStyle::Solid {
                        self.rec.rect(q, color);
                    } else {
                        // Como un borde de un solo lado; `inset` y `outset`, como en tablas.
                        let style = match r.style {
                            BorderStyle::Inset => BorderStyle::Ridge,
                            BorderStyle::Outset => BorderStyle::Groove,
                            other => other,
                        };
                        let side = BorderSide { width, color, style: sillar_engine_paint::border_style(style) };
                        let none = BorderSide { width: 0.0, ..side };
                        let sides = if r.upright { [none, none, none, side] } else { [side, none, none, none] };
                        self.rec.border(q, Radii::default(), sides);
                    }
                }
            }
            PaintKind::Scrollbars => {
                if let Some((n, _)) = l.paint_source(i) {
                    controls::paint_scrollbars(self, n, i.rect, st);
                }
            }
            PaintKind::Outline => self.boxes().outline(i, st),
            _ => {}
        }
    }

    /// Contorno de las letras que pinta la caja que empieza en la posicion `at` de la lista.
    fn letters(&self, at: usize) -> Path {
        let l = &self.v.layout;
        let items = self.island.as_ref().map(|i| &*i.1).unwrap_or_else(|| l.paint());
        let owner = l.paint_source(&items[at]).map(|n| n.0);
        let mut out = Path::new();
        let mut depth = 0i32;
        for i in &items[at + 1..] {
            match i.kind {
                PaintKind::PushTransform(_) | PaintKind::PushClip | PaintKind::PushLayer | PaintKind::PushAnchor(_) => depth += 1,
                PaintKind::PopTransform | PaintKind::PopClip | PaintKind::PopLayer | PaintKind::PopAnchor => depth -= 1,
                PaintKind::Text if out.points.len() < 1 << 18 => {
                    let inside = l.paint_source(i).is_some_and(|(n, _)| Some(n) == owner || self.doc.ancestors(n).any(|a| Some(a) == owner));
                    if inside {
                        self.outline_run(i, &mut out);
                    }
                }
                _ => {}
            }
            if depth < 0 {
                break;
            }
        }
        out
    }

    // --- Imagenes ---

    /// Bitmap de una imagen para dibujarla entera en un hueco de ese tamano.
    pub fn bitmap(&self, key: &str, w: f32, h: f32) -> Option<Arc<Bitmap>> {
        self.v.shared.images.borrow_mut().bitmap(key, w, h)
    }

    /// Imagen de una hoja de estilo: (clave, tamano natural), si ya esta lista.
    pub fn style_image(&mut self, u: &UrlRef) -> Option<(Rc<str>, svg::SvgSize)> {
        style_image(self.v, &mut self.missing, u)
    }

    fn replaced(&mut self, i: &PaintItem, st: &ComputedStyle) {
        let Some((n, part)) = self.v.layout.paint_source(i) else { return };
        let shared = self.v.shared.clone();
        if part != Part::Element {
            // Imagen generada: `content: url()` o `list-style-image` (su caja dice cual en `content`).
            let url = match &st.misc.content {
                Content::Items(items) => items.iter().find_map(|c| match c {
                    ContentItem::Image(Image::Url(u)) => Some(u.clone()),
                    _ => None,
                }),
                _ => None,
            };
            if let Some((key, _)) = url.and_then(|u| self.style_image(&u)) {
                let r = self.snap(i.rect);
                if let Some(b) = self.bitmap(&key, r.w, r.h) {
                    self.rec.image(&b, whole(&b), r, quality(st));
                }
            }
            return;
        }
        let Some(e) = self.doc.element(n) else { return };
        if e.namespace == Namespace::Svg {
            return self.inline_svg(n, i.rect);
        }
        // Dentro de un `<foreignObject>` no hay video ni otros documentos: van en capas aparte.
        if self.island.is_some() && ["video", "iframe", "frame", "object", "embed"].iter().any(|t| e.is_html(t)) {
            return;
        }
        let kind = shared.forms.borrow().kind(n);
        if let Some(k) = kind.filter(|k| *k != Kind::ImageButton) {
            return controls::paint_content(self, n, k, st, i.rect);
        }
        if e.is_html("video") && self.video(n, i, st) {
            return;
        }
        if e.is_html("canvas") {
            // La imagen de un lienzo WebGL la pone el anfitrion por debajo, por un hueco (si tiene
            // alfa, sobre el color liso que haya debajo: ver `Recorder::gl_hole`).
            let layer = shared.gl_layers.borrow().get(&n).copied().filter(|_| self.v.env.gl_overlay && self.island.is_none());
            if let Some(l) = layer {
                let natural = sillar_layout::NaturalSize::fixed(l.width as f32, l.height as f32);
                let (dest, frame, radii) = self.fit(natural, i, st);
                if self.rec.gl_hole(l.ctx, l.opaque, dest, frame, radii) {
                    return;
                }
                // Aqui no cabe un hueco: el lienzo entregara su imagen; mientras, la que hubiera.
                let mut refused = self.v.shared.gl_refused.borrow_mut();
                if !refused.contains(&n) {
                    refused.push(n);
                }
            }
            let shared = &self.v.shared;
            let img = shared.canvases.borrow().get(&n).cloned();
            if let Some(img) = img {
                let natural = sillar_layout::NaturalSize::fixed(img.width as f32, img.height as f32);
                self.fitted(|_, _, _| Some(img.clone()), natural, i, st, quality(st));
            }
            return;
        }
        if e.is_html("audio") {
            return mediaui::paint(self, n, st, i.rect, false);
        }
        match shared.node_image(n) {
            Some((image, Status::Ready, size)) => self.object(&image.key, size, i, st),
            Some((_, Status::Loading, _)) => {}
            _ if e.is_html("img") => {
                if e.attr("alt").is_some() || shared.broken_picture(self.doc, n) {
                    controls::paint_broken(self, i.rect, st, e.attr("alt"));
                }
            }
            _ if e.is_html("progress") || e.is_html("meter") => controls::paint_meter(self, n, i.rect, st),
            // El contenido de un marco lo pinta su propio documento: aqui solo va el hueco.
            // Salvo el de un documento en blanco, que se copia debajo (lo que va tras el hueco lo tapa).
            _ if crate::frames::is_frame(e) => {
                blankframe::paint(self, n, i, st);
                // Al que es inerte (un modal delante, `inert`) o lleva `pointer-events: none` el
                // raton no llega, tape o no algo pintado su hueco.
                let input = st.inherited.pointer_events != PointerEvents::None && !self.doc.is_inert(n, self.v.modal_dialog(self.doc));
                let zoom = (st.zoom_factor() * 1000.0).round() as u32;
                self.rec.frame_slot(crate::frames::key(n), &self.snap(i.rect), input, content_radii(st, i.rect, self.s), zoom);
            }
            _ => {}
        }
    }

    /// Fotograma actual de un video y sus controles. `false` si toca el `poster` (o nada).
    fn video(&mut self, n: NodeId, i: &PaintItem, st: &ComputedStyle) -> bool {
        let shared = &self.v.shared;
        let (size, poster) = {
            let g = shared.media.borrow();
            (g.size(n), g.get(n).is_none_or(|m| m.shows_poster()))
        };
        let has_poster = matches!(shared.node_image(n), Some((_, Status::Ready, _)));
        let mut done = false;
        if let Some((w, h)) = size.filter(|_| !(poster && has_poster)) {
            let natural = sillar_layout::NaturalSize::fixed(w as f32, h as f32);
            let (dest, frame, radii) = self.fit(natural, i, st);
            // Mejor un hueco que el anfitrion rellena sin pasar por la pagina; si no, la imagen.
            let player = shared.media.borrow().overlay_player(n).filter(|_| self.v.env.video_overlay);
            let holed = player.is_some_and(|p| self.rec.hole(p, dest, frame, radii));
            // En el papel no hay huecos, y lo de pantalla no se entera.
            if !self.v.printing {
                shared.media.borrow_mut().set_overlay(n, holed);
            }
            if !holed {
                self.fitted(|p, w, _| p.v.shared.media.borrow_mut().picture(n, w), natural, i, st, ImageQuality::Low);
            }
            done = true;
        }
        let full = self.v.fullscreen_element() == Some(n);
        if done {
            self.cues(n, i, st, full);
        }
        if self.media_controls(n, full) {
            if !done
                && has_poster
                && let Some((image, _, size)) = shared.node_image(n)
            {
                self.object(&image.key, size, i, st);
            }
            mediaui::paint(self, n, st, i.rect, full);
            done = true;
        }
        done
    }

    fn media_controls(&self, n: NodeId, full: bool) -> bool {
        let wanted = self.v.shared.media.borrow().get(n).and_then(|m| m.controls);
        mediaui::has_controls(self.doc, n, full, wanted)
    }

    /// Los subtitulos sobre la imagen del video, por encima de sus controles si se ven.
    fn cues(&mut self, n: NodeId, i: &PaintItem, st: &ComputedStyle, full: bool) {
        let shared = &self.v.shared;
        let (cues, size) = {
            let g = shared.media.borrow();
            let cues = g.get(n).map(|m| m.cues.clone()).unwrap_or_default();
            (cues, g.size(n))
        };
        let Some((w, h)) = size.filter(|_| !cues.is_empty()) else { return };
        let natural = sillar_layout::NaturalSize::fixed(w as f32, h as f32);
        let (dest, frame, _) = self.fit(natural, i, st);
        let seen = dest.intersect(&frame);
        let s = self.s;
        let mut area = sillar_layout::Rect::new(seen.x / s, seen.y / s, seen.w / s, seen.h / s);
        if self.media_controls(n, full) && mediaui::controls_shown(self, n) {
            area.h = (area.h - mediaui::BAR).max(0.0);
        }
        crate::cues::paint(self, n, st, area, &cues);
    }

    /// Imagen con `object-fit` y `object-position`, recortada al hueco.
    fn object(&mut self, key: &str, size: Option<sillar_layout::NaturalSize>, i: &PaintItem, st: &ComputedStyle) {
        let Some(size) = size else { return };
        self.fitted(|p, w, h| p.bitmap(key, w, h), size, i, st, quality(st));
    }

    /// Coloca en el hueco la imagen que da `get` para un ancho y alto en pixeles.
    fn fitted(
        &mut self,
        get: impl FnOnce(&Self, f32, f32) -> Option<Arc<Bitmap>>,
        size: sillar_layout::NaturalSize,
        i: &PaintItem,
        st: &ComputedStyle,
        quality: ImageQuality,
    ) {
        let (dest, frame, radii) = self.fit(size, i, st);
        let Some(b) = get(self, dest.w, dest.h) else { return };
        let over = dest.x < frame.x - 0.5 || dest.y < frame.y - 0.5 || dest.right() > frame.right() + 0.5 || dest.bottom() > frame.bottom() + 0.5;
        let clip = over || !radii.is_zero();
        if clip {
            self.rec.push_clip(frame, radii);
        }
        self.rec.image(&b, whole(&b), dest, quality);
        if clip {
            self.rec.pop();
        }
    }

    /// Donde va un contenido de ese tamano natural segun `object-fit` y `object-position`, la
    /// caja que lo recorta y sus radios, en pixeles.
    fn fit(&self, size: sillar_layout::NaturalSize, i: &PaintItem, st: &ComputedStyle) -> (Rect, Rect, sillar_compose::Corners) {
        let (bw, bh) = (i.rect.w, i.rect.h);
        let ratio = size.ratio();
        let natural = (size.width.unwrap_or(bw), size.height.unwrap_or(bh));
        let fit = |cover: bool| match ratio {
            Some(r) if (bw / bh > r) != cover => (bh * r, bh),
            Some(r) => (bw, bw / r),
            None => (bw, bh),
        };
        let (w, h) = match st.layout.object_fit {
            ObjectFit::Fill => (bw, bh),
            ObjectFit::Contain => fit(false),
            ObjectFit::Cover => fit(true),
            ObjectFit::None => natural,
            ObjectFit::ScaleDown => {
                let c = fit(false);
                if natural.0 < c.0 { natural } else { c }
            }
        };
        let p = &st.layout.object_position;
        let (x, y) = (i.rect.x + p.x.resolve(bw - w), i.rect.y + p.y.resolve(bh - h));
        // Los radios del elemento recortan tambien su contenido.
        (self.snap(sillar_layout::Rect::new(x, y, w, h)), self.snap(i.rect), content_radii(st, i.rect, self.s))
    }

    /// El HTML de cada `<foreignObject>` del `<svg>` `n`, pintado en sus coordenadas (px CSS):
    /// `sillar-svg` lo pone en su sitio.
    fn foreign(&mut self, n: NodeId) -> HashMap<NodeId, Arc<DisplayList>> {
        let mut out = HashMap::new();
        if !self.v.layout.has_islands() {
            return out;
        }
        for fo in sillar_svg::foreign_objects(self.doc, n) {
            let items = self.v.layout.paint_island(fo);
            if items.is_empty() {
                continue;
            }
            let all = Rect::new(-FAR, -FAR, 2.0 * FAR, 2.0 * FAR);
            let rec = std::mem::replace(&mut self.rec, Recorder::new(all, all, Color::TRANSPARENT));
            let (s, island) = (std::mem::replace(&mut self.s, 1.0), self.island.replace((fo, items.into())));
            // Como sin visitar: la lista puede acabar pasando por un filtro del `<svg>`.
            self.filtered += 1;
            self.run_items(&|_| true);
            self.filtered -= 1;
            (self.s, self.island) = (s, island);
            out.insert(fo, std::mem::replace(&mut self.rec, rec).finish().list);
        }
        out
    }

    fn inline_svg(&mut self, n: NodeId, r: sillar_layout::Rect) {
        self.v.smil.painted(n);
        let key = (self.v.style_gen, self.doc.version(), self.v.smil.generation(n));
        let dest = self.scaled(r);
        let st = self.v.styles.style(n);
        // Con `zoom` el lienzo mide sin el y se escala entero.
        let k = st.as_ref().map_or(1.0, |s| s.zoom_factor());
        let s = self.s * k;
        let shape = (r.w.to_bits(), r.h.to_bits(), s.to_bits(), self.v.env.dark);
        // Uno ya convertido, sin imagenes, que recorta a su caja y queda fuera de lo que se graba
        // no hace falta ni mirarlo: se comprobara cuando vuelva a la vista.
        let cut = |o| o != Overflow::Visible;
        if st.is_some_and(|s| cut(s.layout.overflow_x) && cut(s.layout.overflow_y))
            && self.canvas.vectors.get(&n).is_some_and(|c| c.deps.is_some())
            && !self.rec.visible(&dest)
        {
            return;
        }
        // El HTML de dentro puede cambiar sin que cambie el documento: se vuelve a pintar y solo se
        // convierte si sale distinto.
        let foreign = self.foreign(n);
        let same_inside = |old: &Foreign| old.len() == foreign.len() && old.iter().all(|(n, a)| foreign.get(n).is_some_and(|b| same(a, b)));
        let (v, doc) = (self.v, self.doc);
        let cached = self.canvas.vectors.get_mut(&n).filter(|c| c.shape == shape && same_inside(&c.foreign)).and_then(|c| {
            if c.key != key {
                // Las animaciones SMIL escriben valores sin tocar el documento ni los estilos.
                let since = c.key.1;
                if v.smil.any() || c.key.2 != key.2 || !c.deps.as_mut()?.hold(v, doc, n, since) {
                    return None;
                }
                c.key = key;
            }
            Some(c.list.clone())
        });
        let list = cached.unwrap_or_else(|| {
            let shaper = self.v.shared.shaper();
            let mut pics = svg::Pictures { zoom: s, foreign: foreign.clone(), ..Default::default() };
            self.canvas.converted += 1;
            let l =
                Arc::new(svg::render(self.doc, Some((&self.v.styles, &self.v.svg_hidden.1)), &shaper, n, (r.w / k, r.h / k), Some(&*self.v.shared), &mut pics));
            // Con imagenes puede cambiar sin que cambie el documento (otro fotograma, pixeles que
            // llegan): se convierte en cada fotograma, que ademas dice que siguen a la vista.
            let deps = if pics.used || pics.untracked { None } else { Deps::of(self.v, self.doc, n, pics.refs) };
            let key = if pics.used { (u64::MAX, u64::MAX, u64::MAX) } else { key };
            let old = self.canvas.vectors.remove(&n);
            // Si sale igual, se conserva la anterior para no repintarla.
            let kept = match old {
                Some(o) if o.shape == shape && same(&o.list, &l) => o.list,
                _ => l,
            };
            self.canvas.vectors.insert(n, Vector { key, shape, list: kept.clone(), foreign, deps });
            kept
        });
        if !list.items.is_empty() {
            self.rec.embed(&list, dest, (s, s), Arc::as_ptr(&list) as usize as u64);
        }
    }

    // --- Detalles ---

    fn symbol(&mut self, i: &PaintItem, st: &ComputedStyle) {
        let r = self.scaled(i.rect);
        if !self.rec.visible(&r) {
            return;
        }
        let c = util::color(st.resolve_color(&st.text.color));
        let name = match &st.inherited.list_style_type {
            ListStyleType::Named(n) => n.0.clone(),
            _ => "disc".into(),
        };
        // Como en Chrome: un punto de `ancho - 2` a media altura del ascenso.
        let d = (i.rect.w - 2.0).max(1.0);
        let b = sillar_layout::Rect::new(i.rect.x + 1.0, i.rect.y + (i.rect.h / 2.0).floor(), d, d);
        let r = self.scaled(b);
        let mid = Point::new(r.x + r.w / 2.0, r.y + r.h / 2.0);
        match &*name {
            "square" => self.rec.rect(self.snap(b), c),
            "circle" => {
                let w = self.s.max(1.0);
                let p = Path::ellipse(mid, (r.w - w) / 2.0, (r.h - w) / 2.0);
                self.rec.stroke_path(p, sillar_gfx::Stroke { width: w, ..Default::default() }, c);
            }
            _ => self.rec.fill_path(Path::ellipse(mid, r.w / 2.0, r.h / 2.0), FillRule::NonZero, c),
        }
    }
}

/// Los estilos y el layout de la vista, para pintar sus cajas.
fn scene(v: &View) -> Scene<'_> {
    Scene { layout: &v.layout, styles: &v.styles, svg_hidden: &v.svg_hidden.1, style_gen: v.style_gen }
}

/// Si el punto `p` de la pintura cae donde deja ver el `clip-path` de la caja de `i`.
pub(crate) fn within(v: &View, doc: &Document, i: &PaintItem, p: (f32, f32)) -> bool {
    sillar_engine_paint::within(&scene(v), &v.shared.shaper(), doc, i, p)
}

/// Lo que las cajas piden a la pagina mientras se pintan.
struct Source<'a> {
    v: &'a View,
    missing: &'a mut Vec<Rc<str>>,
    filtered: usize,
}

impl sillar_engine_paint::Host for Source<'_> {
    fn style_image(&mut self, u: &UrlRef) -> Option<(Rc<str>, svg::SvgSize)> {
        style_image(self.v, self.missing, u)
    }

    fn bitmap(&mut self, key: &str, w: f32, h: f32) -> Option<Arc<Bitmap>> {
        self.v.shared.images.borrow_mut().bitmap(key, w, h)
    }

    fn visited(&self, n: NodeId) -> Option<VisitedColors> {
        visited(self.v, self.filtered, n)
    }

    fn shaper(&self) -> Rc<sillar_text::TextShaper> {
        self.v.shared.shaper()
    }

    fn resources(&self) -> &dyn sillar_svg::Resources {
        &*self.v.shared
    }
}

fn visited(v: &View, filtered: usize, n: NodeId) -> Option<VisitedColors> {
    // Dentro de un filtro, como si no se hubiera visitado: lo que tarda el filtro no debe poder
    // decir de que color era.
    if filtered > 0 || v.ui.visited.is_empty() { None } else { v.styles.visited_colors(n) }
}

/// Imagen de una hoja de estilo, si ya esta lista; la que no se ha pedido se apunta en `missing`.
fn style_image(v: &View, missing: &mut Vec<Rc<str>>, u: &UrlRef) -> Option<(Rc<str>, svg::SvgSize)> {
    let key = v.shared.resolve(u)?;
    let info = v.shared.images.borrow().info(&key);
    match info {
        None => {
            missing.push(key);
            None
        }
        Some((Status::Ready, Some(s))) => Some((key, s)),
        _ => None,
    }
}
