//! Posicionamiento relativo, absoluto y fijo, y fragmento raiz del viewport.

use crate::anchor;
use crate::calc_size::{is_auto, is_content_size};
use crate::engine::{Engine, margins, ratio_of, rtl};
use crate::fragment::*;
use crate::geom::{Rect, snap};
use crate::grid::GridZones;
use crate::tree::{Kind, NONE, SeqKind, flag::*};
use sillar_css::ComputedStyle;
use sillar_css::values::*;

/// Desplazamiento de una caja `position: relative`.
pub(crate) fn relative_offset(st: &ComputedStyle, cb_w: f32, cb_h: Option<f32>) -> (f32, f32) {
    let l = &st.layout;
    if l.position != Position::Relative {
        return (0.0, 0.0);
    }
    let x = |v: &AutoLength| v.resolve(cb_w).map(snap);
    let y = |v: &AutoLength| match (v, cb_h) {
        (AutoLength::Length(p), None) if p.has_percent() => None,
        (v, h) => v.resolve(h.unwrap_or(0.0)).map(snap),
    };
    let dx = match (x(&l.left), x(&l.right)) {
        (Some(_), Some(r)) if rtl(st) => -r,
        (Some(l), _) => l,
        (None, Some(r)) => -r,
        _ => 0.0,
    };
    let dy = match (y(&l.top), y(&l.bottom)) {
        (Some(t), _) => t,
        (None, Some(b)) => -b,
        _ => 0.0,
    };
    (dx, dy)
}

/// Lo que el ancla pone en un eje de una caja anclada, medido desde el principio de su bloque
/// contenedor.
#[derive(Clone, Copy, Default)]
pub(crate) struct AnchorAxis {
    /// Centro del ancla, para `anchor-center`.
    pub center: Option<f32>,
    /// Hasta donde se puede correr lo que desborda su hueco.
    pub within: Option<(f32, f32)>,
}

/// Donde queda la caja en su hueco, en coordenadas fisicas.
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Low,
    Center,
    High,
}

/// Un eje de una caja absoluta, con los margenes `auto` como `None`.
struct Axis {
    size: f32,
    start: Option<f32>,
    end: Option<f32>,
    m_start: Option<f32>,
    m_end: Option<f32>,
    /// Posicion estatica y borde que se coloca en ella.
    fixed: (f32, Edge),
    /// La direccion del eje va de fin a inicio, segun el bloque contenedor y segun la caja.
    reverse: bool,
    own_reverse: bool,
    /// Es el eje en linea.
    inline: bool,
    align: Align,
    anchor: AnchorAxis,
}

/// Barras del viewport `f` que la pasada siguiente puede poner desde el principio: la vertical
/// si el contenido dobla su alto (y con ella la horizontal, si no cabe ni sin la otra). Con ese
/// margen, lo que sin barra cabria no cambia por quitarle su ancho.
pub(crate) fn bars_to_keep(f: &Frag, (vw, vh): (f32, f32)) -> (f32, f32) {
    if f.gutter.0 == 0.0 || f.overflow.bottom() <= 2.0 * vh {
        return (0.0, 0.0);
    }
    (f.gutter.0, if f.overflow.right() > vw + 0.05 { f.gutter.1 } else { 0.0 })
}

impl Axis {
    /// Si el hueco que dejan `top`/`bottom` (o `left`/`right`) sale negativo, el lado debil (el
    /// final) se ajusta para que mida cero (css-position-3, 3.5.1).
    fn settle(mut self) -> Self {
        if let (Some(s), Some(e)) = (self.start, self.end)
            && s + e > self.size
        {
            if self.reverse { self.start = Some(self.size - e) } else { self.end = Some(self.size - s) }
        }
        self
    }

    fn margins(&self) -> f32 {
        self.m_start.unwrap_or(0.0) + self.m_end.unwrap_or(0.0)
    }

    /// Espacio que tiene la caja de borde.
    fn available(&self) -> f32 {
        let s = match (self.start, self.end) {
            (None, None) => match self.fixed {
                (x, Edge::Start) => self.size - x,
                (x, Edge::End) => x,
                (x, Edge::Center) => 2.0 * x.min(self.size - x),
            },
            (s, e) => self.size - s.unwrap_or(0.0) - e.unwrap_or(0.0),
        };
        (s - self.margins()).max(0.0)
    }

    fn position(&self, len: f32) -> f32 {
        let pos = self.aligned(len);
        let (Some((lo, hi)), Some(s), Some(e)) = (self.anchor.within, self.start, self.end) else { return pos };
        // Lo que se sale de su hueco por la alineacion del ancla se mete en el bloque contenedor
        // (css-align-3, desbordamiento por defecto).
        let (ms, me) = (self.m_start.unwrap_or(0.0), self.m_end.unwrap_or(0.0));
        let (first, last) = (pos - ms, pos + len + me);
        if first >= s && last <= self.size - e {
            return pos;
        }
        let (lo, hi) = (lo.min(s), hi.max(self.size - e));
        ms + first.min(hi - (last - first)).max(lo)
    }

    fn aligned(&self, len: f32) -> f32 {
        let (ms, me) = (self.m_start.unwrap_or(0.0), self.m_end.unwrap_or(0.0));
        match (self.start, self.end) {
            (Some(s), Some(e)) => {
                if self.align.kind == AlignKind::AnchorCenter
                    && let Some(c) = self.anchor.center
                {
                    return c - (len + ms + me) / 2.0 + ms;
                }
                let free = self.size - s - e - len - ms - me;
                // Con margenes `auto` la alineacion no cuenta (CSS 2.1, 10.3.7 y 10.6.4).
                match (self.m_start, self.m_end) {
                    (None, None) if free >= 0.0 || !self.inline => s + free / 2.0,
                    (None, None) => s + if self.reverse { free } else { 0.0 },
                    (None, Some(_)) => s + free,
                    (Some(_), None) => s + ms,
                    _ => self.self_aligned(len, free, (s, e), (ms, me)),
                }
            }
            (Some(s), None) => s + ms,
            (None, Some(e)) => self.size - e - me - len,
            (None, None) => match self.fixed {
                (x, Edge::Start) => x + ms,
                (x, Edge::End) => x - me - len,
                (x, Edge::Center) => x - (len + ms + me) / 2.0 + ms,
            },
        }
    }

    /// El lado fisico en el que acaba el principio del eje del bloque contenedor (`flip` falso) o
    /// su final.
    fn edge(flip: bool) -> Side {
        if flip { Side::High } else { Side::Low }
    }

    fn side(&self) -> Side {
        match self.align.kind {
            AlignKind::Center | AlignKind::AnchorCenter => Side::Center,
            AlignKind::End | AlignKind::FlexEnd => Self::edge(!self.reverse),
            AlignKind::SelfStart | AlignKind::Baseline => Self::edge(self.own_reverse),
            AlignKind::SelfEnd | AlignKind::LastBaseline => Self::edge(!self.own_reverse),
            AlignKind::Left => Side::Low,
            AlignKind::Right => Side::High,
            _ => Self::edge(self.reverse),
        }
    }

    /// `align-self` o `justify-self` en el hueco que dejan los dos lados (css-align-3, 6 y 4.4).
    fn self_aligned(&self, len: f32, free: f32, (s, e): (f32, f32), (ms, me): (f32, f32)) -> f32 {
        let at = |side| {
            s + ms
                + match side {
                    Side::Low => 0.0,
                    Side::Center => free / 2.0,
                    Side::High => free,
                }
        };
        let a = self.align;
        let side = self.side();
        if free >= 0.0 || a.forced || matches!(a.kind, AlignKind::Auto | AlignKind::Normal | AlignKind::Stretch) {
            return at(side);
        }
        let start = Self::edge(self.reverse);
        let safe = a.safe || matches!(a.kind, AlignKind::Baseline | AlignKind::LastBaseline);
        // Lo que se alinea al principio se queda donde esta, aunque se salga.
        if !safe && side == start || self.anchor.within.is_some() {
            return at(side);
        }
        let pos = at(if safe { start } else { side });
        // Lo que se sale de su hueco se mete entre los bordes del bloque contenedor y los del
        // hueco; si ni asi cabe, empieza donde empiezan estos.
        let (lo, hi) = (s.min(0.0), (self.size - e).max(self.size));
        let outer = len + ms + me;
        if outer > hi - lo {
            return ms + if self.reverse { hi - outer } else { lo };
        }
        ms + (pos - ms).min(hi - outer).max(lo)
    }
}

impl Engine<'_> {
    /// `b` es bloque contenedor de la clase que busca la caja fuera de flujo `bx`.
    pub fn contains_oof(&self, b: u32, bx: u32) -> bool {
        // Lo de la capa superior lo contiene siempre el bloque contenedor inicial.
        if self.t.b(bx).style().top_layer > 0 {
            return false;
        }
        let fixed = self.t.b(bx).style().layout.position == Position::Fixed;
        self.t.b(b).is(if fixed { CB_FIXED } else { CB_ABS })
    }

    /// Caja en linea de `b` que contiene a `bx`, si la hay. Las cajas en linea nunca contienen
    /// a las fijas.
    fn inline_holder(&self, b: u32, bx: u32) -> Option<u32> {
        if self.t.b(bx).style().layout.position == Position::Fixed || self.t.b(bx).style().top_layer > 0 {
            return None;
        }
        let mut p = self.t.b(bx).parent;
        while p != NONE && p != b {
            let x = self.t.b(p);
            if x.is(CB_ABS) {
                return (x.kind == Kind::Inline && x.host == b).then_some(p);
            }
            p = x.parent;
        }
        None
    }

    /// Coloca en `f`, el fragmento de `b`, los pendientes a los que contiene y devuelve el
    /// resto.
    pub fn resolve_oofs(&mut self, b: u32, f: &mut Frag, oofs: Vec<Oof>) -> Vec<Oof> {
        self.resolve_oofs_in(b, f, oofs, None)
    }

    /// Lo mismo; en una rejilla, los que nombran lineas suyas tienen esa zona por contenedor.
    pub fn resolve_oofs_in(&mut self, b: u32, f: &mut Frag, oofs: Vec<Oof>, zones: Option<&GridZones>) -> Vec<Oof> {
        if oofs.is_empty() {
            return oofs;
        }
        let viewport = f.flags & frag_flag::VIEWPORT != 0;
        let mut rest = Vec::new();
        let mut queue = oofs;
        let mut kids = std::mem::take(&mut f.kids).into_vec();
        // Solo se buscan cajas en linea posicionadas si hay alguna.
        let inline = self.t.b(b).seq.iter().any(|s| s.kind == SeqKind::Open && self.t.b(s.bx).is(CB_ABS));
        // Con anclas se colocan en orden de arbol, los de dentro detras del que los contiene.
        let anchored = queue.iter().any(|o| anchor::uses(self.t.b(o.bx).style()));
        if anchored {
            self.sort_oofs(&mut queue);
        }
        let mut around: Option<anchor::Around> = None;
        let mut i = 0;
        while i < queue.len() {
            let o = queue[i];
            i += 1;
            let holder = if inline && !viewport { self.inline_holder(b, o.bx) } else { None };
            let (cb, reverse) = match holder {
                Some(h) => (self.inline_cb(f, h).unwrap_or_else(|| f.padding_box()), rtl(self.t.b(h).style())),
                None if viewport => (f.padding_box(), false),
                None if self.contains_oof(b, o.bx) => {
                    let own = zones.and_then(|z| z.of(self.t.b(o.bx).style(), f.padding_box()));
                    (own.unwrap_or_else(|| f.padding_box()), rtl(self.t.b(b).style()))
                }
                None => {
                    rest.push(o);
                    continue;
                }
            };
            let mut k = if anchor::uses(self.t.b(o.bx).style()) {
                let of = holder.unwrap_or(if viewport { NONE } else { b });
                let around = around.get_or_insert_with(|| anchor::Around::new(of));
                if around.cb() != of {
                    *around = anchor::Around::new(of);
                }
                self.place_anchored(&o, cb, reverse, around, f, &kids)
            } else {
                self.place_oof(&o, cb, reverse)
            };
            let fixed = viewport && self.t.b(o.bx).style().layout.position == Position::Fixed;
            if fixed {
                self.f.get_mut(k.frag).flags |= frag_flag::FIXED;
            }
            (k.x, k.y) = (k.x + cb.x, k.y + cb.y);
            let inner = self.f.get(k.frag).oofs();
            let inner = inner.iter().map(|n| Oof { x: n.x + k.x, y: n.y + k.y, ..*n });
            let at = if anchored { i } else { queue.len() };
            queue.splice(at..at, inner);
            if !fixed {
                f.overflow = self.with_child_overflow(f.overflow, f, &k);
            }
            kids.push(k);
        }
        f.kids = kids.into();
        rest
    }

    /// Caja de relleno que forman los fragmentos de una caja en linea posicionada.
    fn inline_cb(&self, f: &Frag, bx: u32) -> Option<Rect> {
        let l = f.lines.as_ref()?;
        let mut it = l.items.iter().filter(|i| i.bx == bx && matches!(i.kind, ItemKind::Box { .. }));
        let first = it.next()?.rect;
        let last = it.next_back().map_or(first, |i| i.rect);
        let b = crate::engine::style_border(self.t.b(bx).style());
        let (x, y) = (first.x + b.l, first.y + b.t);
        Some(Rect::new(x, y, (last.right() - b.r - x).max(0.0), (last.bottom() - b.b - y).max(0.0)))
    }

    /// En que ejes de la maqueta va de fin a inicio la propia caja, para `self-start` y
    /// `self-end`. Dentro de un subarbol girado, el primer eje es el vertical y el segundo el
    /// horizontal de derecha a izquierda.
    fn own_reverse(&self, bx: u32) -> (bool, bool) {
        let p = self.t.b(bx).parent;
        let turned = p != NONE && self.t.paint_style(p).text.writing_mode.is_vertical();
        let t = &self.t.paint_style(bx).text;
        let r = t.direction == Direction::Rtl;
        let (x, y) = match t.writing_mode {
            WritingMode::HorizontalTb => (r, false),
            WritingMode::VerticalRl | WritingMode::SidewaysRl => (true, r),
            WritingMode::VerticalLr => (false, r),
            WritingMode::SidewaysLr => (false, !r),
        };
        if turned { (y, !x) } else { (x, y) }
    }

    /// Coloca una caja fuera de flujo en `cb`. `reverse`: su contenedor se escribe de derecha
    /// a izquierda.
    pub fn place_oof(&mut self, o: &Oof, cb: Rect, reverse: bool) -> Link {
        // Lo del ancla es de esta caja: las de dentro no lo ven.
        let [across, down] = std::mem::take(&mut self.anchor_axes);
        let st = self.st(o.bx);
        let l = &st.layout;
        let m = margins(&st, cb.w);
        let cs = (cb.w, Some(cb.h));
        let kind = self.t.b(o.bx).kind;
        let (own_x, own_y) = self.own_reverse(o.bx);
        let hor = Axis {
            size: cb.w,
            start: l.left.resolve(cb.w).map(snap),
            end: l.right.resolve(cb.w).map(snap),
            m_start: m.l,
            m_end: m.r,
            fixed: (o.x - cb.x, o.ax),
            reverse,
            own_reverse: own_x,
            inline: true,
            align: st.flex.justify_self,
            anchor: across,
        }
        .settle();
        let ver = Axis {
            size: cb.h,
            start: l.top.resolve(cb.h).map(snap),
            end: l.bottom.resolve(cb.h).map(snap),
            m_start: m.t,
            m_end: m.b,
            fixed: (o.y - cb.y, o.ay),
            reverse: false,
            own_reverse: own_y,
            inline: false,
            align: st.flex.align_self,
            anchor: down,
        }
        .settle();
        // `normal` estira lo que no es reemplazado ni tabla; `stretch`, todo lo que no tiene
        // margenes `auto` en ese eje (css-align-3, 6.1).
        let sized = matches!(kind, Kind::Replaced | Kind::Table);
        let stretches = |a: &Axis| {
            a.start.is_some()
                && a.end.is_some()
                && match a.align.kind {
                    AlignKind::Auto | AlignKind::Normal => !sized,
                    AlignKind::Stretch => !sized || (a.m_start.is_some() && a.m_end.is_some()),
                    _ => false,
                }
        };
        let fill_w = l.width == Size::Auto && stretches(&hor);
        let fill_h = is_auto(&l.height) && stretches(&ver) || kind == Kind::Replaced && l.height == Size::Stretch;
        let mut h = self.definite_height(o.bx, cb.w, cs.1);
        // Con proporcion, el alto solo se estira si no lo da el ancho.
        let by_ratio = ratio_of(&st).is_some() && ver.align.kind != AlignKind::Stretch;
        if h.is_none() && fill_h && !by_ratio {
            let filled = self.calc_auto_height(o.bx, &Constraint::new(0.0, cb.w, cs.1), ver.available());
            h = Some(self.clamp_height(o.bx, filled, cb.w, cs.1));
        }
        // `stretch` llena el hueco que dejan los desplazamientos, no el bloque contenedor entero
        // (CSS Sizing 4, 6.1).
        if [&l.height, &l.min_height, &l.max_height].contains(&&Size::Stretch)
            && let Some(v) = h
        {
            let room = ver.available().max(self.edges(o.bx, cb.w).ver());
            let of = |s: &Size| if *s == Size::Stretch { Some(room) } else { self.height_value(o.bx, s, cb.w, cs.1) };
            let v = of(&l.height).unwrap_or(v);
            let v = of(&l.max_height).map_or(v, |m| v.min(m));
            h = Some(of(&l.min_height).map_or(v, |m| v.max(m)));
        }
        // Con un limite que mide el contenido, el alto lo decide quien coloca el contenido.
        if kind == Kind::Block && !is_auto(&l.height) && (is_content_size(&l.min_height) || is_content_size(&l.max_height)) {
            h = None;
        }
        let avail = hor.available();
        let w = if kind == Kind::Replaced {
            h = None;
            let natural = self.replaced_size(o.bx, cb.w, cs.1, avail).0;
            let tall = fill_h.then(|| self.clamp_height(o.bx, ver.available(), cb.w, cs.1));
            h = tall.or(h);
            match (self.replaced_ratio(o.bx), tall) {
                _ if fill_w => self.clamp_width(o.bx, avail, cb.w, avail),
                (Some(r), Some(tall)) if l.width == Size::Auto => {
                    let width = (tall - self.edges(o.bx, cb.w).ver()).max(0.0) * r + self.edges(o.bx, cb.w).hor();
                    self.clamp_width(o.bx, snap(width), cb.w, avail)
                }
                _ => natural,
            }
        } else if kind == Kind::Table && fill_w {
            // `used_width` ajusta las tablas a su contenido.
            self.clamp_width(o.bx, avail, cb.w, avail)
        } else {
            match (ratio_of(&st), h) {
                (Some(r), Some(h)) if l.width == Size::Auto && !stretches(&hor) => {
                    let w = self.ratio_width(o.bx, &st, h, r, cb.w);
                    self.clamp_width(o.bx, w, cb.w, avail)
                }
                _ => self.used_width(o.bx, avail, !stretches(&hor), cs),
            }
        };
        let frag = self.layout(o.bx, &Constraint::new(w, cb.w, cs.1).height(h));
        let f = self.f.get(frag);
        Link { frag, x: hor.position(f.w), y: ver.position(f.h) }
    }

    /// Fragmento del viewport, con la caja raiz y todo lo que no tiene otro contenedor.
    pub fn viewport(&mut self) -> Frag {
        let root = self.t.root;
        let o = self.t.viewport_overflow;
        let auto = |o| {
            if o == Overflow::Visible { Overflow::Auto } else { o }
        };
        let o = (auto(o.0), auto(o.1));
        // `scrollbar-width` y `scrollbar-gutter` del elemento raiz valen para el viewport.
        let bar = if root != NONE { self.bar_of(self.t.b(root).style()) } else { self.bar };
        let mut gutter = (if o.1 == Overflow::Scroll { bar } else { 0.0 }, if o.0 == Overflow::Scroll { bar } else { 0.0 });
        if root != NONE {
            gutter = Self::initial_gutter(&self.t.b(root).style().clone(), o, bar);
        }
        // Como Blink, que conserva las barras entre pasadas: una pagina larga se coloca ya con las
        // suyas. Empezar sin ellas colocaba dos veces, a dos anchos, todo lo que habia cambiado.
        let fresh = gutter;
        let mut kept = self.kept_bars.0 > 0.0 && o == (Overflow::Auto, Overflow::Auto) && gutter == (0.0, 0.0);
        if kept {
            // Con el ancho de barra de ahora, que el zoom cambia.
            gutter = (bar, if self.kept_bars.1 > 0.0 { bar } else { 0.0 });
        }
        loop {
            let mut f = Frag::new(root, self.vw, self.vh);
            f.flags = frag_flag::VIEWPORT;
            f.gutter = gutter;
            f.overflow = f.padding_box();
            if root != NONE {
                self.place_root(&mut f);
            }
            // Si ya no las pide de sobra se empieza de cero.
            if std::mem::take(&mut kept) && bars_to_keep(&f, (self.vw, self.vh)) != gutter {
                gutter = fresh;
                continue;
            }
            let next = self.scrollbars(&f, o, bar, gutter);
            if next == gutter {
                return f;
            }
            gutter = next;
        }
    }

    fn place_root(&mut self, f: &mut Frag) {
        let root = self.t.root;
        let (vw, vh) = ((self.vw - f.gutter.0).max(0.0), (self.vh - f.gutter.1).max(0.0));
        let st = self.st(root);
        let m = margins(&st, vw);
        let u = m.used();
        let avail = (vw - u.hor()).max(0.0);
        let w = if self.t.b(root).kind == Kind::Replaced {
            self.replaced_size(root, vw, Some(vh), avail).0
        } else {
            self.used_width(root, avail, false, (vw, Some(vh)))
        };
        let mut h = self.definite_height(root, vw, Some(vh));
        if self.quirks {
            self.root_fill = (h.unwrap_or(vh - u.ver()) - self.edges(root, vw).ver()).max(0.0);
        }
        if h.is_none() && self.quirks && self.t.b(root).kind == Kind::Block {
            h = Some((vh - u.ver()).max(0.0));
            let id = self.layout(root, &Constraint::new(w, vw, Some(vh)));
            h = h.map(|h| h.max(self.f.get(id).h));
        }
        let id = self.layout(root, &Constraint::new(w, vw, Some(vh)).height(h));
        let free = vw - w - u.hor();
        let x = match (m.l, m.r) {
            (None, None) => (free / 2.0).max(0.0),
            (None, _) => free.max(0.0),
            _ if rtl(&st) => u.l + free,
            _ => u.l,
        };
        let rel = relative_offset(&st, vw, Some(vh));
        let k = Link { frag: id, x: x + rel.0, y: u.t + rel.1 };
        let mut r = self.visible_overflow(f, &k);
        r.h += u.b.max(0.0);
        f.overflow = f.overflow.union(r);
        f.kids = Box::new([k]);
        let root_frag = self.f.get(id);
        (f.first, f.last) = (root_frag.first, root_frag.last);
        let oofs = root_frag.oofs().iter().map(|o| Oof { x: o.x + k.x, y: o.y + k.y, ..*o }).collect();
        self.resolve_oofs(root, f, oofs);
        // Lo que sobresale por arriba o por la izquierda no es alcanzable.
        let o = f.overflow;
        f.overflow = Rect::new(0.0, 0.0, o.right().max(0.0), o.bottom().max(0.0));
    }
}
