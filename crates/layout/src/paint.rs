//! Orden de pintado segun los contextos de apilamiento (CSS 2.1, apendice E, mas `opacity`,
//! transformaciones y demas propiedades que crean contextos).
//!
//! El resultado es una lista plana de [`PaintItem`] en orden, con recortes y transformaciones
//! como pares de apertura y cierre. La geometria va en el espacio de coordenadas abierto en
//! cada momento; al principio, el del viewport, con el desplazamiento ya aplicado.

use crate::Layout;
use crate::anchor_scroll::AnchorSpace;
use crate::classify::has_transform;
use crate::fragment::{Frag, ItemKind, frag_flag};
use crate::geom::{Affine, Rect};
use crate::motion::Motion;
use crate::tree::{Kind, NONE, Part, flag::*};
use sillar_css::ComputedStyle;
use sillar_css::values::*;
use sillar_dom::NodeId;

fn flat(m: &Matrix) -> Affine {
    Affine { a: m[0], b: m[1], c: m[4], d: m[5], e: m[12], f: m[13] }
}

/// La caja a la que se refieren `transform` y `transform-origin` (`transform-box`), en las
/// coordenadas de la de borde: la de contenido con `content-box` o `fill-box`, y si no la de
/// borde (una caja CSS no tiene trazo ni vista).
pub(crate) fn reference_box(st: &ComputedStyle, f: &Frag) -> Rect {
    match st.effects.transform_box {
        TransformBox::ContentBox | TransformBox::FillBox => f.content_box(),
        TransformBox::BorderBox | TransformBox::StrokeBox | TransformBox::ViewBox => Rect::new(0.0, 0.0, f.w, f.h),
    }
}

/// Las transformaciones de una caja cuya caja de referencia es `r`, respecto a su origen.
/// `motion` es su sitio en `offset-path`, que va despues de `scale` y antes de `transform`.
pub(crate) fn local_matrix(st: &ComputedStyle, r: Rect, motion: Option<Motion>) -> Matrix {
    let e = &st.effects;
    let mut m = IDENTITY;
    for op in [&e.translate.0, &e.rotate.0, &e.scale.0].into_iter().flatten() {
        m = multiply(&m, &op.to_matrix(r.w, r.h));
    }
    if let Some(motion) = motion {
        let origin = (r.x + e.transform_origin.x.resolve(r.w), r.y + e.transform_origin.y.resolve(r.h));
        m = multiply(&m, &e.offset_anchor.on_path(motion, (r.x, r.y, r.w, r.h), origin));
    }
    multiply(&m, &e.transform.to_matrix(r.w, r.h))
}

/// Transformacion de una caja cuya caja de referencia es `r`, en las coordenadas de `r`.
pub(crate) fn transform_of(st: &ComputedStyle, r: Rect, motion: Option<Motion>) -> Affine {
    let e = &st.effects;
    let (ox, oy) = (r.x + e.transform_origin.x.resolve(r.w), r.y + e.transform_origin.y.resolve(r.h));
    Affine::translate(ox, oy).then_outer(flat(&local_matrix(st, r, motion))).then_outer(Affine::translate(-ox, -oy))
}

/// A que sigue lo que se pinta cuando se desplaza el documento.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Anchor {
    /// Fijo respecto al viewport.
    Fixed,
    /// `position: sticky` respecto al documento.
    Sticky(crate::query::Sticky),
    /// Sigue una regla que no se puede expresar como una traslacion sencilla.
    Complex,
}

/// Que hay que pintar.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PaintKind {
    /// Cambia el espacio de coordenadas hasta su `PopTransform`.
    PushTransform(Affine),
    PopTransform,
    /// Recorta a `rect` (la caja de relleno, con los radios interiores de la caja). Un eje sin
    /// recorte llega a [`crate::MAX_LEN`].
    PushClip,
    PopClip,
    /// Grupo con `opacity`, `filter`, `clip-path`, `mix-blend-mode`... de su estilo.
    PushLayer,
    PopLayer,
    /// Hasta su `PopAnchor`, el contenido no se mueve con el documento al desplazarlo. La
    /// geometria ya esta en su sitio: solo hace falta para moverla despues.
    PushAnchor(Anchor),
    PopAnchor,
    /// Fondo del lienzo, tomado de la raiz o del `<body>`. `rect` es el viewport.
    Canvas,
    /// Sombras, fondo y bordes de una caja; `rect` es su caja de borde. Con `on_canvas` el
    /// fondo ya se pinto en el lienzo.
    Box {
        on_canvas: bool,
    },
    /// Trozo de una caja en linea; `open` y `close` indican si tiene sus bordes laterales.
    InlineBox {
        open: bool,
        close: bool,
    },
    /// Tramo de texto: ver [`Layout::glyph_run`].
    Text,
    /// Contenido reemplazado en la caja de contenido.
    Replaced,
    /// Vineta `disc`, `circle` o `square`.
    Symbol,
    /// Puntos suspensivos, o guion si `hyphen`, al final de una linea.
    Extra {
        hyphen: bool,
    },
    /// Bordes colapsados de una tabla: ver [`Layout::collapsed_borders`].
    CollapsedBorders,
    /// Rayas de los huecos (entre columnas de texto y en rejilla y flex): ver [`Layout::gap_rules`].
    ColumnRules,
    /// Barras de desplazamiento; `rect` es la caja de relleno con ellas incluidas.
    Scrollbars,
    /// Contorno (`outline`) alrededor de la caja de borde.
    Outline,
}

/// Pinta algo de una caja: no abre ni cierra un grupo.
fn draws(kind: &PaintKind) -> bool {
    use PaintKind::*;
    !matches!(kind, PushTransform(_) | PopTransform | PushClip | PopClip | PushLayer | PopLayer | PushAnchor(_) | PopAnchor | Canvas)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct PaintItem {
    pub kind: PaintKind,
    pub rect: Rect,
    /// Caja de la que sale, para consultar nodo y estilo.
    pub(crate) bx: u32,
    pub(crate) placed: u32,
    /// Elemento de linea, en el texto.
    pub(crate) item: u32,
}

/// Una lista de pintado hecha, con lo que hace falta para ponerla al dia cuando solo se desplaza
/// algo, sin volver a recorrer el arbol.
#[derive(Default)]
pub(crate) struct Listed {
    pub items: Vec<PaintItem>,
    /// El rectangulo de cada orden en las coordenadas de su fragmento. Vacio si la lista no se
    /// puede poner al dia y hay que hacerla de nuevo.
    pub local: Vec<Rect>,
}

/// En [`Listed::local`], lo que no va en las coordenadas de ningun fragmento y no se mueve con el.
const STILL: Rect = Rect { x: f32::NAN, y: 0.0, w: 0.0, h: 0.0 };
/// En [`PaintItem::item`], la transformacion que gira el texto de una linea vertical.
const TURN: u32 = 0;

/// `local`, de un fragmento cuya esquina esta en `o`. Un eje sin recorte no se mueve.
fn place(local: Rect, o: (f32, f32)) -> Rect {
    let mut r = local.shift(o.0, o.1);
    if local.w == 2.0 * crate::MAX_LEN {
        r.x = local.x;
    }
    if local.h == 2.0 * crate::MAX_LEN {
        r.y = local.y;
    }
    r
}

/// El giro de las lineas verticales de un fragmento de ancho `w` con la esquina en `o`.
fn turn_at(o: (f32, f32), w: f32) -> Affine {
    Affine { a: 0.0, b: 1.0, c: -1.0, d: 0.0, e: o.0 + w, f: o.1 }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Blocks,
    Floats,
    Inline,
    Outline,
}

impl Phase {
    /// El bit de [`part`] sin el que la fase no tiene nada que pintar; la de bloques mira todo.
    fn wants(self, parts: u8) -> bool {
        match self {
            Phase::Blocks => true,
            Phase::Floats => parts & part::FLOATS != 0,
            Phase::Inline => parts & part::INLINE != 0,
            Phase::Outline => parts & part::OUTLINE != 0,
        }
    }
}

/// Descendiente que se apila por separado: un fragmento o una caja en linea de sus lineas.
#[derive(Clone, Copy)]
struct Entry {
    z: i64,
    /// Orden en el documento: un absoluto esta en el arbol de fragmentos bajo su contenedor.
    order: u32,
    placed: u32,
    /// Posicion en la lista de elementos de linea, o `NONE`.
    item: u32,
}

/// `transform`, `translate`, `rotate` y `scale` de `st` sobre la caja `r`, respecto a su origen:
/// para las cajas que no son del arbol (los pseudoelementos de una transicion de vista).
pub fn box_transform(st: &ComputedStyle, r: Rect) -> Affine {
    if has_transform(st) { transform_of(st, r, None) } else { Affine::IDENTITY }
}

/// La caja crea un contexto de apilamiento.
fn stacks(st: &ComputedStyle, flags: u32, kind: Kind) -> bool {
    let e = &st.effects;
    let z = st.layout.z_index != AutoInteger::Auto;
    let atomic = kind != Kind::Inline;
    st.top_layer > 0
        || (z && (st.layout.position != Position::Static || flags & ITEM != 0))
        || matches!(st.layout.position, Position::Fixed | Position::Sticky)
        || e.opacity.0 < 1.0
        || !e.filter.is_empty()
        || !e.backdrop_filter.is_empty()
        || e.mix_blend_mode != BlendMode::Normal
        || e.isolation == Isolation::Isolate
        || st.misc.view_transition_name.0.is_some()
        || e.clip_path != ClipPath::None
        || clips(st)
        || masked(st)
        || (atomic && (has_transform(st) || e.perspective != AutoLength::Auto))
        || (atomic && crate::engine::containment(st).any(Contain::LAYOUT | Contain::PAINT))
        || e.will_change.0.iter().any(|w| {
            matches!(
                &*w.0,
                "opacity"
                    | "transform"
                    | "filter"
                    | "z-index"
                    | "position"
                    | "isolation"
                    | "translate"
                    | "rotate"
                    | "scale"
                    | "perspective"
                    | "mix-blend-mode"
                    | "clip-path"
                    | "backdrop-filter"
            ) && (atomic || &*w.0 != "transform")
        })
}

/// `clip` solo recorta a una caja posicionada fuera de flujo.
fn clips(st: &ComputedStyle) -> bool {
    st.effects.clip != Clip::Auto && matches!(st.layout.position, Position::Absolute | Position::Fixed)
}

/// El trozo que `clip` deja ver de una caja cuya caja de borde es `r`, si la recorta.
pub fn clip_rect(st: &ComputedStyle, r: Rect) -> Option<Rect> {
    let Clip::Rect(sides) = &st.effects.clip else { return None };
    if !clips(st) {
        return None;
    }
    let [top, right, bottom, left] = &**sides;
    let (top, left) = (top.resolve(0.0).unwrap_or(0.0), left.resolve(0.0).unwrap_or(0.0));
    let (right, bottom) = (right.resolve(0.0).unwrap_or(r.w), bottom.resolve(0.0).unwrap_or(r.h));
    Some(Rect::new(r.x + left, r.y + top, (right - left).max(0.0), (bottom - top).max(0.0)))
}

/// Tiene alguna mascara.
pub fn masked(st: &ComputedStyle) -> bool {
    st.mask.mask_image.iter().any(|i| *i != Image::None)
}

fn layered(st: &ComputedStyle) -> bool {
    st.effects.isolation == Isolation::Isolate || effects(st)
}

/// Lo que obliga a pintar el elemento en un grupo aparte, sin contar `isolation`: aislar solo
/// cambia algo si dentro hay mezclas.
pub(crate) fn effects(st: &ComputedStyle) -> bool {
    let e = &st.effects;
    e.opacity.0 < 1.0
        || !e.filter.is_empty()
        || !e.backdrop_filter.is_empty()
        || e.mix_blend_mode != BlendMode::Normal
        || e.clip_path != ClipPath::None
        || clips(st)
        || masked(st)
}

/// Lo que hay que saber de todo el arbol para pintar cualquiera de sus partes. Se calcula una vez
/// por geometria: con muchas raices aparte, hacerlo en cada lista costaba el cuadrado.
#[derive(Default)]
pub(crate) struct Prepared {
    /// Esquina de cada fragmento en el espacio de su ancestro transformado mas cercano.
    origin: Vec<(f32, f32)>,
    /// Posicion de cada caja en el documento.
    order: Vec<u32>,
    /// Fragmentos posicionados cuyo bloque contenedor queda fuera de su contexto de
    /// apilamiento (un `fixed` dentro de una caja con `z-index`, un absoluto dentro de una
    /// con `opacity`): por la caja que crea ese contexto.
    escaped: std::collections::HashMap<u32, Vec<u32>>,
    /// Los mismos, por fragmento.
    strays: Vec<bool>,
    /// Los fragmentos que ensenan la espalda y no se ven.
    turned: Vec<bool>,
    /// De cada fragmento, los bits de [`part`]: si se apila aparte y que fases tienen algo que
    /// pintar en el o por debajo.
    parts: Vec<u8>,
}

/// Bits de [`Prepared::parts`].
mod part {
    /// Se pinta en la lista de un contexto de apilamiento y no con su padre.
    pub const APART: u8 = 1;
    pub const FLOATS: u8 = 2;
    pub const INLINE: u8 = 4;
    pub const OUTLINE: u8 = 8;
}

struct Painter<'a> {
    l: &'a Layout,
    out: Vec<PaintItem>,
    /// Los [`Listed::local`] de `out`, uno por orden, si se guardan.
    local: Option<Vec<Rect>>,
    shared: &'a Prepared,
    /// Caja cuyo fondo se pinto en el lienzo.
    canvas: u32,
    /// Transformaciones abiertas.
    transforms: usize,
    /// Se esta pintando una raiz aparte.
    island: bool,
}

impl<'a> Painter<'a> {
    fn frag(&self, i: u32) -> &'a Frag {
        self.l.frag(i)
    }

    /// `local` va en las coordenadas del fragmento `placed`.
    fn push(&mut self, kind: PaintKind, local: Rect, bx: u32, placed: u32) {
        let rect = match placed {
            NONE => local,
            i => place(local, self.shared.origin[i as usize]),
        };
        self.out.push(PaintItem { kind, rect, bx, placed, item: NONE });
        if let Some(l) = &mut self.local {
            l.push(local);
        }
    }

    /// Lo que no tiene rectangulo, o no en las coordenadas de su fragmento.
    fn push_still(&mut self, kind: PaintKind, rect: Rect, bx: u32, placed: u32, item: u32) {
        self.out.push(PaintItem { kind, rect, bx, placed, item });
        if let Some(l) = &mut self.local {
            l.push(STILL);
        }
    }

    /// Cierra un par; si no contiene nada, desaparece entero.
    fn pop(&mut self, kind: PaintKind) {
        let opens = |k: PaintKind| {
            matches!(
                (k, kind),
                (PaintKind::PushTransform(_), PaintKind::PopTransform)
                    | (PaintKind::PushClip, PaintKind::PopClip)
                    | (PaintKind::PushLayer, PaintKind::PopLayer)
                    | (PaintKind::PushAnchor(_), PaintKind::PopAnchor)
            )
        };
        if self.out.last().is_some_and(|i| opens(i.kind)) {
            self.out.pop();
            if let Some(l) = &mut self.local {
                l.pop();
            }
        } else {
            self.push(kind, Rect::default(), NONE, NONE);
        }
    }

    /// La caja de borde, en sus propias coordenadas (como [`Self::clip`]).
    fn border_box(&self, i: u32) -> Rect {
        let f = self.frag(i);
        Rect::new(0.0, 0.0, f.w, f.h)
    }

    /// Zona a la que recorta su contenido, si lo hace.
    fn clip(&self, i: u32) -> Option<Rect> {
        let f = self.frag(i);
        if f.flags & (frag_flag::VIEWPORT | frag_flag::TABLE_GRID) != 0 {
            return None;
        }
        let o = self.l.overflow_of(f.bx);
        let (cx, cy) = (o.0 != Overflow::Visible, o.1 != Overflow::Visible);
        if !cx && !cy {
            return None;
        }
        let mut r = f.padding_box();
        if !cx {
            (r.x, r.w) = (-crate::MAX_LEN, 2.0 * crate::MAX_LEN);
        }
        if !cy {
            (r.y, r.h) = (-crate::MAX_LEN, 2.0 * crate::MAX_LEN);
        }
        Some(r)
    }

    /// El fragmento se pinta en la lista del contexto de apilamiento y no con su padre.
    fn detached(&self, i: u32) -> bool {
        self.shared.parts[i as usize] & part::APART != 0
    }

    fn real(&self, i: u32) -> bool {
        let f = self.frag(i);
        let b = self.l.tree.b(f.bx);
        f.flags & frag_flag::VIEWPORT != 0 || stacks(self.l.tree.paint_style(f.bx), b.flags, b.kind)
    }

    /// Localiza los fragmentos que se apilan en un contexto que no es el de sus ancestros en
    /// el arbol de fragmentos.
    fn find_strays(&self) -> (Vec<bool>, std::collections::HashMap<u32, Vec<u32>>) {
        let g = self.l.geo();
        let (mut strays, mut escaped) = (vec![false; g.placed.len()], std::collections::HashMap::<u32, Vec<u32>>::new());
        for i in 1..g.placed.len() as u32 {
            // La capa superior se apila en el contexto raiz, que es el suyo en el arbol de
            // fragmentos (su bloque contenedor es el inicial).
            if !self.detached(i) || self.l.tree.paint_style(self.frag(i).bx).top_layer > 0 || self.l.is_island(self.frag(i).bx) {
                continue;
            }
            // Contexto segun el arbol de fragmentos.
            let mut p = g.placed[i as usize].parent;
            while p != NONE && !self.real(p) {
                p = g.placed[p as usize].parent;
            }
            let near = match p {
                NONE => NONE,
                p if self.frag(p).flags & frag_flag::VIEWPORT != 0 => NONE,
                p => self.frag(p).bx,
            };
            // Y segun el arbol de cajas, que es el que manda.
            let mut b = self.l.tree.b(self.frag(i).bx).parent;
            while b != NONE {
                let x = self.l.tree.b(b);
                if x.kind != Kind::Inline && x.part != Part::Anonymous && stacks(self.l.tree.paint_style(b), x.flags, x.kind) {
                    break;
                }
                b = x.parent;
            }
            if b != near && b != NONE && g.fragments(b).next().is_some() {
                strays[i as usize] = true;
                escaped.entry(b).or_default().push(i);
            }
        }
        (strays, escaped)
    }

    /// Reune los descendientes que se apilan en el contexto de `top`.
    fn collect(&self, top: u32, from_item: u32) -> Vec<Entry> {
        let mut v = Vec::new();
        self.gather(top, from_item, &mut v);
        // Los que viven en otra parte del arbol de fragmentos, con el primer fragmento.
        let bx = self.frag(top).bx;
        let first = from_item == NONE && self.frag(top).flags & frag_flag::VIEWPORT == 0 && self.l.geo().fragments(bx).next() == Some(top);
        for &s in self.shared.escaped.get(&bx).filter(|_| first).into_iter().flatten() {
            let z = match self.l.tree.paint_style(self.frag(s).bx).layout.z_index {
                AutoInteger::Value(v) => i64::from(v),
                AutoInteger::Auto => 0,
            };
            v.push(Entry { z, order: self.shared.order[self.frag(s).bx as usize], placed: s, item: NONE });
            if !self.real(s) {
                self.gather(s, NONE, &mut v);
            }
        }
        v.sort_by_key(|e| (e.z, e.order));
        v
    }

    fn gather(&self, top: u32, from_item: u32, v: &mut Vec<Entry>) {
        let g = self.l.geo();
        // La capa superior va encima de cualquier `z-index`, en el orden en que se entro en ella.
        let z = |st: &ComputedStyle| match st.layout.z_index {
            _ if st.top_layer > 0 => i64::from(i32::MAX) + i64::from(st.top_layer),
            AutoInteger::Value(v) => i64::from(v),
            AutoInteger::Auto => 0,
        };
        let range = match from_item {
            NONE => None,
            i => self.item_range(top, i),
        };
        // El preorden de `placed` es el orden del arbol: los hijos de `i` van detras de `i`.
        let end = g.subtree_end(top);
        self.l.visited.set(self.l.visited.get() + u64::from(end - top));
        let mut i = top;
        while i < end {
            let f = self.frag(i);
            if i != top && range.is_some() && !self.inside(i, top, range) {
                i = g.subtree_end(i);
                continue;
            }
            if i != top && (self.shared.strays[i as usize] || self.l.is_island(f.bx)) {
                i = g.subtree_end(i);
                continue;
            }
            if i != top && self.detached(i) {
                let order = self.shared.order[f.bx as usize];
                v.push(Entry { z: z(self.l.tree.paint_style(f.bx)), order, placed: i, item: NONE });
                if self.real(i) {
                    i = g.subtree_end(i);
                    continue;
                }
            }
            if let Some(l) = &f.lines {
                let mut k = 0;
                while k < l.items.len() {
                    let it = &l.items[k];
                    k += 1;
                    let at = (k - 1) as u32;
                    if i == top && range.is_some_and(|r| at <= from_item || at >= r.1) {
                        continue;
                    }
                    let ItemKind::Box { items, .. } = it.kind else {
                        continue;
                    };
                    let b = self.l.tree.b(it.bx);
                    let real = stacks(self.l.tree.paint_style(it.bx), b.flags, b.kind);
                    if real || self.l.tree.paint_style(it.bx).layout.position != Position::Static {
                        let order = self.shared.order[it.bx as usize];
                        v.push(Entry { z: z(self.l.tree.paint_style(it.bx)), order, placed: i, item: at });
                        if real {
                            k += items as usize;
                        }
                    }
                }
            }
            i += 1;
        }
    }

    /// Elementos que abarca la caja en linea `item`: (primero, final).
    fn item_range(&self, placed: u32, item: u32) -> Option<(u32, u32)> {
        let l = self.frag(placed).lines.as_ref()?;
        match l.items.get(item as usize)?.kind {
            ItemKind::Box { items, .. } => Some((item, item + 1 + items)),
            _ => None,
        }
    }

    /// El fragmento `i` esta dentro de una caja atomica de ese tramo de linea.
    fn inside(&self, i: u32, top: u32, range: Option<(u32, u32)>) -> bool {
        let Some((a, z)) = range else { return true };
        let g = self.l.geo();
        if g.placed[i as usize].parent != top {
            return true;
        }
        let f = self.frag(top);
        let Some(l) = &f.lines else { return false };
        let frag = g.placed[i as usize].frag;
        l.items[a as usize..z as usize].iter().any(|k| matches!(k.kind, ItemKind::Atomic { kid } if f.kids[kid as usize].frag == frag))
    }

    /// Recortes de los ancestros de `i` por debajo de `top`, del mas externo al mas interno.
    fn clips_between(&self, i: u32, top: u32) -> Vec<(u32, Rect)> {
        let g = self.l.geo();
        let mut v = Vec::new();
        let mut p = g.placed[i as usize].parent;
        // Un fragmento de otra parte del arbol no esta bajo `top`: le recortan sus contenedores.
        while p != NONE && p != top {
            if let Some(r) = self.clip(p) {
                v.push((p, r));
            }
            p = g.placed[p as usize].parent;
        }
        v.reverse();
        v
    }

    fn entry(&mut self, e: Entry, top: u32) {
        let mut clips = self.clips_between(e.placed, top);
        if e.item != NONE
            && e.placed != top
            && let Some(r) = self.clip(e.placed)
        {
            clips.push((e.placed, r));
        }
        for (p, r) in &clips {
            let bx = self.frag(*p).bx;
            self.push(PaintKind::PushClip, *r, bx, *p);
        }
        if e.item == NONE {
            let real = self.real(e.placed);
            self.layer(e.placed, real);
        } else {
            self.inline_layer(e);
        }
        for _ in &clips {
            self.pop(PaintKind::PopClip);
        }
    }

    /// Caja en linea posicionada o con efectos: se pinta su trozo de la linea.
    fn inline_layer(&mut self, e: Entry) {
        let Some(range) = self.item_range(e.placed, e.item) else {
            return;
        };
        let Some(it) = self.frag(e.placed).lines.as_ref().map(|l| l.items[e.item as usize]) else {
            return;
        };
        let b = self.l.tree.b(it.bx);
        let (real, grouped) = (stacks(self.l.tree.paint_style(it.bx), b.flags, b.kind), layered(self.l.tree.paint_style(it.bx)));
        if grouped {
            self.push(PaintKind::PushLayer, it.rect, it.bx, e.placed);
        }
        let list = if real { self.collect(e.placed, e.item) } else { Vec::new() };
        for s in list.iter().filter(|s| s.z < 0) {
            self.entry(*s, e.placed);
        }
        self.items(e.placed, range, true);
        for s in list.iter().filter(|s| s.z >= 0) {
            self.entry(*s, e.placed);
        }
        if grouped {
            self.pop(PaintKind::PopLayer);
        }
    }

    /// Entrada del contexto de apilamiento `top`, que recorta con `clip`. Al que no tiene a
    /// `top` entre sus contenedores (un fijo, o un absoluto que sale por encima) no le recorta.
    fn clipped_entry(&mut self, e: Entry, top: u32, clip: Option<Rect>) {
        let Some(r) = clip else { return self.entry(e, top) };
        let g = self.l.geo();
        let mut p = g.placed[e.placed as usize].parent;
        while p != NONE && p != top {
            p = g.placed[p as usize].parent;
        }
        if p == top {
            return self.entry(e, top);
        }
        self.pop(PaintKind::PopClip);
        self.entry(e, top);
        let bx = self.frag(top).bx;
        self.push(PaintKind::PushClip, r, bx, top);
    }

    /// Pinta un fragmento de forma atomica. Con `real` es un contexto de apilamiento.
    fn layer(&mut self, i: u32, real: bool) {
        let (bx, flags) = {
            let f = self.frag(i);
            (f.bx, f.flags)
        };
        let viewport = flags & frag_flag::VIEWPORT != 0;
        let st = self.l.tree.paint_style(bx).clone();
        let moved = !viewport && has_transform(&st) && !self.l.is_island(bx);
        // Dentro de una raiz aparte nada sigue al desplazamiento del documento por su cuenta.
        let anchor = self.anchor(i, flags).filter(|_| !self.island);
        if let Some(a) = anchor {
            self.push_still(PaintKind::PushAnchor(a), Rect::default(), bx, i, NONE);
        }
        if moved {
            self.transforms += 1;
            let p = self.l.geo().placed[i as usize];
            let up = if p.parent == NONE { (0.0, 0.0) } else { self.shared.origin[p.parent as usize] };
            let m = self.l.paint_matrix(i, up);
            self.push_still(PaintKind::PushTransform(m), Rect::default(), bx, i, NONE);
        }
        let list = if real { self.collect(i, NONE) } else { Vec::new() };
        // Todo contexto de apilamiento es un grupo aislado: lo que se mezcla dentro
        // (`mix-blend-mode`) lo hace con el, no con lo que hay detras. Sin mezclas dentro,
        // `isolation: isolate` no necesita grupo (asi un video dentro sigue componiendose
        // debajo de la pagina, como en las tarjetas de apple.com).
        let blends = |e: &Entry| self.l.tree.paint_style(self.frag(e.placed).bx).effects.mix_blend_mode != BlendMode::Normal;
        let group = !viewport && real && (effects(&st) || list.iter().any(blends));
        if group {
            let r = self.border_box(i);
            self.push(PaintKind::PushLayer, r, bx, i);
        }
        if !viewport {
            self.decorate(i);
        }
        let clip = self.clip(i);
        if let Some(r) = clip {
            self.push(PaintKind::PushClip, r, bx, i);
        }
        for e in list.iter().filter(|e| e.z < 0) {
            self.clipped_entry(*e, i, clip);
        }
        for phase in [Phase::Blocks, Phase::Floats, Phase::Inline, Phase::Outline] {
            if phase.wants(self.shared.parts[i as usize]) {
                self.walk(i, phase);
            }
        }
        for e in list.iter().filter(|e| e.z >= 0) {
            self.clipped_entry(*e, i, clip);
        }
        if clip.is_some() {
            self.pop(PaintKind::PopClip);
        }
        self.finish(i);
        if group {
            self.pop(PaintKind::PopLayer);
        }
        if moved {
            self.transforms -= 1;
            self.pop(PaintKind::PopTransform);
        }
        if anchor.is_some() {
            self.pop(PaintKind::PopAnchor);
        }
    }

    /// Si el fragmento no se mueve con el documento, a que sigue.
    fn anchor(&self, i: u32, flags: u8) -> Option<Anchor> {
        if flags & frag_flag::VIEWPORT != 0 {
            return None;
        }
        let follows = if self.l.tree.anchored.is_empty() { None } else { self.l.anchor_space(self.l.geo(), i) };
        let a = if let Some(space) = follows {
            match space {
                AnchorSpace::Document => return None,
                AnchorSpace::Screen => Anchor::Fixed,
                AnchorSpace::Repaint => return Some(Anchor::Complex),
            }
        } else if flags & frag_flag::FIXED != 0 {
            Anchor::Fixed
        } else {
            let (rule, _, root) = self.l.sticky_rule(self.l.geo(), i)?;
            if !root {
                return None;
            }
            Anchor::Sticky(rule)
        };
        Some(if self.transforms > 0 { Anchor::Complex } else { a })
    }

    /// Barras de desplazamiento y contorno, que van sobre el contenido.
    fn finish(&mut self, i: u32) {
        let f = self.frag(i);
        let (bx, gutter, border) = (f.bx, f.gutter, f.border);
        let viewport = f.flags & frag_flag::VIEWPORT != 0;
        let r = self.border_box(i);
        let lbox = self.l.tree.b(bx);
        // El `<summary>` del navegador no es un elemento: el contorno de su `<details>` lo rodea a el.
        let summary = lbox.part == Part::Summary;
        let owner = if summary { lbox.parent } else { bx };
        let st = self.l.tree.paint_style(owner);
        let visible = viewport || st.inherited.visibility == Visibility::Visible;
        let outline =
            !viewport && st.surround.outline_style != OutlineStyle::None && (summary || !lbox.raw.iter().any(|&c| self.l.tree.b(c).part == Part::Summary));
        if visible && (gutter.0 > 0.0 || gutter.1 > 0.0) {
            let r = Rect::new(r.x + border.l, r.y + border.t, r.w - border.hor(), r.h - border.ver());
            self.push(PaintKind::Scrollbars, r, bx, i);
        }
        if visible && outline {
            self.push(PaintKind::Outline, r, owner, i);
        }
    }

    /// Fondo y bordes de una caja, y su contenido si es reemplazada.
    fn decorate(&mut self, i: u32) {
        let f = self.frag(i);
        let (bx, flags) = (f.bx, f.flags);
        let b = self.l.tree.b(bx);
        // El envoltorio de una tabla no pinta nada: lo hace su rejilla.
        let wrapper = b.kind == Kind::Table && flags & frag_flag::TABLE_GRID == 0;
        let hide = b.is(CELL)
            && self.l.tree.paint_style(bx).inherited.empty_cells == EmptyCells::Hide
            && self.l.tree.paint_style(bx).inherited.border_collapse == BorderCollapse::Separate
            && f.kids.is_empty()
            && f.lines.is_none();
        let plain = b.part == Part::Anonymous && b.kind != Kind::Replaced;
        if wrapper || hide || plain || self.l.tree.paint_style(bx).inherited.visibility != Visibility::Visible {
            return;
        }
        let (kind, content) = (b.kind, f.content_box());
        let mut r = self.border_box(i);
        if b.is(FIELDSET) {
            // El borde superior pasa por el centro del titulo.
            let first = f.kids.first().map(|k| (self.l.store.get(k.frag), k));
            if let Some((l, _)) = first.filter(|(l, _)| self.l.tree.b(l.bx).is(LEGEND)) {
                let d = ((l.h - f.border.t) / 2.0).max(0.0);
                (r.y, r.h) = (r.y + d, r.h - d);
            }
        }
        if kind == Kind::Symbol {
            return self.push(PaintKind::Symbol, r, bx, i);
        }
        self.push(PaintKind::Box { on_canvas: bx == self.canvas }, r, bx, i);
        if kind == Kind::Replaced {
            self.push(PaintKind::Replaced, content, bx, i);
        }
    }

    /// Recorre, con pila propia, lo que se pinta junto con `top` en una fase.
    fn walk(&mut self, top: u32, phase: Phase) {
        enum Step {
            Enter(u32),
            Leave(u32),
        }
        let mut stack = vec![Step::Enter(top)];
        while let Some(s) = stack.pop() {
            let i = match s {
                Step::Enter(i) => i,
                Step::Leave(i) => {
                    if self.clip(i).is_some() {
                        self.pop(PaintKind::PopClip);
                    }
                    if phase == Phase::Outline {
                        self.finish(i);
                    }
                    self.table_borders(i, phase);
                    continue;
                }
            };
            if i != top {
                if phase == Phase::Blocks {
                    self.decorate(i);
                }
                if let Some(r) = self.clip(i) {
                    let bx = self.frag(i).bx;
                    self.push(PaintKind::PushClip, r, bx, i);
                }
                stack.push(Step::Leave(i));
            } else if self.frag(i).flags & frag_flag::TABLE_GRID != 0 {
                stack.push(Step::Leave(i));
            }
            // Las rayas van justo encima del borde del contenedor, bajo todo lo de dentro.
            if phase == Phase::Blocks {
                self.rules(i);
            }
            if phase == Phase::Inline {
                let n = self.frag(i).lines.as_ref().map_or(0, |l| l.items.len() as u32);
                self.items(i, (0, n), false);
            }
            let kids = self.l.geo().children(i);
            let first = stack.len();
            for &k in kids {
                if self.detached(k) || !phase.wants(self.shared.parts[k as usize]) || self.l.is_island(self.frag(k).bx) {
                    continue;
                }
                let f = self.frag(k);
                let b = self.l.tree.b(f.bx);
                if f.flags & frag_flag::TABLE_GRID != 0 {
                    stack.push(Step::Enter(k));
                } else if b.is(FLOAT) {
                    if phase == Phase::Floats {
                        self.layer(k, false);
                    }
                } else if b.is(ITEM | MARKER_OUT) {
                    if phase == Phase::Inline {
                        self.layer(k, false);
                    }
                } else if !b.is(INLINE_LEVEL) {
                    stack.push(Step::Enter(k));
                }
            }
            stack[first..].reverse();
        }
    }

    fn table_borders(&mut self, i: u32, phase: Phase) {
        let f = self.frag(i);
        let some = f.extra.as_ref().is_some_and(|e| !e.edges.is_empty());
        if phase == Phase::Blocks && some {
            let (bx, r) = (f.bx, self.border_box(i));
            self.push(PaintKind::CollapsedBorders, r, bx, i);
        }
    }

    fn rules(&mut self, i: u32) {
        let f = self.frag(i);
        let shown = f.extra.as_ref().is_some_and(|e| e.gaps.is_some()) && self.l.tree.paint_style(f.bx).inherited.visibility == Visibility::Visible;
        if shown {
            let (bx, r) = (f.bx, self.border_box(i));
            self.push(PaintKind::ColumnRules, r, bx, i);
        }
    }

    /// Pinta los elementos de linea `range`. Con `own`, el primero es la caja que se pinta
    /// aparte y no se salta.
    fn items(&mut self, i: u32, range: (u32, u32), own: bool) {
        let o = self.shared.origin[i as usize];
        // Las lineas de escritura vertical se pintan en el espacio girado, en el que la linea va
        // hacia la derecha: (u, v) es (x, y) = (ancho - v, u) de la caja.
        let (turned, w) = (self.frag(i).flags & frag_flag::TURNED_LINES != 0, self.frag(i).w);
        let turn = turn_at(o, w);
        let mut inside = false;
        let mut k = range.0;
        while k < range.1 {
            let at = k;
            k += 1;
            let Some(it) = self.frag(i).lines.as_ref().map(|l| l.items[at as usize]) else {
                return;
            };
            let b = self.l.tree.b(it.bx);
            let visible = self.l.tree.paint_style(it.bx).inherited.visibility == Visibility::Visible;
            let kind = match it.kind {
                ItemKind::Box { items, open, close } => {
                    let apart = self.l.tree.paint_style(it.bx).layout.position != Position::Static || stacks(self.l.tree.paint_style(it.bx), b.flags, b.kind);
                    if apart && !(own && at == range.0) {
                        k += items;
                        continue;
                    }
                    PaintKind::InlineBox { open, close }
                }
                ItemKind::Text { start, end, .. } if start < end => PaintKind::Text,
                ItemKind::Text { .. } => continue,
                ItemKind::Extra { hyphen } => PaintKind::Extra { hyphen },
                ItemKind::Atomic { kid } => {
                    if std::mem::take(&mut inside) {
                        self.pop(PaintKind::PopTransform);
                    }
                    let c = self.l.geo().child(i, kid);
                    if let Some(c) = c.filter(|&c| !self.detached(c)) {
                        self.layer(c, false);
                    }
                    continue;
                }
            };
            if visible {
                // Las cajas en linea se pintan derechas; el texto, girado.
                let spun = turned && !matches!(kind, PaintKind::InlineBox { .. });
                if spun != inside {
                    if spun {
                        self.push_still(PaintKind::PushTransform(turn), Rect::default(), it.bx, i, TURN);
                    } else {
                        self.pop(PaintKind::PopTransform);
                    }
                    inside = spun;
                }
                let r = it.rect;
                if spun {
                    self.push_still(kind, Rect::new(r.y, w - r.x - r.w, r.h, r.w), it.bx, i, at);
                } else {
                    self.push(kind, r, it.bx, i);
                    if let Some(last) = self.out.last_mut() {
                        last.item = at;
                    }
                }
            }
        }
        if inside {
            self.pop(PaintKind::PopTransform);
        }
    }
}

/// Glifo de un tramo: indice en la fuente y posicion de su origen sobre la linea base.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct GlyphPos {
    pub id: u16,
    pub x: f32,
    pub y: f32,
}

/// Tramo de glifos listo para dibujar.
#[derive(Clone)]
pub struct GlyphRun<'a> {
    pub font: &'a crate::FontRef,
    pub glyphs: Vec<GlyphPos>,
    /// Linea base en las coordenadas del elemento de pintura.
    pub baseline: f32,
}

impl Layout {
    /// Lista de pintado con los desplazamientos actuales.
    pub fn paint(&self) -> &[PaintItem] {
        &self
            .painted
            .get_or_init(|| {
                self.lists.set(self.lists.get() + 1);
                match self.moved.take() {
                    Some(mut list) => {
                        self.reposition(&mut list);
                        list
                    }
                    None => {
                        self.built.set(self.built.get() + 1);
                        self.build_paint_from(0)
                    }
                }
            })
            .items
    }

    /// Pone al dia una lista tras desplazar algo: lo que hay en ella y su orden son los mismos, y
    /// solo cambian las esquinas de los fragmentos y las transformaciones que salen de ellas.
    fn reposition(&self, list: &mut Listed) {
        let g = self.geo();
        let origin = self.origins(g);
        for (item, local) in list.items.iter_mut().zip(&list.local) {
            let i = item.placed;
            if i == NONE {
                continue;
            }
            if let PaintKind::PushTransform(m) = &mut item.kind {
                *m = if item.item == TURN {
                    turn_at(origin[i as usize], self.frag(i).w)
                } else {
                    let up = g.placed[i as usize].parent;
                    self.paint_matrix(i, if up == NONE { (0.0, 0.0) } else { origin[up as usize] })
                };
            } else if !local.x.is_nan() {
                item.rect = place(*local, origin[i as usize]);
            }
        }
    }

    /// La lista del viewport (`top` 0), o la de la raiz aparte cuyo fragmento es `top`.
    pub(crate) fn build_paint_from(&self, top: u32) -> Listed {
        if self.geo().placed.is_empty() {
            return Listed::default();
        }
        // Solo se guarda si hay raices aparte que lo vayan a pedir otra vez.
        let once;
        let shared = if self.tree.islands.is_empty() {
            once = self.prepare();
            &once
        } else {
            self.prepared.get_or_init(|| self.prepare())
        };
        let mut p = self.painter(shared, top != 0);
        // Con raices aparte, anclas o caras de espaldas, desplazar puede cambiar algo mas que las
        // posiciones: esa lista no se podra mover.
        let movable = top == 0 && self.tree.islands.is_empty() && self.tree.anchored.is_empty() && shared.turned.is_empty();
        if top == 0 {
            p.out.reserve(self.listed.get());
        }
        if movable {
            p.local = Some(Vec::with_capacity(self.listed.get()));
        }
        if top != 0 {
            p.layer(top, true);
        } else if self.tree.root != NONE {
            p.canvas = self.canvas_source();
            let r = Rect::new(0.0, 0.0, self.viewport.0, self.viewport.1);
            let source = if p.canvas == NONE { self.tree.root } else { p.canvas };
            p.push(PaintKind::Canvas, r, source, NONE);
            p.layer(0, true);
        }
        if !shared.turned.is_empty() {
            // Sin pintarse tampoco se le puede apuntar.
            p.out.retain(|i| !draws(&i.kind) || !shared.turned.get(i.placed as usize).copied().unwrap_or(false));
        }
        if top == 0 {
            self.listed.set(p.out.len());
        }
        Listed { items: p.out, local: p.local.unwrap_or_default() }
    }

    /// La matriz del `PushTransform` del fragmento colocado `i`, cuyo padre empieza en `up`.
    fn paint_matrix(&self, i: u32, up: (f32, f32)) -> Affine {
        let g = self.geo();
        let f = self.frag(i);
        let st = self.tree.paint_style(f.bx);
        let at = self.offset(g, i);
        Affine::translate(up.0 + at.0, up.1 + at.1).then_outer(transform_of(st, reference_box(st, f), self.motion(g, i)))
    }

    /// La esquina de `i` en el espacio de su ancestro transformado mas cercano (ver
    /// [`Prepared::origin`]).
    fn paint_origin(&self, mut i: u32) -> (f32, f32) {
        let g = self.geo();
        let mut o = (0.0, 0.0);
        while i != NONE {
            let p = g.placed[i as usize];
            let f = self.store.get(p.frag);
            let root = f.flags & (frag_flag::VIEWPORT | frag_flag::TABLE_GRID) != 0;
            if p.parent == NONE || (!root && (has_transform(self.tree.paint_style(f.bx)) || self.is_island(f.bx))) {
                break;
            }
            let d = self.offset(g, i);
            o = (o.0 + d.0, o.1 + d.1);
            i = p.parent;
        }
        o
    }

    /// Las cajas de `boxes` solo cambiaron de matriz: se ponen en la lista ya hecha.
    pub(crate) fn repaint_matrices(&mut self, boxes: &std::collections::HashSet<u32>) {
        let Some(mut list) = self.painted.take() else { return };
        for item in &mut list.items {
            if matches!(item.kind, PaintKind::PushTransform(_)) && boxes.contains(&item.bx) {
                let up = self.geo().placed[item.placed as usize].parent;
                item.kind = PaintKind::PushTransform(self.paint_matrix(item.placed, self.paint_origin(up)));
            }
        }
        let _ = self.painted.set(list);
    }

    fn painter<'a>(&'a self, shared: &'a Prepared, island: bool) -> Painter<'a> {
        Painter { l: self, shared, out: Vec::new(), local: None, canvas: NONE, transforms: 0, island }
    }

    /// Lo que hay que saber del arbol entero para pintar cualquiera de sus partes.
    fn prepare(&self) -> Prepared {
        let g = self.geo();
        self.visited.set(self.visited.get() + g.placed.len() as u64);
        let origin = self.origins(g);
        let mut order = vec![0; self.tree.boxes.len()];
        let mut stack: Vec<u32> = (self.tree.root != NONE).then_some(self.tree.root).into_iter().collect();
        let mut n = 0;
        while let Some(b) = stack.pop() {
            order[b as usize] = n;
            n += 1;
            stack.extend(self.tree.b(b).raw.iter().rev());
        }
        // Las cajas de una primera letra no estan entre las hijas de nadie: van con su texto.
        for (&text, l) in &self.tree.letters {
            order[l.bx as usize] = order[text as usize];
            order[l.piece as usize] = order[text as usize];
        }
        let mut unseen = self.back_faces();
        if !self.tree.anchored.is_empty() {
            // Lo que `position-visibility` oculta tampoco se pinta, con todo lo de dentro.
            let hidden = self.hidden_anchored(g, &order);
            if !hidden.is_empty() {
                unseen.resize(g.placed.len(), false);
                for (i, p) in g.placed.iter().enumerate() {
                    unseen[i] |= hidden.contains(&self.store.get(p.frag).bx) || (p.parent != NONE && unseen[p.parent as usize]);
                }
            }
        }
        let mut shared = Prepared { origin, order, turned: unseen, parts: self.paint_parts(g), ..Prepared::default() };
        let (strays, escaped) = self.painter(&shared, false).find_strays();
        (shared.strays, shared.escaped) = (strays, escaped);
        shared
    }

    /// La esquina de cada fragmento en el espacio de su ancestro transformado mas cercano.
    fn origins(&self, g: &crate::query::Geometry) -> Vec<(f32, f32)> {
        let mut origin = Vec::with_capacity(g.placed.len());
        for (i, p) in g.placed.iter().enumerate() {
            let f = self.store.get(p.frag);
            let root = f.flags & (frag_flag::VIEWPORT | frag_flag::TABLE_GRID) != 0;
            // Una raiz aparte tiene coordenadas propias, como lo transformado.
            if p.parent == NONE || (!root && (has_transform(self.tree.paint_style(f.bx)) || self.is_island(f.bx))) {
                origin.push((0.0, 0.0));
                continue;
            }
            let (up, d): ((f32, f32), _) = (origin[p.parent as usize], self.offset(g, i as u32));
            origin.push((up.0 + d.0, up.1 + d.1));
        }
        origin
    }

    /// Los bits de [`part`] de cada fragmento: se miran una vez, no en cada fase de cada contexto.
    fn paint_parts(&self, g: &crate::query::Geometry) -> Vec<u8> {
        let mut parts = vec![0; g.placed.len()];
        // Los hijos van detras de su padre: al reves, cada uno llega a el ya completo.
        for (i, p) in g.placed.iter().enumerate().rev() {
            let f = self.store.get(p.frag);
            // El del viewport de un documento sin cajas no tiene ninguna.
            if f.bx != NONE {
                let b = self.tree.b(f.bx);
                let st = self.tree.paint_style(f.bx);
                let apart = f.flags & (frag_flag::VIEWPORT | frag_flag::TABLE_GRID) == 0
                    && b.part != Part::Anonymous
                    && (st.layout.position != Position::Static || stacks(st, b.flags, b.kind));
                // El contorno del `<summary>` del navegador es el de su `<details>`.
                let owner = if b.part == Part::Summary && b.parent != NONE { self.tree.paint_style(b.parent) } else { st };
                let bit = |on: bool, bit: u8| if on { bit } else { 0 };
                parts[i] |= bit(apart, part::APART)
                    | bit(b.is(FLOAT), part::FLOATS)
                    | bit(f.lines.is_some() || b.is(ITEM | MARKER_OUT), part::INLINE)
                    | bit(f.gutter.0 > 0.0 || f.gutter.1 > 0.0 || owner.surround.outline_style != OutlineStyle::None, part::OUTLINE);
            }
            if p.parent != NONE {
                parts[p.parent as usize] |= parts[i] & !part::APART;
            }
        }
        parts
    }

    /// La caja `b` es una raiz aparte: no se pinta con lo demas.
    fn is_island(&self, b: u32) -> bool {
        !self.tree.islands.is_empty() && self.tree.b(b).is(ISLAND)
    }

    /// Caja cuyo fondo cubre el lienzo: la raiz, o el `<body>` si la raiz no tiene.
    fn canvas_source(&self) -> u32 {
        let empty = |b: u32| {
            let bg = &self.tree.paint_style(b).background;
            bg.background_image.iter().all(|i| *i == Image::None) && self.tree.paint_style(b).resolve_color(&bg.background_color).alpha == 0.0
        };
        if !empty(self.tree.root) {
            return self.tree.root;
        }
        let raw = &self.tree.b(self.tree.root).raw;
        let body = raw.iter().copied().find(|&c| self.tree.body == Some(c));
        body.unwrap_or(self.tree.root)
    }

    pub(crate) fn overflow_of(&self, b: u32) -> (Overflow, Overflow) {
        let x = self.tree.b(b);
        if x.is(OVERFLOW_TO_VIEWPORT) || x.kind == Kind::Inline {
            return (Overflow::Visible, Overflow::Visible);
        }
        let l = &self.tree.paint_style(b).layout;
        let paint = crate::engine::containment(self.tree.paint_style(b)).any(Contain::PAINT);
        if x.kind == Kind::Table && !paint {
            // Una tabla solo puede recortar, no desplazar su contenido.
            let cut = |o| matches!(o, Overflow::Hidden | Overflow::Clip);
            let o = if cut(l.overflow_x) && cut(l.overflow_y) { Overflow::Clip } else { Overflow::Visible };
            return (o, o);
        }
        // La contencion de pintura recorta a la caja de relleno, aunque no desplace.
        let cut = |o| if paint && o == Overflow::Visible { Overflow::Clip } else { o };
        (cut(l.overflow_x), cut(l.overflow_y))
    }

    /// Nodo del que sale un elemento de pintura y que parte de el.
    pub fn paint_source(&self, i: &PaintItem) -> Option<(NodeId, Part)> {
        if i.bx == NONE {
            return None;
        }
        let b = self.tree.b(i.bx);
        b.node.map(|n| (n, b.part))
    }

    /// Estilo con el que se pinta. Los colores de enlaces visitados los da
    /// `StyleEngine::visited_colors`.
    pub fn paint_style(&self, i: &PaintItem) -> Option<&ComputedStyle> {
        (i.bx != NONE).then(|| &**self.tree.paint_style(i.bx))
    }

    /// El elemento es de una linea de escritura vertical: su texto va dentro de un giro de un
    /// cuarto de vuelta, y los lados de una caja en linea son el de arriba y el de abajo.
    pub fn turned(&self, i: &PaintItem) -> bool {
        self.frag_at(i.placed).is_some_and(|f| f.flags & frag_flag::TURNED_LINES != 0)
    }

    /// Glifos de un elemento [`PaintKind::Text`].
    pub fn glyph_run(&self, i: &PaintItem) -> Option<GlyphRun<'_>> {
        let f = self.frag_at(i.placed)?;
        let l = f.lines.as_ref()?;
        let it = l.items.get(i.item as usize)?;
        let ItemKind::Text { run, start, end } = it.kind else {
            return None;
        };
        let c = self.tree.b(f.bx).inline.as_ref()?;
        let line = l.lines.iter().find(|l| l.items.contains(&i.item))?;
        let r = c.runs.get(run as usize)?;
        let baseline = i.rect.y + it.ascent;
        let mut x = i.rect.x;
        // Con puntos suspensivos el tramo puede empezar despues del principio del rectangulo.
        if r.rtl() {
            let w: f32 = self.advances(c, r, (start, end), line.justify);
            x = i.rect.right() - w;
        }
        let first = c.offsets.partition_point(|o| o.0 < start);
        let mut offs = c.offsets[first..].iter().peekable();
        let mut glyphs = Vec::with_capacity((end - start) as usize);
        for k in start..end {
            let g = c.glyphs[k as usize];
            let (mut dx, mut dy) = (0.0, 0.0);
            if let Some(o) = offs.next_if(|o| o.0 == k) {
                (dx, dy) = (o.1, o.2);
            }
            glyphs.push(GlyphPos { id: g.id, x: x + dx, y: baseline + dy });
            x += g.advance + if c.is_space(r, &g) { line.justify } else { 0.0 };
        }
        Some(GlyphRun { font: self.text.fonts.get(r.font as usize)?, glyphs, baseline })
    }

    /// Centros horizontales de los caracteres de un tramo que llevan marca de `text-emphasis`:
    /// todos menos los espacios y la puntuacion.
    pub fn emphasis_centers(&self, i: &PaintItem) -> Vec<f32> {
        let Some(run) = self.glyph_run(i) else { return Vec::new() };
        let Some((c, r, start, end)) = self.frag_at(i.placed).and_then(|f| {
            let it = f.lines.as_ref()?.items.get(i.item as usize)?;
            let ItemKind::Text { run, start, end } = it.kind else { return None };
            let c = self.tree.b(f.bx).inline.as_ref()?;
            Some((c, c.runs.get(run as usize)?, start, end))
        }) else {
            return Vec::new();
        };
        // Los glifos de un mismo grupo de caracteres comparten marca.
        let mut groups: Vec<(u16, f32, f32)> = Vec::new();
        for (k, at) in (start..end).zip(&run.glyphs) {
            let g = c.glyphs[k as usize];
            match groups.last_mut() {
                Some(last) if last.0 == g.cluster => last.2 += g.advance,
                _ => groups.push((g.cluster, at.x, g.advance)),
            }
        }
        let marked = |cluster: u16| {
            let text = c.text.get((r.start + u32::from(cluster)) as usize..);
            text.and_then(|t| t.chars().next()).is_some_and(takes_emphasis)
        };
        groups.into_iter().filter(|g| marked(g.0)).map(|g| g.1 + g.2 / 2.0).collect()
    }

    /// Bordes colapsados de una tabla: rectangulo, estilo del que se toman color y trazo, y
    /// lado (0 arriba, 1 derecha, 2 abajo, 3 izquierda).
    pub fn collapsed_borders(&self, i: &PaintItem) -> Vec<(Rect, &ComputedStyle, u8)> {
        self.collapsed_borders_near(i, |_| true)
    }

    /// Como [`Self::collapsed_borders`], solo los segmentos que acepte `near`: la tabla entera
    /// tiene aqui los suyos, y de los descartados no se busca ni el estilo.
    pub fn collapsed_borders_near(&self, i: &PaintItem, near: impl Fn(&Rect) -> bool) -> Vec<(Rect, &ComputedStyle, u8)> {
        let Some(e) = self.frag_at(i.placed).and_then(|f| f.extra.as_ref()) else {
            return Vec::new();
        };
        e.edges
            .iter()
            .filter_map(|e| {
                let r = crate::table::edge_rect(e).shift(i.rect.x, i.rect.y);
                near(&r).then(|| (r, &**self.tree.paint_style(e.bx), e.side))
            })
            .collect()
    }

    /// Las rayas de un elemento, el estilo de su caja y lo que se ha desplazado su contenido.
    pub(crate) fn gaps_of(&self, i: &PaintItem) -> Option<(&ComputedStyle, &crate::gaps::Gaps, (f32, f32))> {
        let f = self.frag_at(i.placed)?;
        Some((self.tree.paint_style(f.bx), f.extra.as_ref()?.gaps.as_ref()?, self.scroll_of(f)))
    }
}

/// Ni los espacios, ni los controles, ni la puntuacion llevan marca de enfasis (CSS Text
/// Decoration 3, 3.1); los signos que son letras de hecho (`#`, `%`, `&`, `@`) si.
fn takes_emphasis(c: char) -> bool {
    let punct = matches!(c, '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}'
        | '\u{FF01}'..='\u{FF0F}' | '\u{FF1A}'..='\u{FF1F}' | '\u{00A1}' | '\u{00BF}' | '\u{00AB}' | '\u{00BB}' | '\u{00B7}')
        || (c.is_ascii_punctuation() && !matches!(c, '#' | '%' | '&' | '@'));
    // Los no-caracteres no estan asignados (categoria Cn).
    let unassigned = u32::from(c) & 0xFFFE == 0xFFFE || matches!(c, '\u{FDD0}'..='\u{FDEF}');
    !(c.is_whitespace() || c.is_control() || punct || unassigned)
}
