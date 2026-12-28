//! Escritura vertical (`vertical-rl` y `sideways-rl`). Un subarbol vertical se coloca con los
//! algoritmos de siempre en un espacio girado un cuarto de vuelta, en el que su eje en linea es
//! el horizontal y el de bloque baja, y el resultado se pasa a coordenadas fisicas.
//!
//! [`Tree::orient`] decide que cajas van giradas y [`Engine::orthogonal`] coloca las que cambian
//! de eje respecto a su bloque contenedor. Sin ninguna caja vertical nada de esto se usa.

use crate::classify::is_scroller;
use crate::engine::{Engine, margins};
use crate::fragment::{Constraint, Edge, Extra, Frag, Lines, Link, Oof, frag_flag};
use crate::geom::{Rect, Sides};
use crate::limits::MAX_AXIS_CHANGES;
use crate::tree::{Kind, NONE, Part, Tree, flag::*};
use sillar_css::ComputedStyle;
use sillar_css::values::*;
use sillar_dom::{Document, NodeData};
use std::rc::Rc;

/// El estilo girado un cuarto de vuelta: la izquierda del girado es lo de arriba, la derecha lo de
/// abajo, arriba la derecha y abajo la izquierda; los anchos son altos y los altos, anchos.
pub(crate) fn turned(st: &ComputedStyle) -> Rc<ComputedStyle> {
    use std::mem::swap;
    /// Deja en (arriba, derecha, abajo, izquierda) lo que habia en (derecha, abajo, izquierda, arriba).
    fn rotate<T>(top: &mut T, right: &mut T, bottom: &mut T, left: &mut T) {
        swap(top, right);
        swap(right, bottom);
        swap(bottom, left);
    }
    let mut t = st.clone();
    let l = Rc::make_mut(&mut t.layout);
    swap(&mut l.width, &mut l.height);
    swap(&mut l.min_width, &mut l.min_height);
    swap(&mut l.max_width, &mut l.max_height);
    swap(&mut l.overflow_x, &mut l.overflow_y);
    rotate(&mut l.top, &mut l.right, &mut l.bottom, &mut l.left);
    l.aspect_ratio.ratio = l.aspect_ratio.ratio.map(|(w, h)| (h, w));
    let s = Rc::make_mut(&mut t.surround);
    rotate(&mut s.margin_top, &mut s.margin_right, &mut s.margin_bottom, &mut s.margin_left);
    rotate(&mut s.padding_top, &mut s.padding_right, &mut s.padding_bottom, &mut s.padding_left);
    rotate(&mut s.border_top_width, &mut s.border_right_width, &mut s.border_bottom_width, &mut s.border_left_width);
    rotate(&mut s.border_top_style, &mut s.border_right_style, &mut s.border_bottom_style, &mut s.border_left_style);
    rotate(&mut s.border_top_color, &mut s.border_right_color, &mut s.border_bottom_color, &mut s.border_left_color);
    if st.inherited.border_spacing.x != st.inherited.border_spacing.y {
        let spacing = &mut Rc::make_mut(&mut t.inherited).border_spacing;
        swap(&mut spacing.x, &mut spacing.y);
    }
    if st.rare_box.contain_intrinsic_width != st.rare_box.contain_intrinsic_height {
        let r = Rc::make_mut(&mut t.rare_box);
        swap(&mut r.contain_intrinsic_width, &mut r.contain_intrinsic_height);
    }
    Rc::new(t)
}

/// Por que un subarbol vertical se coloca en horizontal, como sin `writing-mode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Unsupported {
    /// El modo principal del documento (`html` o `body`).
    Document,
    /// `vertical-lr` y `sideways-lr`.
    LeftToRight,
    /// `text-orientation: upright`.
    Upright,
    /// Texto CJK, que iria de pie.
    Cjk,
    /// Un contenedor con desplazamiento, cuyo origen estaria a la derecha.
    Scroll,
    CollapsedBorders,
    Multicol,
    FirstLetter,
    /// Una subrejilla que toma pistas de una rejilla del otro eje.
    Subgrid,
    /// Una rejilla en el otro eje que su contenedor, con `repeat(auto-fill)` o `auto-fit`.
    AutoRepeat,
}

/// Letras que en `text-orientation: mixed` van de pie.
fn upright_text(t: &str) -> bool {
    t.chars().any(|c| {
        matches!(u32::from(c), 0x1100..=0x11ff | 0x2e80..=0x9fff | 0xa960..=0xa97f | 0xac00..=0xd7ff | 0xf900..=0xfaff
            | 0xfe10..=0xfe1f | 0xfe30..=0xfe4f | 0xff00..=0xff60 | 0xffe0..=0xffe7 | 0x2_0000..=0x3_ffff)
    })
}

/// Con que eje se colocan los descendientes de una caja.
#[derive(Clone, Copy)]
struct Axes {
    /// El del contenido del padre.
    flow: bool,
    /// El de los bloques contenedores de los `absolute` y de los `fixed`.
    abs: bool,
    fixed: bool,
    /// Dentro de un subarbol que se queda entero en un eje.
    barred: Option<bool>,
    /// Cuantas veces ha cambiado el eje hasta aqui.
    changes: u8,
}

impl Tree {
    /// Los hijos de una caja y las cajas anonimas que puso al ordenarlos.
    fn descendants_of(&self, b: u32, out: &mut Vec<u32>) {
        let x = self.b(b);
        out.extend(x.raw.iter().copied().filter(|&c| !self.b(c).is(FREE) && self.b(c).parent == b));
        out.extend(
            x.flow
                .iter()
                .copied()
                .filter(|&c| self.b(c).part == Part::Anonymous && self.b(c).host == b && self.b(c).parent == b && self.b(c).kind != Kind::Text),
        );
    }

    /// Gira o endereza cada caja segun `writing-mode`, de arriba abajo.
    pub(crate) fn orient(&mut self, doc: &Document) {
        if self.root == NONE {
            return;
        }
        // El de `html` o `body` es el del documento entero, que aun no se gira.
        let barred = [Some(self.root), self.body].into_iter().flatten().any(|b| self.paint_style(b).text.writing_mode.is_vertical());
        let mut stack = vec![(self.root, Axes { flow: false, abs: false, fixed: false, barred: barred.then_some(false), changes: 0 })];
        let mut kids = Vec::new();
        let mut changed = Vec::new();
        let mut any = false;
        while let Some((b, mut axes)) = stack.pop() {
            let x = self.b(b);
            let st = self.paint_style(b);
            // Con que eje la ve su bloque contenedor.
            let outer = match st.layout.position {
                // La capa superior se coloca contra el bloque contenedor inicial.
                _ if st.top_layer > 0 => false,
                Position::Fixed if x.is(OOF) => axes.fixed,
                _ if x.is(OOF) => axes.abs,
                _ => axes.flow,
            };
            let own = st.text.writing_mode.is_vertical();
            any |= own;
            let boundary = matches!(x.kind, Kind::Block | Kind::Flex | Kind::Grid | Kind::Table) && x.part != Part::Anonymous;
            let inner = if let Some(axis) = axes.barred {
                axis
            } else if x.is(CELL) && own != outer && st.inherited.border_collapse == BorderCollapse::Collapse {
                // Con bordes colapsados una celda va como su tabla, con todo lo que tiene.
                axes.barred = Some(outer);
                outer
            } else if !boundary || own == outer || axes.changes >= MAX_AXIS_CHANGES {
                outer
            } else if own && self.unsupported(doc, b).is_some() {
                axes.barred = Some(false);
                false
            } else {
                own
            };
            if self.set_axes(b, outer, inner) {
                changed.push(b);
            }
            let x = self.b(b);
            let below = Axes {
                flow: inner,
                abs: if x.is(CB_ABS) { inner } else { axes.abs },
                fixed: if x.is(CB_FIXED) { inner } else { axes.fixed },
                changes: axes.changes.saturating_add(u8::from(inner != outer)),
                ..axes
            };
            kids.clear();
            self.descendants_of(b, &mut kids);
            stack.extend(kids.iter().map(|&c| (c, below)));
        }
        // Sin ninguna caja vertical no queda nada girado, y no se vuelve a mirar.
        self.vertical = any;
        // Lo que se resume de los hijos depende del estilo con el que se colocan.
        for &b in changed.iter().rev() {
            for b in [b, self.b(b).host] {
                if b != NONE && matches!(self.b(b).kind, Kind::Block | Kind::Flex | Kind::Grid | Kind::Table | Kind::RowGroup | Kind::Row) {
                    self.summarize(b);
                }
            }
        }
    }

    /// Pone a una caja el eje con el que la ve su bloque contenedor y el de su contenido.
    /// Devuelve si cambio algo.
    fn set_axes(&mut self, b: u32, outer: bool, inner: bool) -> bool {
        let x = self.b(b);
        let flipped = outer != inner;
        if x.is(TURNED) == outer && x.is(FLIPPED) == flipped && (!flipped || x.is(BFC)) {
            return false;
        }
        self.set_turned(b, outer);
        let x = self.bm(b);
        if flipped {
            x.flags |= FLIPPED;
            if !x.is(BFC) {
                x.flags |= BFC | FLIP_BFC;
            }
        } else {
            x.flags &= !FLIPPED;
            if x.is(FLIP_BFC) {
                x.flags &= !(BFC | FLIP_BFC);
            }
        }
        x.inline = None;
        let host = x.host;
        if host != NONE {
            self.bm(host).inline = None;
        }
        self.invalidate_up(b);
        true
    }

    /// El unico sitio que decide que se queda en horizontal: mira lo vertical del subarbol de
    /// `root`.
    fn unsupported(&self, doc: &Document, root: u32) -> Option<Unsupported> {
        use Unsupported as U;
        if root == self.root || self.body == Some(root) {
            return Some(U::Document);
        }
        let mut stack = vec![root];
        while let Some(b) = stack.pop() {
            let x = self.b(b);
            let st = self.paint_style(b);
            let mode = st.text.writing_mode;
            if !mode.is_vertical() {
                // Lo que se queda horizontal dentro puede tener una rejilla que no se gira.
                let parent = x.parent != NONE && self.paint_style(x.parent).text.writing_mode.is_vertical();
                if parent && let Some(why) = self.grid_across(b) {
                    return Some(why);
                }
                continue;
            }
            if matches!(mode, WritingMode::VerticalLr | WritingMode::SidewaysLr) {
                return Some(U::LeftToRight);
            }
            let mixed = mode == WritingMode::VerticalRl && st.text.text_orientation == TextOrientation::Mixed;
            if mode == WritingMode::VerticalRl && st.text.text_orientation == TextOrientation::Upright {
                return Some(U::Upright);
            }
            if x.kind == Kind::Text {
                let text = x.text.as_deref().or_else(|| match &doc.get(x.node?)?.data {
                    NodeData::Text(t) => Some(&**t),
                    _ => None,
                });
                if mixed && text.is_some_and(upright_text) {
                    return Some(U::Cjk);
                }
                continue;
            }
            let across = x.parent != NONE && !self.paint_style(x.parent).text.writing_mode.is_vertical();
            if across && let Some(why) = self.grid_across(b) {
                return Some(why);
            }
            if x.kind != Kind::Inline && !x.is(OVERFLOW_TO_VIEWPORT) && is_scroller(st) {
                return Some(U::Scroll);
            }
            if x.kind == Kind::Table && st.inherited.border_collapse == BorderCollapse::Collapse {
                return Some(U::CollapsedBorders);
            }
            if x.is(MULTICOL) {
                return Some(U::Multicol);
            }
            if x.part == Part::FirstLetter || x.node.is_some_and(|n| self.letter_styles.contains_key(&n)) {
                return Some(U::FirstLetter);
            }
            self.descendants_of(b, &mut stack);
        }
        None
    }

    /// Lo que impide girar la rejilla `b`, cuyo eje no es el de su contenedor.
    fn grid_across(&self, b: u32) -> Option<Unsupported> {
        let grid = |b: u32| (b != NONE && self.b(b).kind == Kind::Grid).then(|| &self.paint_style(b).grid);
        for g in [b, self.b(b).parent].into_iter().filter_map(grid) {
            if [&g.grid_template_columns, &g.grid_template_rows].iter().any(|t| matches!(t, GridTemplate::Subgrid(_))) {
                return Some(Unsupported::Subgrid);
            }
        }
        let g = grid(b)?;
        let auto = |i: &TrackItem| matches!(i, TrackItem::Repeat(RepeatCount::AutoFill | RepeatCount::AutoFit, _));
        let templates = [&g.grid_template_columns, &g.grid_template_rows];
        templates.iter().any(|t| matches!(t, GridTemplate::Tracks(v) if v.iter().any(auto))).then_some(Unsupported::AutoRepeat)
    }
}

impl Engine<'_> {
    /// Coloca una caja cuyo contenido va en el otro eje que su bloque contenedor. `cs` y el
    /// fragmento que devuelve estan en las coordenadas de este.
    pub(crate) fn orthogonal(&mut self, b: u32, cs: &Constraint) -> Frag {
        let forward = !self.t.b(b).is(TURNED);
        // El sitio que da un bloque contenedor automatico no es un tamano propio; el que queda
        // entre los dos lados de una caja posicionada, si.
        let auto = self.t.b(b).style().layout.width == Size::Auto && !self.t.b(b).is(OOF);
        let frag = self.flow_content(b, cs.h, Some((cs.w, auto)), (cs.cb_w, cs.cb_h));
        self.turn_frag(frag, forward)
    }

    /// La linea base que se inventa para una caja sin texto de alto `h`, dentro de `b`: su borde
    /// de abajo o, en una linea alineada por el centro de la letra, la que la deja centrada.
    pub(crate) fn synthesized_baseline(&mut self, b: u32, h: f32) -> f32 {
        if !self.central(b) {
            return h;
        }
        let st = self.st(b);
        let font = self.font(&st);
        crate::geom::snap((h + font.ascent - font.descent) / 2.0)
    }

    /// Con `vertical-rl` y orientacion mixta las cajas se alinean por el centro de la letra.
    pub(crate) fn central(&self, b: u32) -> bool {
        let x = self.t.b(b);
        x.is(TURNED) != x.is(FLIPPED) && {
            let t = &x.style().text;
            t.writing_mode == WritingMode::VerticalRl && t.text_orientation == TextOrientation::Mixed
        }
    }

    /// Los anchos de contenido de una raiz ortogonal: lo que ocupa en su eje de bloque.
    /// `stretched` es el tamano en linea al que la estira su contenedor, si lo hace.
    pub(crate) fn orthogonal_widths(&mut self, b: u32, stretched: Option<f32>) -> (f32, f32) {
        let inline = stretched.or_else(|| self.definite_height(b, 0.0, None));
        let room = self.containing_size(b);
        // Los porcentajes del bloque contenedor cuentan como cero en lo que aporta una caja.
        let frag = self.flow_content(b, inline, None, (0.0, room));
        let h = self.f.get(frag).h;
        (h, h)
    }

    /// Lo que mide el contenido del bloque contenedor de una raiz ortogonal en el eje en linea de
    /// esta, si es una longitud fija.
    fn containing_size(&self, b: u32) -> Option<f32> {
        let mut host = self.t.b(b).parent;
        while host != NONE && self.t.b(host).part == Part::Anonymous {
            host = self.t.b(host).parent;
        }
        if host == NONE {
            return None;
        }
        let st = self.t.paint_style(host);
        let (l, s) = (&st.layout, &st.surround);
        // El eje en linea de la raiz es vertical si su contenido lo es.
        let vertical = self.t.b(b).is(TURNED) != self.t.b(b).is(FLIPPED);
        let Size::Length(v) = (if vertical { &l.height } else { &l.width }) else { return None };
        if v.has_percent() {
            return None;
        }
        let mut size = v.resolve_non_negative(0.0);
        if l.box_sizing == BoxSizing::BorderBox {
            let edges = if vertical {
                [(s.border_top_width.0, &s.padding_top), (s.border_bottom_width.0, &s.padding_bottom)]
            } else {
                [(s.border_left_width.0, &s.padding_left), (s.border_right_width.0, &s.padding_right)]
            };
            size -= edges.iter().map(|(border, padding)| border + padding.resolve_non_negative(0.0)).sum::<f32>();
        }
        Some(size.max(0.0))
    }

    /// Coloca el contenido de la raiz ortogonal `b` en su propio eje y lo devuelve sin girar.
    /// `inline` es el tamano en linea que le impone el bloque contenedor y `block` el de bloque,
    /// con `true` si no es el suyo; sin ellos, los de su contenido.
    fn flow_content(&mut self, b: u32, inline: Option<f32>, block: Option<(f32, bool)>, cb: (f32, Option<f32>)) -> u32 {
        let forward = !self.t.b(b).is(TURNED);
        let definite = cb.1;
        let room = definite.unwrap_or(if forward { self.vh } else { self.vw });
        let saved = self.t.enter_flow(b);
        let w = match inline {
            Some(w) => w,
            None => {
                // Los margenes y el relleno en porcentaje son del ancho del bloque contenedor;
                // un ancho en porcentaje, del sitio que hay en el eje de la caja. En una pista o
                // un elemento flexible sin ese sitio definido cuenta como `auto`.
                let l = &self.t.b(b).style().layout;
                let relative = [&l.width, &l.min_width, &l.max_width].iter().any(|s| matches!(s, Size::Length(v) if v.has_percent()));
                let parent = self.t.b(b).parent;
                let item = parent != NONE && matches!(self.t.b(parent).kind, Kind::Grid | Kind::Flex);
                let base = match relative {
                    true if item => definite,
                    true => Some(room),
                    false => Some(cb.0),
                };
                let m = margins(self.t.b(b).style(), cb.0).used().hor();
                let avail = (room - m).max(0.0);
                match base {
                    Some(base) => self.used_width(b, avail, true, (base, None)),
                    None => {
                        let (min, max) = self.min_max(b);
                        max.min(avail.max(min))
                    }
                }
            }
        };
        // Una tabla no estira sus filas hasta un alto que no es suyo.
        let block = block.filter(|&(_, soft)| !soft || self.t.b(b).kind != Kind::Table);
        let c = Constraint { h: block.map(|b| b.0), soft: block.is_some_and(|b| b.1), ..Constraint::new(w, cb.0, block.map(|b| b.0)) };
        let mut frag = self.lay(b, &c);
        (frag.w, frag.h) = (crate::geom::snap(frag.w), crate::geom::snap(frag.h));
        let id = self.f.add(frag);
        self.t.leave_flow(b, saved);
        id
    }

    /// Copia el fragmento `id` y sus descendientes al otro eje. Hacia fuera (`forward`) es
    /// `vertical-rl`: X = W - (y + h), Y = x. Hacia dentro, lo contrario.
    fn turn_frag(&mut self, id: u32, forward: bool) -> Frag {
        let o = self.f.get(id);
        let (pw, ph) = (o.w, o.h);
        let rect = |r: Rect| if forward { Rect::new(ph - r.y - r.h, r.x, r.h, r.w) } else { Rect::new(r.y, pw - r.x - r.w, r.h, r.w) };
        let sides = |s: Sides| if forward { Sides { t: s.l, r: s.t, b: s.r, l: s.b } } else { Sides { t: s.r, r: s.b, b: s.l, l: s.t } };
        // La esquina de la que cuelga una caja fuera de flujo pasa al otro eje.
        let flip = |e: Edge| match e {
            Edge::Start => Edge::End,
            Edge::Center => Edge::Center,
            Edge::End => Edge::Start,
        };
        let oof = |o: &Oof| {
            let p = rect(Rect::new(o.x, o.y, 0.0, 0.0));
            let (ax, ay) = if forward { (flip(o.ay), o.ax) } else { (o.ay, flip(o.ax)) };
            Oof { bx: o.bx, x: p.x, y: p.y, ax, ay }
        };
        let mut f = Frag::new(o.bx, ph, pw);
        (f.border, f.padding, f.gutter) = (sides(o.border), sides(o.padding), (o.gutter.1, o.gutter.0));
        f.lines = o.lines.as_ref().map(|l| {
            let mut lines = l.lines.clone();
            lines.iter_mut().for_each(|l| l.rect = rect(l.rect));
            let mut items = l.items.clone();
            items.iter_mut().for_each(|i| i.rect = rect(i.rect));
            Box::new(Lines { lines, items })
        });
        f.extra = o.extra.as_ref().map(|e| {
            Box::new(Extra {
                oofs: e.oofs.iter().map(oof).collect(),
                gaps: e.gaps.as_ref().map(|g| Box::new(g.turned(rect, forward))),
                tracks: e.tracks.clone(),
                ..Extra::default()
            })
        });
        let x = self.t.b(o.bx);
        // Sus lineas se pintan giradas si el contenido de la caja lo esta.
        let mark = if f.lines.is_some() && x.is(TURNED) != x.is(FLIPPED) { frag_flag::TURNED_LINES } else { 0 };
        f.flags = (o.flags & !frag_flag::TURNED_LINES) | mark;
        let kids = o.kids.clone();
        f.kids = kids
            .iter()
            .map(|k| {
                let c = self.f.get(k.frag);
                let at = rect(Rect::new(k.x, k.y, c.w, c.h));
                let turned = self.turn_frag(k.frag, forward);
                Link { frag: self.f.add(turned), x: at.x, y: at.y }
            })
            .collect();
        self.finish_overflow(&mut f);
        f
    }
}
