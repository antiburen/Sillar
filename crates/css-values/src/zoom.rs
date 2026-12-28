//! `zoom` (css-viewport-1): el factor de un elemento y sus antepasados multiplica todas sus
//! longitudes usadas.
//!
//! La cascada calcula el estilo como siempre y despues saca de el el usado, con las longitudes
//! multiplicadas: es el que leen el layout y la pintura. El computado, sin multiplicar, queda
//! dentro ([`ComputedStyle::unzoomed`]) para la herencia y `getComputedStyle`.

use crate::anchor::AnchorFn;
use crate::calc::{CalcNode, LengthPercentage as Lp, Range, parse_number_or_percent};
use crate::context::Ctx;
use crate::motion::{OffsetAnchor, OffsetPath, OffsetPosition, PathShape};
use crate::parser::Parser;
use crate::properties::{ComputedStyle, LonghandId, PropertyValue};
use crate::shape::{ShapeCommand, ShapeCommand as C};
use crate::util::write_number;
use crate::values::*;
use std::rc::Rc;

/// Limites del zoom efectivo: lo anidado se multiplica, y es dato de la pagina.
const MIN_ZOOM: f32 = 0.001;
const MAX_ZOOM: f32 = 1000.0;

/// El valor de `zoom`: un numero (`normal` y `0` valen 1). En un estilo usado lleva ademas lo
/// que se aplico.
#[derive(Clone, PartialEq, Debug)]
pub struct Zoom {
    pub value: f32,
    used: Option<Rc<Zoomed>>,
}

#[derive(Clone, PartialEq, Debug)]
struct Zoomed {
    /// El producto de los `zoom` propio y de los antepasados.
    effective: f32,
    /// Lo que multiplica las longitudes: dentro de un `<svg>` ya va escalado su lienzo.
    factor: f32,
    /// El zoom efectivo del `<svg>` mas externo que lo contiene (1 fuera).
    canvas: f32,
    /// Es un `<svg>`.
    svg: bool,
    plain: Rc<ComputedStyle>,
}

impl Zoom {
    pub const NORMAL: Self = Self { value: 1.0, used: None };

    pub fn new(value: f32) -> Self {
        // css-viewport-1: 0 se trata como 1.
        let value = if value > 0.0 { value.min(MAX_ZOOM) } else { 1.0 };
        Self { value, used: None }
    }
}

impl CssValue for Zoom {
    fn parse(p: &mut Parser, cx: &Ctx) -> Option<Self> {
        if p.keyword("normal") {
            return Some(Self::NORMAL);
        }
        parse_number_or_percent(p, cx, Range::NonNegative).map(Self::new)
    }

    fn write(&self, out: &mut String) {
        write_number(self.value, out);
    }

    fn lerp(&self, other: &Self, t: f32) -> Option<Self> {
        // Fuera de [0, 1] puede llegar a cero, que vale 1 como al leerlo, aunque el redondeo
        // de `t` deje un resto.
        let value = self.value + (other.value - self.value) * t;
        Some(Self::new(if value < 1e-5 { 0.0 } else { value }))
    }

    fn add(&self, over: &Self) -> Option<Self> {
        Some(Self::new(self.value + over.value))
    }
}

impl ComputedStyle {
    /// El estilo computado, sin el `zoom` aplicado.
    pub fn unzoomed(&self) -> &ComputedStyle {
        self.rare_box.zoom.used.as_ref().map_or(self, |z| &z.plain)
    }

    /// Un ajuste posterior a la cascada, en el usado y en el computado que lleva dentro.
    #[doc(hidden)] // interno de sillar-css
    pub fn adjust_both(&mut self, f: impl Fn(&mut ComputedStyle)) {
        f(self);
        if self.rare_box.zoom.used.is_some()
            && let Some(z) = Rc::make_mut(&mut self.rare_box).zoom.used.as_mut()
        {
            f(Rc::make_mut(&mut Rc::make_mut(z).plain));
        }
    }

    /// El zoom efectivo.
    pub fn effective_zoom(&self) -> f32 {
        self.rare_box.zoom.used.as_ref().map_or(1.0, |z| z.effective)
    }

    /// Lo que multiplica las longitudes de este estilo: el zoom efectivo, salvo dentro de SVG.
    pub fn zoom_factor(&self) -> f32 {
        self.rare_box.zoom.used.as_ref().map_or(1.0, |z| z.factor)
    }

    /// Convierte el estilo computado en el usado. `parent` es el usado del padre; `svg`, si el
    /// elemento es un `<svg>`.
    #[doc(hidden)] // interno de sillar-css
    pub fn apply_zoom(&mut self, parent: Option<&ComputedStyle>, svg: bool) {
        let above = parent.and_then(|p| p.rare_box.zoom.used.as_deref());
        let own = self.rare_box.zoom.value;
        if above.is_none() && own == 1.0 {
            return;
        }
        let effective = (above.map_or(1.0, |z| z.effective) * own).clamp(MIN_ZOOM, MAX_ZOOM);
        let canvas = above.map_or(1.0, |z| if z.svg && z.canvas == 1.0 { z.effective } else { z.canvas });
        let factor = effective / canvas;
        if effective == 1.0 && factor == 1.0 {
            return;
        }
        let plain = Rc::new(self.clone());
        if factor != 1.0 {
            for &id in ZOOMED {
                if let Some(v) = self.get_physical(id).and_then(|v| zoom_value(v, factor)) {
                    self.set(v);
                }
            }
        }
        // Lo heredado sin cambios se comparte tambien ya multiplicado.
        if let Some(p) = parent.filter(|p| p.zoom_factor() == factor) {
            let q = p.unzoomed();
            if Rc::ptr_eq(&plain.font, &q.font) {
                self.font = p.font.clone();
            }
            if Rc::ptr_eq(&plain.text, &q.text) {
                self.text = p.text.clone();
            }
            if Rc::ptr_eq(&plain.inherited, &q.inherited) {
                self.inherited = p.inherited.clone();
            }
            if Rc::ptr_eq(&plain.rare, &q.rare) {
                self.rare = p.rare.clone();
            }
        }
        Rc::make_mut(&mut self.rare_box).zoom.used = Some(Rc::new(Zoomed { effective, factor, canvas, svg, plain }));
    }
}

/// Las propiedades cuyo valor puede llevar longitudes.
const ZOOMED: &[LonghandId] = {
    use LonghandId as I;
    &[
        I::top,
        I::right,
        I::bottom,
        I::left,
        I::width,
        I::height,
        I::min_width,
        I::min_height,
        I::max_width,
        I::max_height,
        I::vertical_align,
        I::object_position,
        I::margin_top,
        I::margin_right,
        I::margin_bottom,
        I::margin_left,
        I::padding_top,
        I::padding_right,
        I::padding_bottom,
        I::padding_left,
        I::border_top_width,
        I::border_right_width,
        I::border_bottom_width,
        I::border_left_width,
        I::border_top_left_radius,
        I::border_top_right_radius,
        I::border_bottom_right_radius,
        I::border_bottom_left_radius,
        I::outline_width,
        I::outline_offset,
        I::border_image_source,
        I::border_image_width,
        I::border_image_outset,
        I::background_image,
        I::background_position_x,
        I::background_position_y,
        I::background_size,
        I::mask_image,
        I::mask_position_x,
        I::mask_position_y,
        I::mask_size,
        I::font_size,
        I::line_height,
        I::letter_spacing,
        I::word_spacing,
        I::text_indent,
        I::tab_size,
        I::text_shadow,
        I::text_underline_offset,
        I::list_style_image,
        I::border_spacing,
        I::flex_basis,
        I::row_gap,
        I::column_gap,
        I::grid_template_columns,
        I::grid_template_rows,
        I::grid_auto_columns,
        I::grid_auto_rows,
        I::transform,
        I::transform_origin,
        I::perspective,
        I::perspective_origin,
        I::translate,
        I::offset_path,
        I::offset_distance,
        I::offset_anchor,
        I::offset_position,
        I::filter,
        I::backdrop_filter,
        I::box_shadow,
        I::clip,
        I::clip_path,
        I::view_timeline_inset,
        I::animation_range_start,
        I::animation_range_end,
        I::content,
        I::text_decoration_thickness,
        I::scroll_padding_top,
        I::scroll_padding_right,
        I::scroll_padding_bottom,
        I::scroll_padding_left,
        I::scroll_margin_top,
        I::scroll_margin_right,
        I::scroll_margin_bottom,
        I::scroll_margin_left,
        I::column_width,
        I::column_rule_width,
        I::row_rule_width,
        I::column_rule_inset_cap_start,
        I::column_rule_inset_cap_end,
        I::column_rule_inset_junction_start,
        I::column_rule_inset_junction_end,
        I::row_rule_inset_cap_start,
        I::row_rule_inset_cap_end,
        I::row_rule_inset_junction_start,
        I::row_rule_inset_junction_end,
        I::stroke_width,
        I::stroke_dasharray,
        I::stroke_dashoffset,
        I::webkit_text_stroke_width,
        I::svg_d,
        I::cx,
        I::cy,
        I::svg_r,
        I::rx,
        I::ry,
        I::svg_x,
        I::svg_y,
        I::contain_intrinsic_width,
        I::contain_intrinsic_height,
        I::shape_outside,
        I::shape_margin,
    ]
};

/// `v` con sus longitudes por `k`; `None` si no es de una propiedad que las lleve.
fn zoom_value(v: PropertyValue, k: f32) -> Option<PropertyValue> {
    use PropertyValue as V;
    let px = |l: Length| Length(l.0 * k);
    // Los bordes usados se ajustan como los coloca el reparto: por encima de uno truncan y nunca
    // desaparecen. Sin esto, la caja de contenido de un control no cuadra con su caja.
    let border = |w: Length| {
        let w = w.0 * k;
        Length(if w > 0.0 && w < 1.0 { 1.0 } else { w.floor() })
    };
    let l = |v: &Lp| lp(v, k);
    let auto = |a: AutoLength| match a {
        AutoLength::Length(x) => AutoLength::Length(l(&x)),
        a => a,
    };
    let size = |s: Size| match s {
        Size::Length(x) => Size::Length(l(&x)),
        Size::FitContentLimit(x) => Size::FitContentLimit(l(&x)),
        s => s,
    };
    let spacing = |s: Spacing| match s {
        Spacing::Length(x) => Spacing::Length(l(&x)),
        s => s,
    };
    let pair = |p: &Pair| Pair { x: l(&p.x), y: l(&p.y) };
    let svg = |x: &SvgLength| SvgLength { value: l(&x.value), number: x.number };
    let radius = |r: SvgRadius| match r {
        SvgRadius::Length(x) => SvgRadius::Length(svg(&x)),
        r => r,
    };
    let positions = |list: List<Lp>| List::from(list.iter().map(l).collect::<Vec<_>>());
    let images = |list: List<Image>| List::from(list.iter().map(|i| image(i, k)).collect::<Vec<_>>());
    let sizes = |list: List<BgSize>| {
        let one = |s: &BgSize| match s {
            BgSize::Size(x, y) => BgSize::Size(auto(x.clone()), auto(y.clone())),
            s => s.clone(),
        };
        List::from(list.iter().map(one).collect::<Vec<_>>())
    };
    let shadows = |list: List<Shadow>| List::from(list.iter().map(|s| shadow(s, k)).collect::<Vec<_>>());
    let filters = |list: List<FilterOp>| {
        let one = |f: &FilterOp| match f {
            FilterOp::Blur(r) => FilterOp::Blur(r * k),
            FilterOp::DropShadow(s) => FilterOp::DropShadow(shadow(s, k)),
            f => f.clone(),
        };
        List::from(list.iter().map(one).collect::<Vec<_>>())
    };
    let sides = |mut s: ImageSides| {
        for side in &mut s.sides {
            if let ImageSide::Length(x) = side {
                *x = l(x);
            }
        }
        s
    };
    let tracks = |list: List<TrackSize>| List::from(list.iter().map(|t| track(t, k)).collect::<Vec<_>>());
    let template = |t: GridTemplate| match t {
        GridTemplate::Tracks(i) => GridTemplate::Tracks(items(&i, k)),
        GridTemplate::Subgrid(i) => GridTemplate::Subgrid(items(&i, k)),
        t => t,
    };
    let range = |r: &RangeBound| RangeBound(r.0.as_ref().map(|(n, x)| (*n, l(x))));
    Some(match v {
        V::top(x) => V::top(auto(x)),
        V::right(x) => V::right(auto(x)),
        V::bottom(x) => V::bottom(auto(x)),
        V::left(x) => V::left(auto(x)),
        V::width(x) => V::width(size(x)),
        V::height(x) => V::height(size(x)),
        V::min_width(x) => V::min_width(size(x)),
        V::min_height(x) => V::min_height(size(x)),
        V::max_width(x) => V::max_width(size(x)),
        V::max_height(x) => V::max_height(size(x)),
        V::flex_basis(x) => V::flex_basis(size(x)),
        V::vertical_align(VerticalAlign::Length(x)) => V::vertical_align(VerticalAlign::Length(l(&x))),
        V::object_position(p) => V::object_position(point(&p, k)),
        V::margin_top(x) => V::margin_top(auto(x)),
        V::margin_right(x) => V::margin_right(auto(x)),
        V::margin_bottom(x) => V::margin_bottom(auto(x)),
        V::margin_left(x) => V::margin_left(auto(x)),
        V::padding_top(x) => V::padding_top(l(&x)),
        V::padding_right(x) => V::padding_right(l(&x)),
        V::padding_bottom(x) => V::padding_bottom(l(&x)),
        V::padding_left(x) => V::padding_left(l(&x)),
        V::border_top_width(x) => V::border_top_width(border(x)),
        V::border_right_width(x) => V::border_right_width(border(x)),
        V::border_bottom_width(x) => V::border_bottom_width(border(x)),
        V::border_left_width(x) => V::border_left_width(border(x)),
        V::border_top_left_radius(p) => V::border_top_left_radius(pair(&p)),
        V::border_top_right_radius(p) => V::border_top_right_radius(pair(&p)),
        V::border_bottom_right_radius(p) => V::border_bottom_right_radius(pair(&p)),
        V::border_bottom_left_radius(p) => V::border_bottom_left_radius(pair(&p)),
        V::border_spacing(p) => V::border_spacing(pair(&p)),
        V::outline_width(x) => V::outline_width(px(x)),
        V::outline_offset(x) => V::outline_offset(px(x)),
        V::column_rule_width(x) => V::column_rule_width(x.map(|w| px(*w))),
        V::row_rule_width(x) => V::row_rule_width(x.map(|w| px(*w))),
        V::column_rule_inset_cap_start(x) => V::column_rule_inset_cap_start(x.map(|v| l(&v))),
        V::column_rule_inset_cap_end(x) => V::column_rule_inset_cap_end(x.map(|v| l(&v))),
        V::column_rule_inset_junction_start(x) => V::column_rule_inset_junction_start(x.map(|v| l(&v))),
        V::column_rule_inset_junction_end(x) => V::column_rule_inset_junction_end(x.map(|v| l(&v))),
        V::row_rule_inset_cap_start(x) => V::row_rule_inset_cap_start(x.map(|v| l(&v))),
        V::row_rule_inset_cap_end(x) => V::row_rule_inset_cap_end(x.map(|v| l(&v))),
        V::row_rule_inset_junction_start(x) => V::row_rule_inset_junction_start(x.map(|v| l(&v))),
        V::row_rule_inset_junction_end(x) => V::row_rule_inset_junction_end(x.map(|v| l(&v))),
        V::webkit_text_stroke_width(x) => V::webkit_text_stroke_width(px(x)),
        V::font_size(x) => V::font_size(px(x)),
        V::scroll_margin_top(x) => V::scroll_margin_top(px(x)),
        V::scroll_margin_right(x) => V::scroll_margin_right(px(x)),
        V::scroll_margin_bottom(x) => V::scroll_margin_bottom(px(x)),
        V::scroll_margin_left(x) => V::scroll_margin_left(px(x)),
        V::scroll_padding_top(x) => V::scroll_padding_top(auto(x)),
        V::scroll_padding_right(x) => V::scroll_padding_right(auto(x)),
        V::scroll_padding_bottom(x) => V::scroll_padding_bottom(auto(x)),
        V::scroll_padding_left(x) => V::scroll_padding_left(auto(x)),
        V::column_width(x) => V::column_width(auto(x)),
        V::perspective(x) => V::perspective(auto(x)),
        V::text_underline_offset(x) => V::text_underline_offset(auto(x)),
        V::text_decoration_thickness(x) => V::text_decoration_thickness(auto(x)),
        V::border_image_source(i) => V::border_image_source(image(&i, k)),
        V::list_style_image(i) => V::list_style_image(image(&i, k)),
        V::border_image_width(s) => V::border_image_width(sides(s)),
        V::border_image_outset(s) => V::border_image_outset(sides(s)),
        V::background_image(x) => V::background_image(images(x)),
        V::mask_image(x) => V::mask_image(images(x)),
        V::background_position_x(x) => V::background_position_x(positions(x)),
        V::background_position_y(x) => V::background_position_y(positions(x)),
        V::mask_position_x(x) => V::mask_position_x(positions(x)),
        V::mask_position_y(x) => V::mask_position_y(positions(x)),
        V::background_size(x) => V::background_size(sizes(x)),
        V::mask_size(x) => V::mask_size(sizes(x)),
        V::line_height(LineHeight::Length(n)) => V::line_height(LineHeight::Length(n * k)),
        V::tab_size(TabSize::Length(n)) => V::tab_size(TabSize::Length(n * k)),
        V::letter_spacing(x) => V::letter_spacing(spacing(x)),
        V::word_spacing(x) => V::word_spacing(spacing(x)),
        V::row_gap(x) => V::row_gap(spacing(x)),
        V::column_gap(x) => V::column_gap(spacing(x)),
        V::text_indent(x) => V::text_indent(l(&x)),
        V::offset_distance(x) => V::offset_distance(l(&x)),
        V::text_shadow(x) => V::text_shadow(shadows(x)),
        V::box_shadow(x) => V::box_shadow(shadows(x)),
        V::filter(x) => V::filter(filters(x)),
        V::backdrop_filter(x) => V::backdrop_filter(filters(x)),
        V::grid_template_columns(t) => V::grid_template_columns(template(t)),
        V::grid_template_rows(t) => V::grid_template_rows(template(t)),
        V::grid_auto_columns(x) => V::grid_auto_columns(tracks(x)),
        V::grid_auto_rows(x) => V::grid_auto_rows(tracks(x)),
        V::transform(t) => V::transform(Transform(t.0.iter().map(|o| transform(o, k)).collect())),
        V::translate(t) => V::translate(SingleTransform(t.0.map(|o| transform(&o, k)))),
        V::transform_origin(p) => V::transform_origin(point(&p, k)),
        V::perspective_origin(p) => V::perspective_origin(point(&p, k)),
        V::offset_anchor(OffsetAnchor::At(p)) => V::offset_anchor(OffsetAnchor::At(point(&p, k))),
        V::offset_position(OffsetPosition::At(p)) => V::offset_position(OffsetPosition::At(point(&p, k))),
        V::offset_path(p) => V::offset_path(offset_path(&p, k)),
        V::clip(Clip::Rect(r)) => V::clip(Clip::Rect(Box::new((*r).map(auto)))),
        V::clip_path(ClipPath::Shape(s, b)) => V::clip_path(ClipPath::Shape(Rc::new(basic(&s, k)), b)),
        V::shape_outside(ShapeOutside::Shape { shape, positioned, reference }) => {
            V::shape_outside(ShapeOutside::Shape { shape: Rc::new(basic(&shape, k)), positioned, reference })
        }
        V::shape_outside(ShapeOutside::Image(i)) => V::shape_outside(ShapeOutside::Image(image(&i, k))),
        V::shape_margin(m) => V::shape_margin(ShapeMargin(l(&m.0))),
        V::view_timeline_inset(x) => {
            let one = |i: &ViewInset| ViewInset { start: i.start.as_ref().map(l), end: i.end.as_ref().map(l) };
            V::view_timeline_inset(List::from(x.iter().map(one).collect::<Vec<_>>()))
        }
        V::animation_range_start(x) => V::animation_range_start(List::from(x.iter().map(|r| AnimationRangeStart(range(&r.0))).collect::<Vec<_>>())),
        V::animation_range_end(x) => V::animation_range_end(List::from(x.iter().map(|r| AnimationRangeEnd(range(&r.0))).collect::<Vec<_>>())),
        V::content(Content::Items(items)) => {
            let one = |i: &ContentItem| match i {
                ContentItem::Image(i) => ContentItem::Image(image(i, k)),
                i => i.clone(),
            };
            V::content(Content::Items(items.iter().map(one).collect()))
        }
        V::stroke_width(x) => V::stroke_width(svg(&x)),
        V::stroke_dashoffset(x) => V::stroke_dashoffset(svg(&x)),
        V::stroke_dasharray(d) => V::stroke_dasharray(DashArray(d.0.iter().map(svg).collect())),
        V::cx(x) => V::cx(svg(&x)),
        V::cy(x) => V::cy(svg(&x)),
        V::svg_r(x) => V::svg_r(svg(&x)),
        V::svg_x(x) => V::svg_x(svg(&x)),
        V::svg_y(x) => V::svg_y(svg(&x)),
        V::rx(r) => V::rx(radius(r)),
        V::ry(r) => V::ry(radius(r)),
        V::svg_d(d) => V::svg_d(path(&d, k)),
        V::contain_intrinsic_width(c) => V::contain_intrinsic_width(ContainIntrinsic { size: c.size.map(px), ..c }),
        V::contain_intrinsic_height(c) => V::contain_intrinsic_height(ContainIntrinsic { size: c.size.map(px), ..c }),
        _ => return None,
    })
}

/// Los porcentajes no se tocan: se miden contra algo ya multiplicado.
fn lp(v: &Lp, k: f32) -> Lp {
    match v {
        Lp::Px(px) => Lp::Px(px * k),
        Lp::Percent(p) => Lp::Percent(*p),
        Lp::Calc(n) => Lp::Calc(Rc::new(node(n, k))),
    }
}

// La profundidad esta acotada al leer el valor.
fn node(n: &CalcNode, k: f32) -> CalcNode {
    match n {
        CalcNode::Linear { px, pct } => CalcNode::Linear { px: px * k, pct: *pct },
        CalcNode::Sum(v) => CalcNode::Sum(v.iter().map(|n| node(n, k)).collect()),
        CalcNode::Scale(n, j) => CalcNode::Scale(Box::new(node(n, k)), *j),
        CalcNode::Func(f, v) => CalcNode::Func(*f, v.iter().map(|n| node(n, k)).collect()),
        CalcNode::Anchor(a) => CalcNode::Anchor(Rc::new(AnchorFn { name: a.name.clone(), kind: a.kind, fallback: a.fallback.as_ref().map(|f| lp(f, k)) })),
        CalcNode::Size => CalcNode::Size,
    }
}

fn point(p: &Point, k: f32) -> Point {
    Point { x: lp(&p.x, k), y: lp(&p.y, k) }
}

fn shadow(s: &Shadow, k: f32) -> Shadow {
    Shadow { x: s.x * k, y: s.y * k, blur: s.blur * k, spread: s.spread * k, ..s.clone() }
}

fn breadth(b: &TrackBreadth, k: f32) -> TrackBreadth {
    match b {
        TrackBreadth::Length(l) => TrackBreadth::Length(lp(l, k)),
        b => b.clone(),
    }
}

fn track(t: &TrackSize, k: f32) -> TrackSize {
    match t {
        TrackSize::Breadth(b) => TrackSize::Breadth(breadth(b, k)),
        TrackSize::MinMax(a, b) => TrackSize::MinMax(breadth(a, k), breadth(b, k)),
        TrackSize::FitContent(l) => TrackSize::FitContent(lp(l, k)),
    }
}

// `repeat()` no se anida.
fn items(list: &[TrackItem], k: f32) -> Rc<[TrackItem]> {
    list.iter()
        .map(|i| match i {
            TrackItem::Size(t) => TrackItem::Size(track(t, k)),
            TrackItem::Repeat(n, inner) => TrackItem::Repeat(*n, items(inner, k)),
            names => names.clone(),
        })
        .collect()
}

fn image(i: &Image, k: f32) -> Image {
    let Image::Gradient(g) = i else { return i.clone() };
    let mut g = Gradient::clone(g);
    match &mut g.kind {
        GradientKind::Linear(_) => {}
        GradientKind::Radial { size, position } => {
            *position = point(position, k);
            *size = match size {
                RadialSize::Extent { .. } => size.clone(),
                RadialSize::Circle(r) => RadialSize::Circle(*r * k),
                RadialSize::Ellipse(x, y) => RadialSize::Ellipse(lp(x, k), lp(y, k)),
            };
        }
        GradientKind::Points { from, to, radii } => {
            *from = point(from, k);
            *to = point(to, k);
            *radii = radii.map(|(a, b)| (a * k, b * k));
        }
        GradientKind::Conic { position, .. } => *position = point(position, k),
    }
    for s in &mut g.stops {
        match s {
            GradientStop::Color(_, Some(l)) | GradientStop::Hint(l) => *l = lp(l, k),
            GradientStop::Color(_, None) => {}
        }
    }
    Image::Gradient(Rc::new(g))
}

fn transform(o: &TransformOp, k: f32) -> TransformOp {
    match o {
        TransformOp::Translate(x, y, z) => TransformOp::Translate(lp(x, k), lp(y, k), z * k),
        TransformOp::Perspective(d) => TransformOp::Perspective(d.map(|d| d * k)),
        // S(k) M S(1/k): las traslaciones por `k`, y la perspectiva, inversa de una longitud,
        // entre `k`.
        TransformOp::Matrix(m) => {
            let mut m = **m;
            m[12..15].iter_mut().for_each(|v| *v *= k);
            for i in [3, 7, 11] {
                m[i] /= k;
            }
            TransformOp::Matrix(Box::new(m))
        }
        o => o.clone(),
    }
}

fn path(d: &PathData, k: f32) -> PathData {
    let PathData::Path(segments) = d else { return PathData::None };
    let one = |s: &Segment| {
        let mut s = *s;
        if s.command.eq_ignore_ascii_case(&b'A') {
            // Los radios y el extremo; ni el giro ni las banderas.
            for i in [0, 1, 5, 6] {
                s.args[i] *= k;
            }
        } else {
            s.args.iter_mut().for_each(|a| *a *= k);
        }
        s
    };
    PathData::Path(segments.iter().map(one).collect())
}

fn command(c: &ShapeCommand, k: f32) -> ShapeCommand {
    let mut c = c.clone();
    match &mut c {
        C::Move { to, .. } | C::Line { to, .. } => *to = point(to, k),
        C::HLine { to, .. } | C::VLine { to, .. } => *to = lp(to, k),
        C::Curve { to, first, second, .. } => {
            *to = point(to, k);
            first.at = point(&first.at, k);
            if let Some(s) = second {
                s.at = point(&s.at, k);
            }
        }
        C::Smooth { to, control, .. } => {
            *to = point(to, k);
            if let Some(s) = control {
                s.at = point(&s.at, k);
            }
        }
        C::Arc { to, arc, .. } => {
            *to = point(to, k);
            arc.radius = (lp(&arc.radius.0, k), arc.radius.1.as_ref().map(|r| lp(r, k)));
        }
        C::Close => {}
    }
    c
}

fn basic(s: &BasicShape, k: f32) -> BasicShape {
    let radius = |r: &ShapeRadius| match r {
        ShapeRadius::Length(l) => ShapeRadius::Length(lp(l, k)),
        r => r.clone(),
    };
    match s {
        BasicShape::Inset { sides, radii } => BasicShape::Inset {
            sides: std::array::from_fn(|i| lp(&sides[i], k)),
            radii: radii.as_ref().map(|r| Box::new(std::array::from_fn(|i| Pair { x: lp(&r[i].x, k), y: lp(&r[i].y, k) }))),
        },
        BasicShape::Circle { radius: r, at } => BasicShape::Circle { radius: radius(r), at: point(at, k) },
        BasicShape::Ellipse { x, y, at } => BasicShape::Ellipse { x: radius(x), y: radius(y), at: point(at, k) },
        BasicShape::Polygon { evenodd, points } => {
            BasicShape::Polygon { evenodd: *evenodd, points: points.iter().map(|(x, y)| (lp(x, k), lp(y, k))).collect() }
        }
        BasicShape::Path { evenodd, data } => BasicShape::Path { evenodd: *evenodd, data: path(data, k) },
        BasicShape::Shape(shape) => {
            let mut shape = shape.clone();
            shape.from = point(&shape.from, k);
            shape.commands = shape.commands.iter().map(|c| command(c, k)).collect();
            BasicShape::Shape(shape)
        }
    }
}

fn offset_path(p: &OffsetPath, k: f32) -> OffsetPath {
    let Some(shape) = p.0.as_deref() else { return p.clone() };
    let scaled = match &shape.shape {
        PathShape::Ray(r) => {
            let mut r = r.clone();
            r.at = r.at.as_ref().map(|a| point(a, k));
            PathShape::Ray(r)
        }
        PathShape::Basic { shape, positioned } => PathShape::Basic { shape: basic(shape, k), positioned: *positioned },
        PathShape::Data(d) => PathShape::Data(path(d, k)),
        PathShape::Url(_) | PathShape::Box => return p.clone(),
    };
    OffsetPath::new(scaled, shape.coord())
}
