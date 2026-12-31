//! Layout: bloque, linea, flex, grid y tablas.
//!
//! Recorrido habitual del integrador:
//! 1. [`Layout::new`] con el [`TextShaper`] y quien conoce el tamano del contenido
//!    reemplazado ([`ReplacedContent`]).
//! 2. Tras cada cambio del DOM, el aviso correspondiente ([`Layout::node_changed`]...) y,
//!    despues de `StyleEngine::restyle`, [`Layout::update`].
//! 3. Consultas de geometria, orden de pintado y deteccion de punteria sobre el resultado.
//!
//! El desplazamiento no exige volver a colocar nada: se guarda aparte
//! ([`Layout::set_scroll`]) y lo aplican las consultas y la pintura.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod anchor;
mod anchor_scroll;
mod areas;
pub use areas::{Area, Piece};
mod position_try;
pub use anchor::depends_on_placement;
mod backface;
mod block;
mod borders;
mod calc_size;
mod caret;
mod classify;
mod engine;
mod flex;
mod float_index;
mod float_shape;
mod fragment;
mod gaps;
mod generated;
mod geom;
mod grid;
mod grid_place;
mod inline;
mod into_view;
mod islands;
mod letter;
pub mod limits;
mod lines;
mod motion;
mod multicol;
mod paginate;
mod paint;
mod positioned;
mod query;
mod reshape;
mod snap;
mod table;
mod text;
mod tree;
mod vertical;
mod view_subject;
mod visibility;

pub use caret::TextPosition;
pub use engine::LayoutStats;
pub use float_shape::AlphaMask;
pub use fragment::{CollapsedEdge, Frag, ItemKind, Line, LineItem, Lines, Link};
pub use geom::{Affine, MAX_LEN, Rect, Sides};
pub use into_view::{Align, into_view};
pub use islands::Island;
pub use paginate::PageSlice;
pub use paint::{Anchor, GlyphPos, GlyphRun, PaintItem, PaintKind, box_transform, clip_rect, masked};
pub use query::{Hit, ScrollMetrics, Sticky, StickyAxis};
pub use text::{FontRef, ShaperMetrics, font_query, text_style};
pub use tree::Part;
pub use view_subject::ViewSubject;

use engine::Engine;
use fragment::Store;
use query::Geometry;
use sillar_css::values::UrlRef;
use sillar_css::{ComputedStyle, StyleEngine};
use sillar_dom::{Document, NodeId, QuirksMode};
use sillar_text::TextShaper;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use text::TextCtx;
use tree::{NONE, Tree};

/// Tamano natural del contenido de un elemento reemplazado, en px CSS.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct NaturalSize {
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// Proporcion ancho/alto, si no se deduce de las medidas (SVG con `viewBox`).
    pub aspect_ratio: Option<f32>,
    /// El ancho y el alto son independientes (controles de formulario, `<iframe>`).
    pub no_ratio: bool,
    /// Linea base desde el borde superior del contenido.
    pub baseline: Option<f32>,
    /// El contenido va centrado en el alto, como el texto de un campo o de un desplegable: la
    /// linea base baja (o sube) con el cuando la caja no mide `height`.
    pub centered: bool,
}

impl NaturalSize {
    /// Contenido con medidas y proporcion propias, como una imagen.
    pub fn fixed(width: f32, height: f32) -> Self {
        Self { width: Some(width), height: Some(height), ..Self::default() }
    }

    /// Contenido sin proporcion, como un control de formulario.
    pub fn control(width: f32, height: f32, baseline: Option<f32>) -> Self {
        Self { no_ratio: true, baseline, ..Self::fixed(width, height) }
    }

    /// Las mismas medidas en una caja con ese `zoom`.
    pub fn zoomed(self, k: f32) -> Self {
        let by = |v: Option<f32>| v.map(|v| v * k);
        Self { width: by(self.width), height: by(self.height), baseline: by(self.baseline), ..self }
    }

    pub fn ratio(&self) -> Option<f32> {
        if self.no_ratio {
            return None;
        }
        let own = match (self.width, self.height) {
            (Some(w), Some(h)) => Some(w / h),
            _ => None,
        };
        self.aspect_ratio.or(own).filter(|r| r.is_finite() && *r > 0.0)
    }
}

/// Alto del contenido de un elemento reemplazado segun su ancho.
pub type WrappedHeight = Rc<dyn Fn(f32) -> f32>;

/// Texto que el navegador pone por su cuenta en una pagina.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DefaultText {
    /// El de un `<input type=submit>` sin `value`.
    Submit,
    /// El de un `<input type=reset>` sin `value`.
    Reset,
    /// El del `<summary>` de un `<details>` que no tiene uno.
    Summary,
}

/// Lo implementa el integrador, que conoce imagenes, controles, `<canvas>` e `<iframe>`.
pub trait ReplacedContent {
    /// Ese texto en el idioma del navegador.
    fn default_text(&self, what: DefaultText) -> &'static str {
        match what {
            DefaultText::Submit => "Submit",
            DefaultText::Reset => "Reset",
            DefaultText::Summary => "Details",
        }
    }

    /// Tamano natural del elemento. `None` si se comporta como uno corriente (por ejemplo,
    /// un `<object>` que muestra su contenido alternativo). Cuando cambie, hay que avisar con
    /// [`Layout::node_changed`].
    fn natural_size(&self, doc: &Document, node: NodeId, style: &ComputedStyle) -> Option<NaturalSize>;

    /// Con `field-sizing: content`, el tamano que pide lo que el control tiene y, si reparte su
    /// texto en lineas, su alto para cada ancho. `hint` es el estilo de su `::placeholder`. `None`
    /// si no es un control de esos: vale [`ReplacedContent::natural_size`].
    fn content_size(
        &self,
        _doc: &Document,
        _node: NodeId,
        _style: &ComputedStyle,
        _hint: Option<&ComputedStyle>,
    ) -> Option<(NaturalSize, Option<WrappedHeight>)> {
        None
    }

    /// Los descendientes de un elemento reemplazado que se colocan como raices aparte dentro de
    /// el, en orden: ver [`Layout::islands`].
    fn islands(&self, _doc: &Document, _node: NodeId) -> Vec<NodeId> {
        Vec::new()
    }

    /// Tamano de una imagen de `content` o `list-style-image`; `None` si no esta disponible.
    fn image_size(&self, _url: &UrlRef) -> Option<NaturalSize> {
        None
    }

    /// El alfa de la imagen o el degradado del `shape-outside` de `style`, para una caja de
    /// contenido de `width` por `height`. `None` si aun no esta o no se puede leer (otro origen sin
    /// CORS): la forma no se aplica. Cuando cambie, hay que avisar con [`Layout::images_changed`].
    fn shape_mask(&self, _style: &ComputedStyle, _width: u32, _height: u32) -> Option<Rc<AlphaMask>> {
        None
    }
}

/// Que se sabe de los estilos desde la ultima pasada.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StyleChange {
    /// `restyle` no recalculo ningun elemento.
    None,
    /// Alguno pudo cambiar: se comparan todos con los de la pasada anterior.
    Unknown,
}

impl From<sillar_css::RestyleStats> for StyleChange {
    fn from(s: sillar_css::RestyleStats) -> Self {
        if s.elements == 0 { Self::None } else { Self::Unknown }
    }
}

/// Ocupacion aproximada de memoria.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUsage {
    pub boxes: usize,
    /// Arbol de cajas, con el texto preparado y los glifos.
    pub box_bytes: usize,
    pub fragments: usize,
    pub fragment_bytes: usize,
}

pub struct Layout {
    tree: Tree,
    store: Store,
    text: TextCtx,
    replaced: Rc<dyn ReplacedContent>,
    viewport: (f32, f32),
    bar: f32,
    quirks: bool,
    line_quirks: bool,
    /// Fragmento del viewport.
    root: u32,
    scroll: HashMap<NodeId, (f32, f32)>,
    root_scroll: (f32, f32),
    /// Elementos a los que estan ajustados los contenedores con `scroll-snap`.
    snapped: HashMap<NodeId, snap::Snapped>,
    aims: HashMap<NodeId, snap::Aim>,
    aimed: Vec<NodeId>,
    snap_scrolled: Vec<NodeId>,
    /// El desplazamiento de cada caja anclada ya calculado; `None`, calculandose.
    shifts: RefCell<HashMap<u32, Option<(f32, f32)>>>,
    /// Ver [`Layout::anchors_pending`].
    scrolled: bool,
    geometry: OnceCell<Geometry>,
    /// La de una sola consulta: ver `Layout::geo_for`.
    partial: OnceCell<Geometry>,
    painted: OnceCell<paint::Listed>,
    /// La lista que habia antes de desplazar algo, para ponerla al dia cuando se pida.
    moved: Cell<Option<paint::Listed>>,
    /// Listas hechas recorriendo el arbol.
    built: Cell<u64>,
    /// Lo que comparten las listas de pintado de una misma geometria.
    prepared: OnceCell<paint::Prepared>,
    /// Listas de pintado hechas.
    lists: Cell<u64>,
    /// Fragmentos recorridos al preparar listas de pintado.
    visited: Cell<u64>,
    /// Lo que midio la ultima lista de pintado, para pedir la siguiente de una vez.
    listed: Cell<usize>,
    container_sizes: HashMap<NodeId, (f32, f32)>,
    stale: bool,
    /// Ultima pasada de estilos revisada (`StyleEngine::restyle_generation`).
    style_generation: u64,
}

impl Layout {
    pub fn new(shaper: Rc<TextShaper>, replaced: Rc<dyn ReplacedContent>) -> Self {
        Self {
            tree: Tree::new(),
            store: Store::default(),
            text: TextCtx::new(shaper),
            replaced,
            viewport: (1280.0, 720.0),
            bar: 15.0,
            quirks: false,
            line_quirks: false,
            root: NONE,
            scroll: HashMap::new(),
            root_scroll: (0.0, 0.0),
            snapped: HashMap::new(),
            aims: HashMap::new(),
            aimed: Vec::new(),
            snap_scrolled: Vec::new(),
            shifts: RefCell::default(),
            scrolled: false,
            geometry: OnceCell::new(),
            partial: OnceCell::new(),
            painted: OnceCell::new(),
            moved: Cell::new(None),
            built: Cell::new(0),
            prepared: OnceCell::new(),
            lists: Cell::new(0),
            visited: Cell::new(0),
            listed: Cell::new(0),
            container_sizes: HashMap::new(),
            stale: true,
            style_generation: 0,
        }
    }

    /// Tamano del viewport, con las barras de desplazamiento incluidas.
    pub fn set_viewport(&mut self, width: f32, height: f32) {
        let v = (geom::snap(width).max(0.0), geom::snap(height).max(0.0));
        if v != self.viewport {
            self.viewport = v;
            self.stale = true;
        }
    }

    /// Ancho de las barras de desplazamiento clasicas; 0 si flotan sobre el contenido.
    pub fn set_scrollbar_width(&mut self, width: f32) {
        if width != self.bar {
            self.bar = width.clamp(0.0, 100.0);
            self.tree.clear_caches();
            self.stale = true;
        }
    }

    /// `overflow` del viewport (x, y), el de la raiz o el `<body>` tras el ultimo layout.
    pub fn viewport_overflow(&self) -> (sillar_css::values::Overflow, sillar_css::values::Overflow) {
        self.tree.viewport_overflow
    }

    /// Sin barras ni desplazamiento del usuario en el viewport, como con `overflow: hidden`
    /// (el `scrolling="no"` del `<iframe>` que contiene el documento).
    pub fn set_viewport_scrollable(&mut self, scrollable: bool) {
        if self.tree.viewport_hidden == scrollable {
            self.tree.viewport_hidden = !scrollable;
            self.tree.mark_all();
            self.tree.clear_caches();
            self.stale = true;
        }
    }

    // --- Avisos ---

    /// Cambio el texto de un nodo, un atributo que afecta a su caja (`start`, `value`, `span`,
    /// `colspan`...) o el tamano de su contenido reemplazado.
    pub fn node_changed(&mut self, doc: &Document, node: NodeId) {
        self.tree.mark(doc, node);
    }

    /// Llego (o fallo) una imagen. `true` si hay que volver a colocar: alguna forma sale de una, o la
    /// esperaba un `content` o una vineta.
    pub fn images_changed(&mut self, doc: &Document, repl: &dyn ReplacedContent) -> bool {
        let arrived: Vec<_> = self.tree.awaited_images.extract_if(|(_, u)| repl.image_size(u).is_some()).map(|(n, _)| n).collect();
        for &n in arrived.iter().filter(|&&n| doc.get(n).is_some()) {
            self.tree.mark(doc, n);
            self.stale = true;
        }
        if self.tree.image_shapes {
            self.tree.shapes.clear();
            self.tree.clear_caches();
            self.stale = true;
        }
        self.tree.image_shapes || !arrived.is_empty()
    }

    /// Se insertaron, quitaron o movieron hijos de `parent`.
    pub fn children_changed(&mut self, doc: &Document, parent: NodeId) {
        self.tree.mark(doc, parent);
    }

    /// Olvida todo: hojas de fuentes nuevas, cambio de documento...
    pub fn invalidate_all(&mut self) {
        self.tree.mark_all();
        self.text.forget_styles();
        self.stale = true;
        self.style_generation = 0;
    }

    /// El elemento que invoco el popover `node`, que es su ancla implicita; `None` al cerrarlo.
    pub fn set_implicit_anchor(&mut self, doc: &Document, node: NodeId, invoker: Option<NodeId>) {
        let old = match invoker {
            Some(i) => self.tree.implicit.insert(node, i),
            None => self.tree.implicit.remove(&node),
        };
        if old != invoker {
            self.tree.mark(doc, node);
        }
    }

    // --- Calculo ---

    /// Pone al dia el layout. `styles` debe estar recalculado para el estado actual de `doc`.
    pub fn update(&mut self, doc: &Document, styles: &StyleEngine, change: StyleChange) -> LayoutStats {
        let mut compared = 0;
        if change == StyleChange::Unknown {
            // Si `sillar-css` sabe que elementos recalculo desde la ultima revision, basta con
            // mirar esos, aunque haya hecho varias pasadas (la de las animaciones va detras de la
            // otra); si no, se comparan todos.
            let only = styles.restyled_after(self.style_generation);
            compared = self.tree.scan_styles(doc, styles, only.as_deref());
            self.style_generation = styles.restyle_generation();
            // Aunque solo cambie la pintura, el apilamiento puede ser otro. Lo que ademas rehace
            // cajas olvida la lista mas abajo.
            if std::mem::take(&mut self.tree.relist) {
                self.forget_paint();
            }
        }
        self.stale |= std::mem::take(&mut self.tree.resized);
        let reshaped = std::mem::take(&mut self.tree.reshaped);
        if !reshaped.is_empty() && (self.tree.is_dirty() || self.stale || !self.reshape(doc, &reshaped)) {
            for (node, _) in &reshaped {
                self.tree.mark(doc, *node);
            }
        }
        if std::mem::take(&mut self.scrolled) {
            self.retry_anchored(doc);
        }
        let quirks = doc.quirks_mode == QuirksMode::Quirks;
        let line_quirks = doc.quirks_mode != QuirksMode::NoQuirks;
        if (quirks, line_quirks) != (self.quirks, self.line_quirks) {
            (self.quirks, self.line_quirks) = (quirks, line_quirks);
            self.tree.mark_all();
        }
        // Un camino de `url()` puede cambiar sin que cambie el estilo de quien lo usa.
        let moved = !self.tree.is_dirty() && !self.stale && self.tree.paths_moved(doc);
        if !self.tree.is_dirty() && !self.stale && !moved && self.root != NONE {
            return LayoutStats { compared, ..LayoutStats::default() };
        }
        self.geometry.take();
        self.partial.take();
        self.forget_paint();
        self.stale = false;
        let repl = self.replaced.clone();
        self.tree.update(doc, styles, &*repl);
        self.tree.drop_stale_shapes();
        self.tree.find_path_users();
        self.tree.read_paths(doc);
        if self.tree.trims {
            self.tree.clear_caches();
        }
        let budget = limits::LAYOUT_BUDGET + 64 * self.tree.boxes.len();
        let kept_bars = match self.root {
            NONE => (0.0, 0.0),
            root => positioned::bars_to_keep(self.store.get(root), self.viewport),
        };
        self.tree.shape_edges.visited.set(0);
        let mut e = self.engine(doc, &*repl, budget, kept_bars);
        let f = e.viewport();
        let fresh = e.fresh_choice;
        let mut stats = e.stats;
        stats.boxes = self.tree.rebuilt;
        stats.compared = compared;
        self.root = self.store.add(f);
        self.store.collect(&self.tree, self.root);
        self.scroll.retain(|n, _| doc.get(*n).is_some());
        self.snapped.retain(|n, _| doc.get(*n).is_some());
        self.aims.retain(|n, _| doc.get(*n).is_some());
        self.aimed.retain(|n| doc.get(*n).is_some());
        self.tree.implicit.retain(|n, i| doc.get(*n).is_some() && doc.get(*i).is_some());
        self.tree.chosen.retain(|k, _| doc.get(k.0).is_some());
        self.snap_scrolled.retain(|n| doc.get(*n).is_some());
        self.clamp_scrolls();
        // Una caja que aparece con algo ya desplazado eligio sin saber cuanto: se mira otra vez.
        self.scrolled = fresh && (self.root_scroll != (0.0, 0.0) || !self.scroll.is_empty());
        stats
    }

    fn engine<'a>(&'a mut self, doc: &'a Document, repl: &'a dyn ReplacedContent, budget: usize, kept_bars: (f32, f32)) -> Engine<'a> {
        Engine {
            t: &mut self.tree,
            f: &mut self.store,
            doc,
            text: &mut self.text,
            repl,
            mask_pixels: 0,
            vw: self.viewport.0,
            vh: self.viewport.1,
            bar: self.bar,
            quirks: self.quirks,
            line_quirks: self.line_quirks,
            root_fill: 0.0,
            kept_bars,
            budget,
            stats: LayoutStats::default(),
            subs: Default::default(),
            anchors: None,
            anchor_steps: 0,
            anchor_axes: Default::default(),
            trying: 0,
            try_work: 0,
            fresh_choice: false,
        }
    }

    /// Un desplazamiento pide mirar otra vez las alternativas de `position-try-fallbacks`.
    pub fn anchors_pending(&self) -> bool {
        self.scrolled
    }

    /// Cambia cuando la lista de pintado se hace de nuevo, o con ella hecha cambian las sombras
    /// que agrandan lo que ocupa una caja.
    pub fn paint_key(&self) -> (u64, u64) {
        (self.lists.get(), self.tree.ink)
    }

    /// Las listas de pintado ya no valen.
    fn forget_paint(&mut self) {
        self.painted.take();
        self.moved.take();
        self.prepared.take();
        self.shifts.get_mut().clear();
    }

    /// Solo se ha desplazado algo: la lista hecha vale en cuanto se muevan sus posiciones.
    fn move_paint(&mut self) {
        let list = self.painted.take();
        // Si ya habia una esperando, sigue siendo la misma.
        let list = list.or_else(|| self.moved.take()).filter(|l| !l.local.is_empty());
        self.forget_paint();
        self.moved.set(list);
    }

    /// Listas de pintado hechas recorriendo el arbol (las que solo se ponen al dia tras un
    /// desplazamiento no cuentan): para las pruebas.
    #[doc(hidden)]
    pub fn paint_builds(&self) -> u64 {
        self.built.get()
    }

    /// Fragmentos recorridos al hacer listas de pintado desde que existe: para medir el trabajo
    /// sin depender del reloj.
    pub fn paint_visits(&self) -> u64 {
        self.visited.get()
    }

    /// El texto de cada `::before`, `::after` y `::marker` con caja, para la accesibilidad (ver
    /// `content: ... / ...`). Recorre las cajas cada vez: no se guarda nada.
    pub fn generated_content(&self, doc: &Document) -> Vec<(NodeId, Part, String)> {
        generated::contents(&self.tree, doc)
    }

    pub fn memory_usage(&self) -> MemoryUsage {
        let (boxes, box_bytes) = self.tree.memory();
        let (fragments, fragment_bytes) = self.store.memory();
        MemoryUsage { boxes, box_bytes, fragments, fragment_bytes }
    }
}
