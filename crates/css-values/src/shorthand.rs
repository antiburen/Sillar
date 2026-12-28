//! Shorthands: expansion a longhands y serializacion a partir de ellos.

use crate::calc::{LengthPercentage, Range, parse_number};
use crate::color::Color;
use crate::context::Ctx;
use crate::gap_rules;
use crate::names::Names;
use crate::parser::Parser;
use crate::position_try::{PositionTryFallbacks, PositionTryOrder};
use crate::properties::{ComputedStyle, LonghandId, PropertyValue, parse_value};
use crate::token::Token;
use crate::util::lower;
use crate::values::*;
use crate::written::box_index;

use LonghandId as L;
use PropertyValue as V;

/// Resultado de expandir un shorthand. El valor de una propiedad logica lleva la variante de
/// su fisica de referencia.
#[doc(hidden)] // interno de sillar-css
pub type Expanded = Vec<(LonghandId, PropertyValue)>;

macro_rules! shorthands {
    ($( $id:ident $name:literal [$($l:ident)*]; )*) => {
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum ShorthandId { $($id,)* }

        impl ShorthandId {
            pub const ALL: &'static [ShorthandId] = &[$(ShorthandId::$id,)*];

            pub fn name(self) -> &'static str {
                match self { $(Self::$id => $name,)* }
            }

            /// Longhands que asigna, en orden canonico. `all` se trata aparte.
            pub fn longhands(self) -> &'static [LonghandId] {
                match self { $(Self::$id => &[$(L::$l,)*],)* }
            }
        }
    };
}

shorthands! {
    All "all" [];
    Margin "margin" [margin_top margin_right margin_bottom margin_left];
    Padding "padding" [padding_top padding_right padding_bottom padding_left];
    Inset "inset" [top right bottom left];
    MarginBlock "margin-block" [margin_block_start margin_block_end];
    MarginInline "margin-inline" [margin_inline_start margin_inline_end];
    PaddingBlock "padding-block" [padding_block_start padding_block_end];
    PaddingInline "padding-inline" [padding_inline_start padding_inline_end];
    InsetBlock "inset-block" [inset_block_start inset_block_end];
    InsetInline "inset-inline" [inset_inline_start inset_inline_end];
    ScrollPadding "scroll-padding"
        [scroll_padding_top scroll_padding_right scroll_padding_bottom scroll_padding_left];
    ScrollPaddingBlock "scroll-padding-block" [scroll_padding_block_start scroll_padding_block_end];
    ScrollPaddingInline "scroll-padding-inline" [scroll_padding_inline_start scroll_padding_inline_end];
    ScrollMargin "scroll-margin"
        [scroll_margin_top scroll_margin_right scroll_margin_bottom scroll_margin_left];
    ScrollMarginBlock "scroll-margin-block" [scroll_margin_block_start scroll_margin_block_end];
    ScrollMarginInline "scroll-margin-inline" [scroll_margin_inline_start scroll_margin_inline_end];
    BorderWidth "border-width"
        [border_top_width border_right_width border_bottom_width border_left_width];
    BorderStyle "border-style"
        [border_top_style border_right_style border_bottom_style border_left_style];
    BorderColor "border-color"
        [border_top_color border_right_color border_bottom_color border_left_color];
    BorderTop "border-top" [border_top_width border_top_style border_top_color];
    BorderRight "border-right" [border_right_width border_right_style border_right_color];
    BorderBottom "border-bottom" [border_bottom_width border_bottom_style border_bottom_color];
    BorderLeft "border-left" [border_left_width border_left_style border_left_color];
    BorderBlockStart "border-block-start"
        [border_block_start_width border_block_start_style border_block_start_color];
    BorderBlockEnd "border-block-end"
        [border_block_end_width border_block_end_style border_block_end_color];
    BorderInlineStart "border-inline-start"
        [border_inline_start_width border_inline_start_style border_inline_start_color];
    BorderInlineEnd "border-inline-end"
        [border_inline_end_width border_inline_end_style border_inline_end_color];
    BorderBlock "border-block"
        [border_block_start_width border_block_start_style border_block_start_color
         border_block_end_width border_block_end_style border_block_end_color];
    BorderInline "border-inline"
        [border_inline_start_width border_inline_start_style border_inline_start_color
         border_inline_end_width border_inline_end_style border_inline_end_color];
    BorderBlockWidth "border-block-width" [border_block_start_width border_block_end_width];
    BorderBlockStyle "border-block-style" [border_block_start_style border_block_end_style];
    BorderBlockColor "border-block-color" [border_block_start_color border_block_end_color];
    BorderInlineWidth "border-inline-width" [border_inline_start_width border_inline_end_width];
    BorderInlineStyle "border-inline-style" [border_inline_start_style border_inline_end_style];
    BorderInlineColor "border-inline-color" [border_inline_start_color border_inline_end_color];
    Border "border"
        [border_top_width border_top_style border_top_color
         border_right_width border_right_style border_right_color
         border_bottom_width border_bottom_style border_bottom_color
         border_left_width border_left_style border_left_color
         border_image_source border_image_slice border_image_width border_image_outset
         border_image_repeat];
    BorderRadius "border-radius"
        [border_top_left_radius border_top_right_radius border_bottom_right_radius
         border_bottom_left_radius];
    CornerShape "corner-shape"
        [corner_top_left_shape corner_top_right_shape
         corner_bottom_right_shape corner_bottom_left_shape];
    CornerTopShape "corner-top-shape" [corner_top_left_shape corner_top_right_shape];
    CornerRightShape "corner-right-shape" [corner_top_right_shape corner_bottom_right_shape];
    CornerBottomShape "corner-bottom-shape" [corner_bottom_left_shape corner_bottom_right_shape];
    CornerLeftShape "corner-left-shape" [corner_top_left_shape corner_bottom_left_shape];
    CornerBlockStartShape "corner-block-start-shape" [corner_start_start_shape corner_start_end_shape];
    CornerBlockEndShape "corner-block-end-shape" [corner_end_start_shape corner_end_end_shape];
    CornerInlineStartShape "corner-inline-start-shape" [corner_start_start_shape corner_end_start_shape];
    CornerInlineEndShape "corner-inline-end-shape" [corner_start_end_shape corner_end_end_shape];
    CornerTopLeft "corner-top-left" [corner_top_left_shape border_top_left_radius];
    CornerTopRight "corner-top-right" [corner_top_right_shape border_top_right_radius];
    CornerBottomRight "corner-bottom-right" [corner_bottom_right_shape border_bottom_right_radius];
    CornerBottomLeft "corner-bottom-left" [corner_bottom_left_shape border_bottom_left_radius];
    CornerStartStart "corner-start-start" [corner_start_start_shape border_start_start_radius];
    CornerStartEnd "corner-start-end" [corner_start_end_shape border_start_end_radius];
    CornerEndStart "corner-end-start" [corner_end_start_shape border_end_start_radius];
    CornerEndEnd "corner-end-end" [corner_end_end_shape border_end_end_radius];
    CornerTop "corner-top"
        [corner_top_left_shape corner_top_right_shape
         border_top_left_radius border_top_right_radius];
    CornerRight "corner-right"
        [corner_top_right_shape corner_bottom_right_shape
         border_top_right_radius border_bottom_right_radius];
    CornerBottom "corner-bottom"
        [corner_bottom_left_shape corner_bottom_right_shape
         border_bottom_left_radius border_bottom_right_radius];
    CornerLeft "corner-left"
        [corner_top_left_shape corner_bottom_left_shape
         border_top_left_radius border_bottom_left_radius];
    CornerBlockStart "corner-block-start"
        [corner_start_start_shape corner_start_end_shape
         border_start_start_radius border_start_end_radius];
    CornerBlockEnd "corner-block-end"
        [corner_end_start_shape corner_end_end_shape
         border_end_start_radius border_end_end_radius];
    CornerInlineStart "corner-inline-start"
        [corner_start_start_shape corner_end_start_shape
         border_start_start_radius border_end_start_radius];
    CornerInlineEnd "corner-inline-end"
        [corner_start_end_shape corner_end_end_shape
         border_start_end_radius border_end_end_radius];
    Corner "corner"
        [corner_top_left_shape corner_top_right_shape corner_bottom_right_shape corner_bottom_left_shape
         border_top_left_radius border_top_right_radius border_bottom_right_radius border_bottom_left_radius];
    BorderImage "border-image"
        [border_image_source border_image_slice border_image_width border_image_outset
         border_image_repeat];
    Outline "outline" [outline_width outline_style outline_color];
    ColumnRule "column-rule" [column_rule_width column_rule_style column_rule_color];
    RowRule "row-rule" [row_rule_width row_rule_style row_rule_color];
    Rule "rule" [column_rule_width column_rule_style column_rule_color row_rule_width row_rule_style row_rule_color];
    RuleWidth "rule-width" [column_rule_width row_rule_width];
    RuleStyle "rule-style" [column_rule_style row_rule_style];
    RuleColor "rule-color" [column_rule_color row_rule_color];
    RuleBreak "rule-break" [column_rule_break row_rule_break];
    RuleVisibilityItems "rule-visibility-items" [column_rule_visibility_items row_rule_visibility_items];
    ColumnRuleInsetCap "column-rule-inset-cap" [column_rule_inset_cap_start column_rule_inset_cap_end];
    ColumnRuleInsetJunction "column-rule-inset-junction" [column_rule_inset_junction_start column_rule_inset_junction_end];
    ColumnRuleInset "column-rule-inset"
        [column_rule_inset_cap_start column_rule_inset_cap_end column_rule_inset_junction_start column_rule_inset_junction_end];
    RowRuleInsetCap "row-rule-inset-cap" [row_rule_inset_cap_start row_rule_inset_cap_end];
    RowRuleInsetJunction "row-rule-inset-junction" [row_rule_inset_junction_start row_rule_inset_junction_end];
    RowRuleInset "row-rule-inset"
        [row_rule_inset_cap_start row_rule_inset_cap_end row_rule_inset_junction_start row_rule_inset_junction_end];
    RuleInsetCap "rule-inset-cap"
        [column_rule_inset_cap_start column_rule_inset_cap_end row_rule_inset_cap_start row_rule_inset_cap_end];
    RuleInsetJunction "rule-inset-junction"
        [column_rule_inset_junction_start column_rule_inset_junction_end row_rule_inset_junction_start row_rule_inset_junction_end];
    ColumnRuleInsetStart "column-rule-inset-start" [column_rule_inset_cap_start column_rule_inset_junction_start];
    ColumnRuleInsetEnd "column-rule-inset-end" [column_rule_inset_cap_end column_rule_inset_junction_end];
    RowRuleInsetStart "row-rule-inset-start" [row_rule_inset_cap_start row_rule_inset_junction_start];
    RowRuleInsetEnd "row-rule-inset-end" [row_rule_inset_cap_end row_rule_inset_junction_end];
    RuleInsetStart "rule-inset-start"
        [column_rule_inset_cap_start column_rule_inset_junction_start row_rule_inset_cap_start row_rule_inset_junction_start];
    RuleInsetEnd "rule-inset-end"
        [column_rule_inset_cap_end column_rule_inset_junction_end row_rule_inset_cap_end row_rule_inset_junction_end];
    RuleInset "rule-inset"
        [column_rule_inset_cap_start column_rule_inset_cap_end column_rule_inset_junction_start column_rule_inset_junction_end
         row_rule_inset_cap_start row_rule_inset_cap_end row_rule_inset_junction_start row_rule_inset_junction_end];
    Columns "columns" [column_width column_count];
    Background "background"
        [background_image background_position_x background_position_y background_size
         background_repeat background_attachment background_origin background_clip
         background_color];
    BackgroundPosition "background-position" [background_position_x background_position_y];
    Mask "mask"
        [mask_image mask_position_x mask_position_y mask_size mask_repeat mask_composite
         mask_origin mask_clip mask_mode];
    MaskPosition "mask-position" [mask_position_x mask_position_y];
    Font "font"
        [font_style font_variant_caps font_weight font_stretch font_size line_height
         font_family font_size_adjust font_kerning font_optical_sizing font_feature_settings
         font_variation_settings font_variant_ligatures font_variant_numeric font_variant_east_asian];
    FontVariant "font-variant" [font_variant_ligatures font_variant_caps font_variant_numeric font_variant_east_asian];
    FontSynthesis "font-synthesis"
        [font_synthesis_weight font_synthesis_style font_synthesis_small_caps];
    ListStyle "list-style" [list_style_position list_style_image list_style_type];
    Flex "flex" [flex_grow flex_shrink flex_basis];
    FlexFlow "flex-flow" [flex_direction flex_wrap];
    Gap "gap" [row_gap column_gap];
    Marker "marker" [marker_start marker_mid marker_end];
    PlaceContent "place-content" [align_content justify_content];
    PlaceItems "place-items" [align_items justify_items];
    PlaceSelf "place-self" [align_self justify_self];
    Overflow "overflow" [overflow_x overflow_y];
    WebkitTextStroke "-webkit-text-stroke" [webkit_text_stroke_width webkit_text_stroke_color];
    TextEmphasis "text-emphasis" [text_emphasis_style text_emphasis_color];
    ContainIntrinsicSize "contain-intrinsic-size" [contain_intrinsic_width contain_intrinsic_height];
    OverscrollBehavior "overscroll-behavior" [overscroll_behavior_x overscroll_behavior_y];
    GridTemplate "grid-template"
        [grid_template_rows grid_template_columns grid_template_areas];
    Grid "grid"
        [grid_template_rows grid_template_columns grid_template_areas grid_auto_rows
         grid_auto_columns grid_auto_flow];
    GridRow "grid-row" [grid_row_start grid_row_end];
    GridColumn "grid-column" [grid_column_start grid_column_end];
    GridArea "grid-area" [grid_row_start grid_column_start grid_row_end grid_column_end];
    TextDecoration "text-decoration"
        [text_decoration_line text_decoration_style text_decoration_color
         text_decoration_thickness];
    Transition "transition"
        [transition_property transition_duration transition_timing_function transition_delay
         transition_behavior];
    Animation "animation"
        [animation_name animation_duration animation_timing_function animation_delay
         animation_iteration_count animation_direction animation_fill_mode
         animation_play_state animation_timeline animation_range_start animation_range_end];
    WhiteSpace "white-space" [white_space_collapse text_wrap_mode];
    TextWrap "text-wrap" [text_wrap_mode text_wrap_style];
    Container "container" [container_name container_type];
    Offset "offset" [offset_position offset_path offset_distance offset_rotate offset_anchor];
    ScrollTimeline "scroll-timeline" [scroll_timeline_name scroll_timeline_axis];
    PositionTry "position-try" [position_try_order position_try_fallbacks];
    ViewTimeline "view-timeline" [view_timeline_name view_timeline_axis view_timeline_inset];
    AnimationRange "animation-range" [animation_range_start animation_range_end];
    TextBox "text-box" [text_box_trim text_box_edge];
}

impl ShorthandId {
    pub fn from_name(name: &str) -> Option<ShorthandId> {
        thread_local! {
            static NAMES: Names<ShorthandId> = ShorthandId::ALL.iter().map(|id| (id.name(), *id)).collect();
        }
        NAMES.with(|n| n.get(name).copied())
    }
}

/// Valor inicial de una propiedad (para las logicas, el de su familia).
pub(crate) fn initial(id: LonghandId) -> PropertyValue {
    let base = id.logical().map_or(id, |l| l.0);
    let init = ComputedStyle::initial();
    init.get_physical(base).unwrap_or(V::display(Display::Inline))
}

fn one(id: LonghandId, p: &mut Parser, cx: &Ctx) -> Option<PropertyValue> {
    p.attempt(|p| parse_value(id, p, cx))
}

/// Apunta, si se pide, que `ids` leyeron de `from` hasta el cursor.
fn note(cx: &Ctx, ids: &[LonghandId], p: &Parser, from: usize) {
    if let Some(pieces) = cx.pieces {
        pieces.borrow_mut().extend(ids.iter().map(|id| (*id, from, p.pos())));
    }
}

/// `read`, apuntando para `ids` lo que consume si tiene exito.
fn noted<T>(cx: &Ctx, ids: &[LonghandId], p: &mut Parser, read: impl FnOnce(&mut Parser) -> Option<T>) -> Option<T> {
    p.skip_ws();
    let from = p.pos();
    let v = p.attempt(read)?;
    note(cx, ids, p, from);
    Some(v)
}

/// De uno a cuatro valores con la regla arriba, derecha, abajo, izquierda.
fn sides(ids: &[LonghandId], p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let (mut v, mut spans) = (Vec::with_capacity(4), [(0, 0); 4]);
    while v.len() < ids.len() {
        p.skip_ws();
        let from = p.pos();
        let Some(x) = one(ids[0], p, cx) else { break };
        if let Some(span) = spans.get_mut(v.len()) {
            *span = (from, p.pos());
        }
        v.push(x);
    }
    if v.is_empty() {
        return None;
    }
    let pick = |i: usize| box_index(i, v.len());
    if let Some(pieces) = cx.pieces {
        pieces.borrow_mut().extend(ids.iter().enumerate().map(|(i, id)| (*id, spans[pick(i)].0, spans[pick(i)].1)));
    }
    Some(ids.iter().enumerate().map(|(i, id)| (*id, v[pick(i)].clone())).collect())
}

/// Cada longhand como mucho una vez, en cualquier orden; las omitidas toman su valor inicial.
fn any_order(ids: &[LonghandId], p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let mut found: Vec<Option<PropertyValue>> = vec![None; ids.len()];
    let mut any = false;
    'outer: while !p.at_end() {
        for (i, id) in ids.iter().enumerate() {
            if found[i].is_none()
                && let Some(v) = noted(cx, &[*id], p, |p| parse_value(*id, p, cx))
            {
                found[i] = Some(v);
                any = true;
                continue 'outer;
            }
        }
        return None;
    }
    any.then(|| ids.iter().zip(found).map(|(id, v)| (*id, v.unwrap_or_else(|| initial(*id)))).collect())
}

/// `text-box`: como `any_order`, pero el recorte que se omite es `trim-both`.
fn text_box(p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let ids = ShorthandId::TextBox.longhands();
    let (mut trim, mut edge) = (None, None);
    while !p.at_end() {
        if trim.is_none()
            && let Some(v) = noted(cx, &ids[..1], p, |p| parse_value(ids[0], p, cx))
        {
            trim = Some(v);
        } else if edge.is_none()
            && let Some(v) = noted(cx, &ids[1..], p, |p| parse_value(ids[1], p, cx))
        {
            edge = Some(v);
        } else {
            return None;
        }
    }
    if trim.is_none() && edge.is_none() {
        return None;
    }
    Some(vec![(ids[0], trim.unwrap_or(V::text_box_trim(TextBoxTrim::TrimBoth))), (ids[1], edge.unwrap_or_else(|| initial(ids[1])))])
}

fn lines(p: &mut Parser, cx: &Ctx, max: usize) -> Option<Vec<GridLine>> {
    let mut v = vec![GridLine::parse(p, cx)?];
    while v.len() < max && p.delim('/') {
        v.push(GridLine::parse(p, cx)?);
    }
    Some(v)
}

fn tracks(p: &mut Parser, cx: &Ctx) -> Option<GridTemplate> {
    GridTemplate::parse(p, cx)
}

fn auto_tracks(p: &mut Parser, cx: &Ctx) -> List<TrackSize> {
    let mut v = Vec::new();
    while let Some(t) = p.attempt(|p| TrackSize::parse(p, cx)) {
        v.push(t);
    }
    if v.is_empty() { List::one(TrackSize::AUTO) } else { v.into() }
}

fn grid_template(p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let done = |rows, columns, areas| {
        Some(vec![
            (L::grid_template_rows, V::grid_template_rows(rows)),
            (L::grid_template_columns, V::grid_template_columns(columns)),
            (L::grid_template_areas, V::grid_template_areas(areas)),
        ])
    };
    if p.keyword("none") {
        return done(GridTemplate::None, GridTemplate::None, GridAreas(None));
    }
    let plain = p.attempt(|p| {
        let rows = tracks(p, cx)?;
        p.delim('/').then_some(())?;
        Some((rows, tracks(p, cx)?))
    });
    if let Some((rows, columns)) = plain {
        return done(rows, columns, GridAreas(None));
    }
    // Filas descritas por cadenas, cada una con su tamano opcional.
    let (mut items, mut area_rows) = (Vec::new(), Vec::new());
    loop {
        let mut names: Vec<Ident> = Vec::new();
        while p.peek() == Some(&Token::SquareOpen) {
            p.next();
            let mut inner = p.nested();
            while !inner.at_end() {
                names.push(Ident::custom(&mut inner, &["span", "auto"])?);
            }
        }
        if !names.is_empty() {
            items.push(TrackItem::Names(names.into()));
        }
        let Some(row) = p.string() else { break };
        area_rows.push(GridAreas::parse_row(row)?);
        let size = p.attempt(|p| TrackSize::parse(p, cx)).unwrap_or(TrackSize::AUTO);
        items.push(TrackItem::Size(size));
    }
    let areas = GridAreas::from_rows(area_rows)?;
    let columns = if p.delim('/') {
        match tracks(p, cx)? {
            // Con areas, las columnas no admiten repeat().
            GridTemplate::Tracks(t) if !t.iter().any(|i| matches!(i, TrackItem::Repeat(..))) => GridTemplate::Tracks(t),
            _ => return None,
        }
    } else {
        GridTemplate::None
    };
    done(GridTemplate::Tracks(items.into()), columns, areas)
}

fn grid(p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let mut out: Expanded = [L::grid_auto_rows, L::grid_auto_columns, L::grid_auto_flow].map(|id| (id, initial(id))).into();
    let saved = p.clone();
    if let Some(mut t) = grid_template(p, cx).filter(|_| p.at_end()) {
        t.append(&mut out);
        return Some(t);
    }
    *p = saved;
    let flow = |p: &mut Parser| {
        let dense = p.keyword("dense");
        p.keyword("auto-flow").then(|| dense || p.keyword("dense"))
    };
    let none = GridTemplate::None;
    let (rows, columns, column_flow, dense, auto);
    if let Some(d) = p.attempt(flow) {
        // auto-flow en filas: `auto-flow <auto-rows>? / <columnas>`.
        auto = auto_tracks(p, cx);
        p.delim('/').then_some(())?;
        (rows, columns, column_flow, dense) = (none, tracks(p, cx)?, false, d);
        out[0].1 = V::grid_auto_rows(auto);
    } else {
        rows = tracks(p, cx)?;
        p.delim('/').then_some(())?;
        dense = p.attempt(flow)?;
        auto = auto_tracks(p, cx);
        (columns, column_flow) = (none, true);
        out[1].1 = V::grid_auto_columns(auto);
    }
    out[2].1 = V::grid_auto_flow(GridAutoFlow { column: column_flow, dense });
    out.push((L::grid_template_rows, V::grid_template_rows(rows)));
    out.push((L::grid_template_columns, V::grid_template_columns(columns)));
    out.push((L::grid_template_areas, V::grid_template_areas(GridAreas(None))));
    Some(out)
}

/// Capas de `background` o, con `mask`, de `mask`: la misma gramatica salvo por el color, el
/// anclaje y la forma de combinarse.
fn layers(p: &mut Parser, cx: &Ctx, mask: bool) -> Option<Expanded> {
    let (mut composites, mut modes) = (vec![], vec![]);
    let mut color = Color::TRANSPARENT;
    let (mut images, mut xs, mut ys, mut sizes) = (vec![], vec![], vec![], vec![]);
    let (mut repeats, mut attachments, mut origins, mut clips) = (vec![], vec![], vec![], vec![]);
    loop {
        let (mut image, mut pos, mut size, mut repeat) = (None, None, None, None);
        let (mut attachment, mut origin, mut clip, mut layer_color) = (None, None, None, None);
        let (mut composite, mut mode) = (None, None);
        let mut any = false;
        let prop = |background, mask_one| if mask { mask_one } else { background };
        loop {
            if image.is_none()
                && let Some(i) = noted(cx, &[prop(L::background_image, L::mask_image)], p, |p| Image::parse(p, cx))
            {
                image = Some(i);
            } else if pos.is_none()
                && let Some(pt) = noted(cx, &[prop(L::background_position_x, L::mask_position_x), prop(L::background_position_y, L::mask_position_y)], p, |p| {
                    Point::parse(p, cx)
                })
            {
                pos = Some(pt);
                if p.delim('/') {
                    size = Some(noted(cx, &[prop(L::background_size, L::mask_size)], p, |p| BgSize::parse(p, cx))?);
                }
            } else if repeat.is_none()
                && let Some(r) = noted(cx, &[prop(L::background_repeat, L::mask_repeat)], p, |p| RepeatStyle::parse(p, cx))
            {
                repeat = Some(r);
            } else if mask
                && composite.is_none()
                && let Some(c) = p.attempt(|p| MaskComposite::parse(p, cx))
            {
                composite = Some(c);
            } else if mask
                && mode.is_none()
                && let Some(m) = p.attempt(|p| MaskMode::parse(p, cx))
            {
                mode = Some(m);
            } else if attachment.is_none()
                && !mask
                && let Some(a) = p.attempt(|p| BgAttachment::parse(p, cx))
            {
                attachment = Some(a);
            } else if clip.is_none()
                && let Some(b) = p.attempt(|p| BgBox::parse(p, cx).filter(|b| mask || *b != BgBox::NoClip))
            {
                // El primero vale para ambos; un segundo solo para el recorte.
                if origin.is_none() && !matches!(b, BgBox::Text | BgBox::NoClip) {
                    origin = Some(b);
                } else {
                    clip = Some(b);
                }
            } else if layer_color.is_none()
                && !mask
                && let Some(c) = noted(cx, &[L::background_color], p, |p| Color::parse(p, cx))
            {
                layer_color = Some(c);
            } else {
                break;
            }
            any = true;
        }
        any.then_some(())?;
        let pos = pos.unwrap_or(Point { x: LengthPercentage::Percent(0.0), y: LengthPercentage::Percent(0.0) });
        images.push(image.unwrap_or(Image::None));
        xs.push(pos.x);
        ys.push(pos.y);
        sizes.push(size.unwrap_or(BgSize::AUTO));
        repeats.push(repeat.unwrap_or(RepeatStyle { x: Repeat::Repeat, y: Repeat::Repeat }));
        attachments.push(attachment.unwrap_or(BgAttachment::Scroll));
        origins.push(origin.unwrap_or(if mask { BgBox::BorderBox } else { BgBox::PaddingBox }));
        composites.push(composite.unwrap_or(MaskComposite::Add));
        modes.push(mode.unwrap_or(MaskMode::MatchSource));
        clips.push(clip.or(origin).unwrap_or(BgBox::BorderBox));
        let last = !p.comma();
        if let Some(c) = layer_color {
            // El color solo puede ir en la ultima capa.
            last.then_some(())?;
            color = c;
        }
        if last {
            break;
        }
    }
    if mask {
        return Some(vec![
            (L::mask_image, V::mask_image(images.into())),
            (L::mask_position_x, V::mask_position_x(xs.into())),
            (L::mask_position_y, V::mask_position_y(ys.into())),
            (L::mask_size, V::mask_size(sizes.into())),
            (L::mask_repeat, V::mask_repeat(repeats.into())),
            (L::mask_composite, V::mask_composite(composites.into())),
            (L::mask_origin, V::mask_origin(origins.into())),
            (L::mask_clip, V::mask_clip(clips.into())),
            (L::mask_mode, V::mask_mode(modes.into())),
        ]);
    }
    Some(vec![
        (L::background_image, V::background_image(images.into())),
        (L::background_position_x, V::background_position_x(xs.into())),
        (L::background_position_y, V::background_position_y(ys.into())),
        (L::background_size, V::background_size(sizes.into())),
        (L::background_repeat, V::background_repeat(repeats.into())),
        (L::background_attachment, V::background_attachment(attachments.into())),
        (L::background_origin, V::background_origin(origins.into())),
        (L::background_clip, V::background_clip(clips.into())),
        (L::background_color, V::background_color(color)),
    ])
}

/// `font-synthesis` (css-fonts-4 2.8.5): lo que no se nombra queda prohibido.
fn font_synthesis(p: &mut Parser) -> Option<Expanded> {
    let (mut weight, mut style, mut caps) = (None, None, None);
    if !p.keyword("none") {
        loop {
            if weight.is_none() && p.keyword("weight") {
                weight = Some(FontSynthesisWeight::Auto);
            } else if style.is_none() && p.keyword("style") {
                style = Some(FontSynthesisStyle::Auto);
            } else if style.is_none() && p.keyword("oblique-only") {
                style = Some(FontSynthesisStyle::ObliqueOnly);
            } else if caps.is_none() && p.keyword("small-caps") {
                caps = Some(FontSynthesisSmallCaps::Auto);
            } else {
                break;
            }
        }
        weight.map(|_| ()).or(style.map(|_| ())).or(caps.map(|_| ()))?;
    }
    Some(vec![
        (L::font_synthesis_weight, V::font_synthesis_weight(weight.unwrap_or(FontSynthesisWeight::None))),
        (L::font_synthesis_style, V::font_synthesis_style(style.unwrap_or(FontSynthesisStyle::None))),
        (L::font_synthesis_small_caps, V::font_synthesis_small_caps(caps.unwrap_or(FontSynthesisSmallCaps::None))),
    ])
}

fn font(p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let build = |style, caps, weight, stretch, size, line_height, family| {
        Some(vec![
            (L::font_style, V::font_style(style)),
            (L::font_variant_caps, V::font_variant_caps(caps)),
            (L::font_weight, V::font_weight(weight)),
            (L::font_stretch, V::font_stretch(stretch)),
            (L::font_size, V::font_size(size)),
            (L::line_height, V::line_height(line_height)),
            (L::font_family, V::font_family(family)),
            // `font` devuelve estas a su valor inicial y no sabe escribirlas (css-fonts-4 2.7).
            (L::font_size_adjust, initial(L::font_size_adjust)),
            (L::font_kerning, initial(L::font_kerning)),
            (L::font_optical_sizing, initial(L::font_optical_sizing)),
            (L::font_feature_settings, initial(L::font_feature_settings)),
            (L::font_variation_settings, initial(L::font_variation_settings)),
            (L::font_variant_ligatures, initial(L::font_variant_ligatures)),
            (L::font_variant_numeric, initial(L::font_variant_numeric)),
            (L::font_variant_east_asian, initial(L::font_variant_east_asian)),
        ])
    };
    // Las fuentes de los controles de WebKit: Arial a 13.3333px, sea cual sea la del usuario.
    let control = p.attempt(|p| {
        let k = lower(p.ident()?);
        matches!(&*k, "-webkit-mini-control" | "-webkit-small-control" | "-webkit-control").then_some(())
    });
    if control.is_some() {
        let family = List::one(FontFamily::Named("Arial".into()));
        return build(FontStyle::Normal, FontVariantCaps::Normal, FontWeight::NORMAL, FontStretch(100.0), Length(40.0 / 3.0), LineHeight::Normal, family);
    }
    let system = p.attempt(|p| {
        let k = lower(p.ident()?);
        matches!(&*k, "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar").then_some(())
    });
    if system.is_some() {
        let family = List::one(FontFamily::Generic(GenericFamily::SystemUi));
        let size = Length(cx.depend().map_or(16.0, |e| e.device.default_font_size) * 13.0 / 16.0);
        return build(FontStyle::Normal, FontVariantCaps::Normal, FontWeight::NORMAL, FontStretch(100.0), size, LineHeight::Normal, family);
    }
    let (mut style, mut caps, mut weight, mut stretch) = (None, None, None, None);
    for _ in 0..4 {
        if p.keyword("normal") {
            continue;
        }
        if style.is_none()
            && let Some(s) = noted(cx, &[L::font_style], p, |p| FontStyle::parse(p, cx))
        {
            style = Some(s);
        } else if caps.is_none() && noted(cx, &[L::font_variant_caps], p, |p| p.keyword("small-caps").then_some(())).is_some() {
            caps = Some(FontVariantCaps::SmallCaps);
        } else if weight.is_none()
            && let Some(w) = noted(cx, &[L::font_weight], p, |p| {
                // Un numero seguido de `/` o de la familia es el tamano en quirks, no el peso.
                let w = FontWeight::parse(p, cx)?;
                (!matches!(p.peek(), Some(Token::Delim('/')) | None)).then_some(w)
            })
        {
            weight = Some(w);
        } else if stretch.is_none()
            && let Some(s) = noted(cx, &[L::font_stretch], p, FontStretch::keyword)
        {
            stretch = Some(s);
        } else {
            break;
        }
    }
    let size = noted(cx, &[L::font_size], p, |p| font_size(p, cx))?;
    let line_height = if p.delim('/') { noted(cx, &[L::line_height], p, |p| LineHeight::parse(p, cx))? } else { LineHeight::Normal };
    let family = noted(cx, &[L::font_family], p, |p| List::<FontFamily>::parse(p, cx))?;
    build(
        style.unwrap_or(FontStyle::Normal),
        caps.unwrap_or(FontVariantCaps::Normal),
        weight.unwrap_or(FontWeight::NORMAL),
        stretch.unwrap_or(FontStretch(100.0)),
        size,
        line_height,
        family,
    )
}

fn flex(p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let build = |g: f32, s: f32, b: Size| {
        Some(vec![(L::flex_grow, V::flex_grow(Number(g))), (L::flex_shrink, V::flex_shrink(Number(s))), (L::flex_basis, V::flex_basis(b))])
    };
    if p.keyword("none") {
        return build(0.0, 0.0, Size::Auto);
    }
    let (mut grow, mut shrink, mut basis) = (None, None, None);
    loop {
        if grow.is_none()
            && let Some(g) = noted(cx, &[L::flex_grow], p, |p| parse_number(p, cx, Range::NonNegative))
        {
            grow = Some(g);
            shrink = noted(cx, &[L::flex_shrink], p, |p| parse_number(p, cx, Range::NonNegative));
        } else if basis.is_none()
            && let Some(b) = noted(cx, &[L::flex_basis], p, |p| Size::parse_basis(p, cx))
        {
            basis = Some(b);
        } else {
            break;
        }
    }
    if grow.is_none() && basis.is_none() {
        return None;
    }
    // Sin base explicita, esta pasa a 0% (y no a `auto`).
    let zero = Size::Length(LengthPercentage::Percent(0.0));
    build(grow.unwrap_or(1.0), shrink.unwrap_or(1.0), basis.unwrap_or(zero))
}

fn border_image(p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    let ids = ShorthandId::BorderImage.longhands();
    let mut v: Vec<Option<PropertyValue>> = vec![None; 5];
    let mut any = false;
    loop {
        if v[0].is_none()
            && let Some(x) = one(ids[0], p, cx)
        {
            v[0] = Some(x);
        } else if v[1].is_none()
            && let Some(x) = one(ids[1], p, cx)
        {
            v[1] = Some(x);
            if p.delim('/') {
                v[2] = one(ids[2], p, cx);
                if p.delim('/') {
                    v[3] = Some(one(ids[3], p, cx)?);
                } else {
                    v[2].as_ref()?;
                }
            }
        } else if v[4].is_none()
            && let Some(x) = one(ids[4], p, cx)
        {
            v[4] = Some(x);
        } else {
            break;
        }
        any = true;
    }
    any.then(|| ids.iter().zip(v).map(|(id, x)| (*id, x.unwrap_or_else(|| initial(*id)))).collect())
}

/// Las que una abreviatura devuelve a su valor inicial sin admitirlas en su texto.
fn reset_only(id: LonghandId) -> bool {
    matches!(id, L::animation_range_start | L::animation_range_end)
}

/// Capas de `transition` o `animation`: cada componente va a la primera propiedad libre que
/// lo acepte, en el orden de `ids`.
fn timed_layers(ids: &[LonghandId], p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    // Cada propiedad es una lista; se lee capa a capa con una lista de un elemento.
    let mut columns: Vec<Vec<String>> = vec![Vec::new(); ids.len()];
    loop {
        let mut layer: Vec<Option<PropertyValue>> = vec![None; ids.len()];
        let mut any = false;
        'component: while !matches!(p.peek(), None | Some(Token::Comma)) {
            // El nombre de la animacion y la propiedad de la transicion se prueban despues: casi
            // todo es un identificador valido, tambien `ease` o `linear`. La linea, tras el nombre:
            // un `--x` suelto nombra los fotogramas clave.
            let rank = |i: usize| match ids[i] {
                L::animation_timeline => 2,
                L::animation_name | L::transition_property => 1,
                _ => 0,
            };
            for i in (0..3).flat_map(|r| (0..ids.len()).filter(move |i| rank(*i) == r)).filter(|i| !reset_only(ids[*i])) {
                if layer[i].is_some() {
                    continue;
                }
                let mut item = p.clone();
                let start = item.pos();
                item.skip_component_ws();
                let end = item.pos();
                let mut single = p.clone();
                single.truncate(end);
                if let Some(v) = parse_value(ids[i], &mut single, cx)
                    && single.at_end()
                {
                    layer[i] = Some(v);
                    p.skip_ws();
                    let from = p.pos();
                    while p.pos() < end.max(start) {
                        p.skip_component();
                    }
                    note(cx, &[ids[i]], p, from);
                    any = true;
                    continue 'component;
                }
            }
            return None;
        }
        any.then_some(())?;
        for (i, v) in layer.into_iter().enumerate() {
            let v = v.unwrap_or_else(|| initial(ids[i]));
            columns[i].push(v.to_css());
        }
        if !p.comma() {
            break;
        }
    }
    // Las listas se recomponen leyendo su serializacion unida por comas.
    let quirks = cx.quirks;
    ids.iter()
        .zip(columns)
        .map(|(id, items)| {
            if reset_only(*id) {
                return Some((*id, initial(*id)));
            }
            let text = items.join(", ");
            let toks = crate::token::tokenize(&text);
            let inner = Ctx::parse_time(quirks, cx.base);
            let v = parse_value(*id, &mut Parser::new(&text, &toks), &inner)?;
            Some((*id, v))
        })
        .collect()
}

fn pair(ids: &[LonghandId], p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    p.skip_ws();
    let from = p.pos();
    let a = one(ids[0], p, cx)?;
    let first = p.pos();
    let b = noted(cx, &[ids[1]], p, |p| parse_value(ids[1], p, cx));
    if let Some(pieces) = cx.pieces {
        let mut pieces = pieces.borrow_mut();
        pieces.push((ids[0], from, first));
        if b.is_none() {
            pieces.push((ids[1], from, first));
        }
    }
    // El segundo, si falta, repite el primero cuando ambos comparten sintaxis.
    let b = match b {
        Some(b) => b,
        None => {
            let text = a.to_css();
            let toks = crate::token::tokenize(&text);
            parse_value(ids[1], &mut Parser::new(&text, &toks), cx).unwrap_or_else(|| initial(ids[1]))
        }
    };
    Some(vec![(ids[0], a), (ids[1], b)])
}

/// Expande un shorthand (salvo `all`). Deja el cursor al final si tiene exito.
#[doc(hidden)] // interno de sillar-css
pub fn parse(sh: ShorthandId, p: &mut Parser, cx: &Ctx) -> Option<Expanded> {
    use ShorthandId as S;
    // Las tolerancias del modo quirks solo valen en estos shorthands.
    if cx.quirks && !matches!(sh, S::Margin | S::Padding | S::BorderWidth | S::BorderColor) {
        let strict = cx.strict();
        let out = parse(sh, p, &strict);
        if strict.take_dependent() {
            cx.depend();
        }
        return out;
    }
    let ids = sh.longhands();
    let out = match sh {
        S::All => return None,
        S::Margin
        | S::Padding
        | S::ScrollPadding
        | S::ScrollMargin
        | S::Inset
        | S::BorderWidth
        | S::BorderStyle
        | S::BorderColor
        | S::MarginBlock
        | S::MarginInline
        | S::PaddingBlock
        | S::PaddingInline
        | S::InsetBlock
        | S::InsetInline
        | S::ScrollPaddingBlock
        | S::ScrollPaddingInline
        | S::ScrollMarginBlock
        | S::ScrollMarginInline
        | S::BorderBlockWidth
        | S::BorderBlockStyle
        | S::BorderBlockColor
        | S::BorderInlineWidth
        | S::BorderInlineStyle
        | S::BorderInlineColor => sides(ids, p, cx)?,
        S::BorderTop
        | S::BorderRight
        | S::BorderBottom
        | S::BorderLeft
        | S::BorderBlockStart
        | S::BorderBlockEnd
        | S::BorderInlineStart
        | S::BorderInlineEnd
        | S::Outline
        | S::Columns
        | S::FlexFlow
        | S::TextDecoration
        | S::WebkitTextStroke
        | S::TextEmphasis
        | S::TextWrap => any_order(ids, p, cx)?,
        // Una sola raya se lee como las demas; una lista, por entradas.
        S::ColumnRule | S::RowRule => {
            let mut single = false;
            let _ = p.attempt(|p| {
                single = gap_rules::is_single(p, cx);
                None::<()>
            });
            if single { any_order(ids, p, cx)? } else { gap_rules::parse_shorthand(sh, p, cx)? }
        }
        S::Rule
        | S::RuleWidth
        | S::RuleStyle
        | S::RuleColor
        | S::RuleBreak
        | S::RuleVisibilityItems
        | S::ColumnRuleInsetCap
        | S::ColumnRuleInsetJunction
        | S::ColumnRuleInset
        | S::RowRuleInsetCap
        | S::RowRuleInsetJunction
        | S::RowRuleInset
        | S::RuleInsetCap
        | S::RuleInsetJunction
        | S::RuleInset
        | S::ColumnRuleInsetStart
        | S::ColumnRuleInsetEnd
        | S::RowRuleInsetStart
        | S::RowRuleInsetEnd
        | S::RuleInsetStart
        | S::RuleInsetEnd => gap_rules::parse_shorthand(sh, p, cx)?,
        S::Border | S::BorderBlock | S::BorderInline => {
            let side = any_order(&ids[..3], p, cx)?;
            // `border` restablece ademas border-image.
            let sided = ids.len().min(12);
            if let Some(pieces) = cx.pieces {
                let mut pieces = pieces.borrow_mut();
                let read = pieces.clone();
                for (i, id) in ids.iter().enumerate().take(sided).skip(3) {
                    pieces.extend(read.iter().filter(|x| x.0 == ids[i % 3]).map(|x| (*id, x.1, x.2)));
                }
            }
            ids.iter().enumerate().map(|(i, id)| (*id, if i < sided { side[i % 3].1.clone() } else { initial(*id) })).collect()
        }
        S::BorderRadius => {
            // Sus esquinas se reparten sobre lo escrito (ver `written::radius_pieces`).
            note(cx, &ids[..1], p, p.pos());
            let r = crate::values::parse_radii(p, cx)?;
            let [a, b, c, d] = r;
            vec![
                (ids[0], V::border_top_left_radius(a)),
                (ids[1], V::border_top_left_radius(b)),
                (ids[2], V::border_top_left_radius(c)),
                (ids[3], V::border_top_left_radius(d)),
            ]
        }
        S::CornerShape
        | S::CornerTopShape
        | S::CornerRightShape
        | S::CornerBottomShape
        | S::CornerLeftShape
        | S::CornerBlockStartShape
        | S::CornerBlockEndShape
        | S::CornerInlineStartShape
        | S::CornerInlineEndShape
        | S::CornerTopLeft
        | S::CornerTopRight
        | S::CornerBottomRight
        | S::CornerBottomLeft
        | S::CornerStartStart
        | S::CornerStartEnd
        | S::CornerEndStart
        | S::CornerEndEnd
        | S::CornerTop
        | S::CornerRight
        | S::CornerBottom
        | S::CornerLeft
        | S::CornerBlockStart
        | S::CornerBlockEnd
        | S::CornerInlineStart
        | S::CornerInlineEnd
        | S::Corner => crate::corner::parse(ids, p, cx)?,
        S::BorderImage => border_image(p, cx)?,
        // `normal` es `none auto`; al omitir el recorte es `trim-both`.
        S::TextBox if p.keyword("normal") => vec![(ids[0], initial(ids[0])), (ids[1], initial(ids[1]))],
        S::TextBox => text_box(p, cx)?,
        S::Background => layers(p, cx, false)?,
        S::Mask => layers(p, cx, true)?,
        S::MaskPosition => {
            let pts = p.comma_list(|p| noted(cx, ids, p, |p| Point::parse(p, cx)))?;
            let (xs, ys): (Vec<_>, Vec<_>) = pts.into_iter().map(|pt| (pt.x, pt.y)).unzip();
            vec![(ids[0], V::mask_position_x(xs.into())), (ids[1], V::mask_position_y(ys.into()))]
        }
        S::BackgroundPosition => {
            let pts = p.comma_list(|p| noted(cx, ids, p, |p| Point::parse(p, cx)))?;
            let (xs, ys): (Vec<_>, Vec<_>) = pts.into_iter().map(|pt| (pt.x, pt.y)).unzip();
            vec![(ids[0], V::background_position_x(xs.into())), (ids[1], V::background_position_y(ys.into()))]
        }
        S::Font => font(p, cx)?,
        S::FontVariant => crate::font_variant::shorthand(p, cx)?,
        S::FontSynthesis => font_synthesis(p)?,
        S::ListStyle => {
            // `none` vale para el tipo y la imagen: se cuentan y se reparten al final.
            let (mut pos, mut image, mut ty, mut nones) = (None, None, None, 0);
            loop {
                if p.keyword("none") {
                    nones += 1;
                } else if pos.is_none()
                    && let Some(v) = one(ids[0], p, cx)
                {
                    pos = Some(v);
                } else if image.is_none()
                    && let Some(v) = one(ids[1], p, cx)
                {
                    image = Some(v);
                } else if ty.is_none()
                    && let Some(v) = one(ids[2], p, cx)
                {
                    ty = Some(v);
                } else {
                    break;
                }
            }
            let given = usize::from(image.is_some()) + usize::from(ty.is_some());
            if nones + given > 2 || (nones == 0 && given == 0 && pos.is_none()) {
                return None;
            }
            let none_type = nones > 0 && ty.is_none();
            vec![
                (ids[0], pos.unwrap_or_else(|| initial(ids[0]))),
                (ids[1], image.unwrap_or(V::list_style_image(Image::None))),
                (
                    ids[2],
                    match ty {
                        Some(t) => t,
                        None if none_type => V::list_style_type(ListStyleType::None),
                        None => initial(ids[2]),
                    },
                ),
            ]
        }
        S::Flex => flex(p, cx)?,
        S::PositionTry => {
            let order = p.attempt(|p| PositionTryOrder::parse(p, cx));
            let fallbacks = PositionTryFallbacks::parse(p, cx)?;
            vec![(ids[0], V::position_try_order(order.unwrap_or(PositionTryOrder::Normal))), (ids[1], V::position_try_fallbacks(fallbacks))]
        }
        S::Marker => {
            let v = one(ids[0], p, cx)?;
            ids.iter().map(|&id| (id, v.clone().retarget(id))).collect()
        }
        S::Gap | S::PlaceContent | S::PlaceItems | S::PlaceSelf | S::Overflow | S::OverscrollBehavior | S::ContainIntrinsicSize => pair(ids, p, cx)?,
        S::GridTemplate => grid_template(p, cx)?,
        S::Grid => grid(p, cx)?,
        S::GridRow | S::GridColumn => {
            let v = lines(p, cx, 2)?;
            let end = v.get(1).cloned().unwrap_or_else(|| v[0].implied());
            vec![(ids[0], V::grid_row_start(v[0].clone())), (ids[1], V::grid_row_start(end))]
        }
        S::GridArea => {
            let v = lines(p, cx, 4)?;
            let get = |i: usize, from: usize| v.get(i).cloned().unwrap_or_else(|| v.get(from).map_or(GridLine::Auto, GridLine::implied));
            let column_start = get(1, 0);
            vec![
                (ids[0], V::grid_row_start(v[0].clone())),
                (ids[1], V::grid_row_start(column_start.clone())),
                (ids[2], V::grid_row_start(get(2, 0))),
                (ids[3], V::grid_row_start(v.get(3).cloned().unwrap_or_else(|| column_start.implied()))),
            ]
        }
        S::Transition | S::Animation => timed_layers(ids, p, cx)?,
        S::ViewTimeline => {
            let layers = p.comma_list(|p| {
                let name = TimelineName::parse(p, cx)?;
                let (mut axis, mut inset) = (None, None);
                loop {
                    if axis.is_none()
                        && let Some(a) = TimelineAxis::parse(p, cx)
                    {
                        axis = Some(a);
                    } else if inset.is_none()
                        && let Some(i) = p.attempt(|p| ViewInset::parse(p, cx))
                    {
                        inset = Some(i);
                    } else {
                        break;
                    }
                }
                Some((name, axis.unwrap_or(TimelineAxis::Block), inset.unwrap_or(ViewInset::AUTO)))
            })?;
            let names: Vec<_> = layers.iter().map(|l| l.0.clone()).collect();
            let axes: Vec<_> = layers.iter().map(|l| l.1).collect();
            let insets: Vec<_> = layers.iter().map(|l| l.2.clone()).collect();
            vec![(ids[0], V::view_timeline_name(names.into())), (ids[1], V::view_timeline_axis(axes.into())), (ids[2], V::view_timeline_inset(insets.into()))]
        }
        S::AnimationRange => {
            let layers = p.comma_list(|p| {
                let start = AnimationRangeStart::parse(p, cx)?;
                let end = p.attempt(|p| AnimationRangeEnd::parse(p, cx)).unwrap_or_else(|| AnimationRangeEnd::implied_by(&start));
                Some((start, end))
            })?;
            let (starts, ends): (Vec<_>, Vec<_>) = layers.into_iter().unzip();
            vec![(ids[0], V::animation_range_start(starts.into())), (ids[1], V::animation_range_end(ends.into()))]
        }
        S::ScrollTimeline => {
            let layers = p.comma_list(|p| {
                let name = TimelineName::parse(p, cx)?;
                Some((name, TimelineAxis::parse(p, cx).unwrap_or(TimelineAxis::Block)))
            })?;
            let (names, axes): (Vec<_>, Vec<_>) = layers.into_iter().unzip();
            vec![(ids[0], V::scroll_timeline_name(names.into())), (ids[1], V::scroll_timeline_axis(axes.into()))]
        }
        S::WhiteSpace => {
            use TextWrapMode::{Nowrap, Wrap};
            use WhiteSpaceCollapse as C;
            // Las palabras de CSS 2, o las dos partes en cualquier orden (css-text-4 3).
            let named = p.attempt(|p| {
                Some(match &*lower(p.ident()?) {
                    "normal" => (C::Collapse, Wrap),
                    "pre" => (C::Preserve, Nowrap),
                    "pre-wrap" => (C::Preserve, Wrap),
                    "pre-line" => (C::PreserveBreaks, Wrap),
                    _ => return None,
                })
            });
            let (collapse, wrap) = if let Some(both) = named {
                both
            } else {
                let (mut collapse, mut wrap) = (None, None);
                loop {
                    if collapse.is_none()
                        && let Some(c) = C::parse(p, cx)
                    {
                        collapse = Some(c);
                    } else if wrap.is_none()
                        && let Some(w) = TextWrapMode::parse(p, cx)
                    {
                        wrap = Some(w);
                    } else {
                        break;
                    }
                }
                collapse.map(|_| ()).or(wrap.map(|_| ()))?;
                (collapse.unwrap_or(C::Collapse), wrap.unwrap_or(Wrap))
            };
            vec![(ids[0], V::white_space_collapse(collapse)), (ids[1], V::text_wrap_mode(wrap))]
        }
        S::Container => {
            let name = one(ids[0], p, cx)?;
            let ty = if p.delim('/') { one(ids[1], p, cx)? } else { initial(ids[1]) };
            vec![(ids[0], name), (ids[1], ty)]
        }
        S::Offset => {
            // `[<position>? [<path> [<distance> || <rotate>]?]?]! [/ <anchor>]?`
            let position = one(ids[0], p, cx);
            let path = one(ids[1], p, cx);
            let (mut distance, mut rotate) = (None, None);
            if path.is_some() {
                loop {
                    if distance.is_none()
                        && let Some(d) = one(ids[2], p, cx)
                    {
                        distance = Some(d);
                    } else if rotate.is_none()
                        && let Some(r) = one(ids[3], p, cx)
                    {
                        rotate = Some(r);
                    } else {
                        break;
                    }
                }
            }
            if position.is_none() && path.is_none() {
                return None;
            }
            let anchor = if p.delim('/') { Some(one(ids[4], p, cx)?) } else { None };
            [position, path, distance, rotate, anchor].into_iter().enumerate().map(|(i, v)| (ids[i], v.unwrap_or_else(|| initial(ids[i])))).collect()
        }
    };
    p.finish()?;
    // Cada valor lleva la variante de la familia de su destino.
    Some(
        out.into_iter()
            .map(|(id, v)| {
                let base = id.logical().map_or(id, |l| l.0);
                (id, v.retarget(base))
            })
            .collect(),
    )
}

/// El texto de un shorthand con las formas escritas. De cada longhand, `parts` trae lo que escribe
/// su valor y como se lee.
pub(crate) fn written(sh: ShorthandId, serialized: String, parts: &[(String, String)]) -> String {
    use ShorthandId as S;
    let ids = sh.longhands();
    let read = |i: usize| parts.get(i).map_or("", |p| p.1.as_str());
    let joined = |n: usize| (0..n).map(read).collect::<Vec<_>>().join(" ");
    match sh {
        // Los de cuatro lados y los de dos se abrevian comparando textos: `96px 1in` no es `96px`.
        S::Margin | S::Padding | S::ScrollPadding | S::ScrollMargin | S::Inset | S::BorderWidth | S::BorderStyle | S::BorderColor if parts.len() == 4 => {
            joined(if read(3) != read(1) {
                4
            } else if read(2) != read(0) {
                3
            } else if read(1) != read(0) {
                2
            } else {
                1
            })
        }
        S::MarginBlock
        | S::MarginInline
        | S::PaddingBlock
        | S::PaddingInline
        | S::InsetBlock
        | S::InsetInline
        | S::ScrollPaddingBlock
        | S::ScrollPaddingInline
        | S::ScrollMarginBlock
        | S::ScrollMarginInline
        | S::Gap
            if parts.len() == 2 =>
        {
            joined(if read(0) == read(1) { 1 } else { 2 })
        }
        // Las posiciones no se rehacen desde sus porcentajes: se cambia cada `x y` por el escrito.
        S::Background | S::Mask | S::BackgroundPosition | S::MaskPosition => {
            let x = ids.iter().position(|id| matches!(id, L::background_position_x | L::mask_position_x));
            let Some((px, py)) = x.and_then(|x| Some((parts.get(x)?, parts.get(x + 1)?))) else { return serialized };
            let layers = |s: &str| split_list(s).into_iter().map(str::to_string).collect::<Vec<_>>();
            let pair = |x: &str, y: &str| -> Vec<String> { layers(x).iter().zip(layers(y)).map(|(x, y)| format!("{} {y}", x.trim())).collect() };
            let (parsed, read) = (pair(&px.0, &py.0), pair(&px.1, &py.1));
            if matches!(sh, S::BackgroundPosition | S::MaskPosition) {
                return read.join(", ");
            }
            let mut out = serialized;
            let mut from = 0;
            for (old, new) in parsed.iter().zip(&read) {
                if let Some(at) = out[from..].find(old.as_str()) {
                    out.replace_range(from + at..from + at + old.len(), new);
                    from += at + new.len();
                }
            }
            // Las posiciones ya estan puestas: sus palabras no deben caer en un `0%` de un degradado.
            let texts: Vec<String> = ids
                .iter()
                .zip(parts)
                .map(|(id, p)| {
                    let position = matches!(id, L::background_position_x | L::background_position_y | L::mask_position_x | L::mask_position_y);
                    if position { String::new() } else { p.1.clone() }
                })
                .collect();
            crate::written::shorthand(&out, ids, &texts)
        }
        _ => {
            let texts: Vec<String> = parts.iter().map(|p| p.1.clone()).collect();
            crate::written::shorthand(&serialized, ids, &texts)
        }
    }
}

/// Serializa un shorthand a partir de sus longhands; `None` si no puede representarse.
pub(crate) fn serialize(sh: ShorthandId, get: &dyn Fn(LonghandId) -> Option<PropertyValue>) -> Option<String> {
    compose(sh, get, false)
}

/// La de un valor calculado (CSSOM 9): se compone de los de sus partes. Los bordes, `outline` y
/// `background` se dan enteros, como los leen las webs (CSSOM manda no acortar lo que las rompe);
/// las demas, en su forma corta.
pub(crate) fn serialize_computed(sh: ShorthandId, get: &dyn Fn(LonghandId) -> Option<PropertyValue>) -> Option<String> {
    compose(sh, get, true)
}

fn compose(sh: ShorthandId, get: &dyn Fn(LonghandId) -> Option<PropertyValue>, computed: bool) -> Option<String> {
    use ShorthandId as S;
    let ids = sh.longhands();
    let values: Vec<PropertyValue> = ids.iter().map(|id| get(*id)).collect::<Option<_>>()?;
    let css: Vec<String> = values.iter().map(PropertyValue::to_css).collect();
    let is_initial = |i: usize| values[i] == initial(ids[i]);
    let non_initial = |range: std::ops::Range<usize>, fallback: usize| {
        let parts: Vec<&str> = range.filter(|i| !is_initial(*i)).map(|i| css[i].as_str()).collect();
        if parts.is_empty() { css[fallback].clone() } else { parts.join(" ") }
    };
    Some(match sh {
        S::All => return None,
        S::Margin | S::Padding | S::ScrollPadding | S::ScrollMargin | S::Inset | S::BorderWidth | S::BorderStyle | S::BorderColor => {
            let n = if css[3] != css[1] {
                4
            } else if css[2] != css[0] {
                3
            } else if css[1] != css[0] {
                2
            } else {
                1
            };
            css[..n].join(" ")
        }
        S::MarginBlock
        | S::MarginInline
        | S::PaddingBlock
        | S::PaddingInline
        | S::InsetBlock
        | S::InsetInline
        | S::ScrollPaddingBlock
        | S::ScrollPaddingInline
        | S::ScrollMarginBlock
        | S::ScrollMarginInline
        | S::BorderBlockWidth
        | S::BorderBlockStyle
        | S::BorderBlockColor
        | S::BorderInlineWidth
        | S::BorderInlineStyle
        | S::BorderInlineColor
        | S::Gap
        | S::PlaceContent
        | S::PlaceItems
        | S::PlaceSelf
        | S::Overflow
        | S::OverscrollBehavior
        | S::ContainIntrinsicSize => {
            if css[0] == css[1] {
                css[0].clone()
            } else {
                css.join(" ")
            }
        }
        S::BorderTop
        | S::BorderRight
        | S::BorderBottom
        | S::BorderLeft
        | S::BorderBlockStart
        | S::BorderBlockEnd
        | S::BorderInlineStart
        | S::BorderInlineEnd
        | S::Outline
            if computed =>
        {
            css[..3].join(" ")
        }
        S::ColumnRule | S::RowRule if gap_rules::is_list(&values) => gap_rules::serialize_list(&values, computed)?,
        // El estilo `none` se calla; la anchura y el color, no.
        S::ColumnRule | S::RowRule if computed => {
            if is_initial(1) {
                format!("{} {}", css[0], css[2])
            } else {
                css[..3].join(" ")
            }
        }
        S::BorderTop
        | S::BorderRight
        | S::BorderBottom
        | S::BorderLeft
        | S::BorderBlockStart
        | S::BorderBlockEnd
        | S::BorderInlineStart
        | S::BorderInlineEnd
        | S::Outline
        | S::ColumnRule
        | S::RowRule => non_initial(0..3, 0),
        // Los dos ejes iguales, o no hay forma corta.
        S::Rule => {
            let [a, b] = [ShorthandId::ColumnRule, ShorthandId::RowRule].map(|sh| compose(sh, get, computed));
            a.filter(|a| Some(a) == b.as_ref())?
        }
        S::RuleWidth
        | S::RuleStyle
        | S::RuleColor
        | S::RuleBreak
        | S::RuleVisibilityItems
        | S::ColumnRuleInsetStart
        | S::ColumnRuleInsetEnd
        | S::RowRuleInsetStart
        | S::RowRuleInsetEnd
        | S::RuleInsetStart
        | S::RuleInsetEnd => css.windows(2).all(|w| w[0] == w[1]).then(|| css[0].clone())?,
        S::ColumnRuleInsetCap | S::ColumnRuleInsetJunction | S::RowRuleInsetCap | S::RowRuleInsetJunction => gap_rules::pair(&css[0], &css[1]),
        S::RuleInsetCap | S::RuleInsetJunction => (css[..2] == css[2..]).then(|| gap_rules::pair(&css[0], &css[1]))?,
        S::ColumnRuleInset | S::RowRuleInset | S::RuleInset => {
            if css.len() == 8 && css[..4] != css[4..] {
                return None;
            }
            let (cap, junction) = (gap_rules::pair(&css[0], &css[1]), gap_rules::pair(&css[2], &css[3]));
            if cap == junction { cap } else { format!("{cap} / {junction}") }
        }
        S::Columns | S::FlexFlow | S::TextWrap => non_initial(0..2, 0),
        S::TextBox => match (css[0].as_str(), css[1].as_str()) {
            ("none", "auto") => "normal".into(),
            ("trim-both", edge) if edge != "auto" => edge.into(),
            (trim, "auto") => trim.into(),
            (trim, edge) => format!("{trim} {edge}"),
        },
        S::Marker => css.iter().all(|c| *c == css[0]).then(|| css[0].clone())?,
        // El orden `normal` se calla.
        S::PositionTry if is_initial(0) => css[1].clone(),
        S::PositionTry => css.join(" "),
        // Como en Chrome: el primero siempre, el color si no es el inicial.
        S::WebkitTextStroke | S::TextEmphasis => {
            if is_initial(1) {
                css[0].clone()
            } else {
                css.join(" ")
            }
        }
        // En el orden de la gramatica: linea, grosor, estilo y color (css-text-decor-4 2.1).
        S::TextDecoration => {
            let parts: Vec<&str> = [0, 3, 1, 2].into_iter().filter(|i| !is_initial(*i)).map(|i| css[i].as_str()).collect();
            if parts.is_empty() { css[0].clone() } else { parts.join(" ") }
        }
        S::Border | S::BorderBlock | S::BorderInline => {
            let same = (3..ids.len().min(12)).all(|i| css[i] == css[i % 3]);
            let image = (12..ids.len()).all(is_initial);
            (same && image).then(|| if computed { css[..3].join(" ") } else { non_initial(0..3, 0) })?
        }
        S::BorderRadius => {
            let r: Vec<Pair> = values
                .iter()
                .filter_map(|v| match v {
                    V::border_top_left_radius(p) | V::border_top_right_radius(p) | V::border_bottom_right_radius(p) | V::border_bottom_left_radius(p) => {
                        Some(p.clone())
                    }
                    _ => None,
                })
                .collect();
            let r: [Pair; 4] = r.try_into().ok()?;
            let mut s = String::new();
            crate::values::write_radii(&r, &mut s);
            s
        }
        S::CornerShape
        | S::CornerTopShape
        | S::CornerRightShape
        | S::CornerBottomShape
        | S::CornerLeftShape
        | S::CornerBlockStartShape
        | S::CornerBlockEndShape
        | S::CornerInlineStartShape
        | S::CornerInlineEndShape
        | S::CornerTopLeft
        | S::CornerTopRight
        | S::CornerBottomRight
        | S::CornerBottomLeft
        | S::CornerStartStart
        | S::CornerStartEnd
        | S::CornerEndStart
        | S::CornerEndEnd
        | S::CornerTop
        | S::CornerRight
        | S::CornerBottom
        | S::CornerLeft
        | S::CornerBlockStart
        | S::CornerBlockEnd
        | S::CornerInlineStart
        | S::CornerInlineEnd
        | S::Corner => crate::corner::serialize(&values)?,
        S::BorderImage => {
            // La forma mas corta: lo inicial se omite, y lo que va tras `/` necesita el corte.
            let mut parts: Vec<String> = Vec::new();
            if !is_initial(0) {
                parts.push(css[0].clone());
            }
            match (is_initial(2), is_initial(3)) {
                (true, true) if is_initial(1) => {}
                (true, true) => parts.push(css[1].clone()),
                (false, true) => parts.push(format!("{} / {}", css[1], css[2])),
                (true, false) => parts.push(format!("{} / / {}", css[1], css[3])),
                (false, false) => parts.push(format!("{} / {} / {}", css[1], css[2], css[3])),
            }
            if !is_initial(4) {
                parts.push(css[4].clone());
            }
            if parts.is_empty() { css[0].clone() } else { parts.join(" ") }
        }
        S::BackgroundPosition | S::MaskPosition => {
            let (xs, ys) = (split_list(&css[0]), split_list(&css[1]));
            (xs.len() == ys.len()).then_some(())?;
            let pts: Vec<String> = xs.iter().zip(&ys).map(|(x, y)| format!("{x} {y}")).collect();
            pts.join(", ")
        }
        S::Background | S::Mask => {
            let mask = matches!(sh, S::Mask);
            let lists: Vec<Vec<&str>> = css[..if mask { 9 } else { 8 }].iter().map(|s| split_list(s)).collect();
            let n = lists[0].len();
            // Calculadas, las capas son tantas como imagenes: las demas listas se repiten o se
            // cortan (css-backgrounds-3 2.1).
            (computed || lists.iter().all(|l| l.len() == n)).then_some(())?;
            let defaults = if mask {
                ["none", "0%", "0%", "auto", "repeat", "add", "border-box", "border-box", "match-source"]
            } else {
                ["none", "0%", "0%", "auto", "repeat", "scroll", "padding-box", "border-box", ""]
            };
            let mut layers = Vec::new();
            for layer in 0..n {
                let l: Vec<&str> = lists.iter().map(|v| v[layer % v.len()]).collect();
                if computed && !mask {
                    let color = if layer == n - 1 { format!("{} ", css[8]) } else { String::new() };
                    layers.push(format!("{color}{} {} {} {} {} / {} {} {}", l[0], l[4], l[5], l[1], l[2], l[3], l[6], l[7]));
                    continue;
                }
                let mut parts: Vec<String> = Vec::new();
                if l[0] != defaults[0] {
                    parts.push(l[0].into());
                }
                let sized = l[3] != defaults[3];
                if l[1] != defaults[1] || l[2] != defaults[2] || sized {
                    parts.push(format!("{} {}", l[1], l[2]));
                    if sized {
                        parts.push(format!("/ {}", l[3]));
                    }
                }
                parts.extend([4, 5].iter().filter(|i| l[**i] != defaults[**i]).map(|i| l[*i].to_string()));
                if l[6] != defaults[6] || l[7] != defaults[7] {
                    parts.push(if l[6] == l[7] { l[6].into() } else { format!("{} {}", l[6], l[7]) });
                }
                if mask && l[8] != defaults[8] {
                    parts.push(l[8].into());
                }
                if !mask && layer == n - 1 && !is_initial(8) {
                    parts.push(css[8].clone());
                }
                layers.push(if parts.is_empty() { "none".into() } else { parts.join(" ") });
            }
            layers.join(", ")
        }
        S::Font => {
            // Lo que `font` no sabe escribir tiene que estar en su valor inicial, y de las
            // versalitas solo admite las de CSS 2.1.
            if !(7..ids.len()).all(is_initial) || !matches!(css[1].as_str(), "normal" | "small-caps") {
                return None;
            }
            // La abreviatura solo admite la anchura por su nombre (css-fonts-4 2.7).
            let V::font_stretch(stretch) = &values[3] else { return None };
            let stretch = stretch.name()?;
            let head = (0..4).filter(|i| !is_initial(*i)).map(|i| if i == 3 { stretch } else { css[i].as_str() });
            let mut s: String = head.flat_map(|part| [part, " "]).collect();
            s.push_str(&css[4]);
            if !is_initial(5) {
                s = format!("{s} / {}", css[5]);
            }
            format!("{s} {}", css[6])
        }
        S::FontVariant => crate::font_variant::serialize(&css)?,
        S::FontSynthesis => {
            let weight = if css[0] == "auto" { Some("weight") } else { None };
            let style = match css[1].as_str() {
                "auto" => Some("style"),
                "oblique-only" => Some("oblique-only"),
                _ => None,
            };
            let caps = if css[2] == "auto" { Some("small-caps") } else { None };
            let parts: Vec<&str> = weight.into_iter().chain(style).chain(caps).collect();
            if parts.is_empty() { "none".into() } else { parts.join(" ") }
        }
        S::ListStyle => non_initial(0..3, 2),
        S::Flex => css.join(" "),
        S::GridTemplate | S::Grid => {
            if !(3..ids.len()).all(is_initial) {
                return None;
            }
            if (0..3).all(is_initial) {
                "none".into()
            } else if is_initial(2) {
                format!("{} / {}", css[0], css[1])
            } else {
                // Con areas: una cadena por fila seguida de su tamano.
                let (V::grid_template_areas(GridAreas(Some(areas))), V::grid_template_rows(rows)) = (&values[2], &values[0]) else {
                    return None;
                };
                let GridTemplate::Tracks(items) = rows else { return None };
                let sizes: Vec<&TrackItem> = items.iter().filter(|i| matches!(i, TrackItem::Size(_))).collect();
                (sizes.len() == areas.rows.len() && sizes.len() == items.len()).then_some(())?;
                let mut s = String::new();
                for (row, size) in areas.rows.iter().zip(sizes) {
                    crate::util::write_string(&crate::values::area_row_text(row), &mut s);
                    if let TrackItem::Size(t) = size
                        && *t != TrackSize::AUTO
                    {
                        s.push(' ');
                        t.write(&mut s);
                    }
                    s.push(' ');
                }
                s.pop();
                if !is_initial(1) {
                    s = format!("{s} / {}", css[1]);
                }
                s
            }
        }
        S::GridRow | S::GridColumn => {
            if css[1] == "auto" || css[0] == css[1] && implied_equal(&values[0]) {
                css[0].clone()
            } else {
                css.join(" / ")
            }
        }
        S::GridArea => {
            let mut n = 4;
            while n > 1 && css[n - 1] == "auto" {
                n -= 1;
            }
            css[..n].join(" / ")
        }
        S::Transition | S::Animation => {
            // Un tramo que no sea el inicial no tiene como escribirse.
            let ids = sh.longhands();
            if ids.iter().zip(&css).any(|(id, v)| reset_only(*id) && v != "normal") {
                return None;
            }
            let mut lists: Vec<Vec<&str>> = css.iter().zip(ids).filter(|(_, id)| !reset_only(**id)).map(|(s, _)| split_list(s)).collect();
            let n = lists[0].len();
            let animation = matches!(sh, S::Animation);
            // Un `auto` solo es el reloj en todas las capas: las listas cortas se repiten
            // (css-animations-2 4), y asi se lee lo computado de quien no nombra linea.
            if animation && lists[8] == ["auto"] {
                lists[8] = vec!["auto"; n];
            }
            lists.iter().all(|l| l.len() == n).then_some(())?;
            let layers: Vec<String> = (0..n).map(|layer| timed_text(animation, &lists.iter().map(|l| l[layer]).collect::<Vec<_>>())).collect();
            layers.join(", ")
        }
        S::ViewTimeline => {
            let (names, axes, insets) = (split_list(&css[0]), split_list(&css[1]), split_list(&css[2]));
            (names.len() == axes.len() && names.len() == insets.len()).then_some(())?;
            let layer = |i: usize| {
                let mut out = names[i].to_string();
                for (v, default) in [(axes[i], "block"), (insets[i], "auto")] {
                    if v != default {
                        out.push(' ');
                        out.push_str(v);
                    }
                }
                out
            };
            (0..names.len()).map(layer).collect::<Vec<_>>().join(", ")
        }
        S::AnimationRange => {
            let (starts, ends) = (split_list(&css[0]), split_list(&css[1]));
            (starts.len() == ends.len()).then_some(())?;
            // Se calla el final que la abreviatura daria con ese principio.
            let layer = |(start, end): (&&str, &&str)| {
                let name = start.split(' ').next().filter(|w| TimelineRangeName::from_keyword(w).is_some());
                let implied = name.unwrap_or("normal");
                let bare_end = *end != "normal" && TimelineRangeName::from_keyword(end.split(' ').next().unwrap_or(end)).is_none();
                match name {
                    _ if *end == implied => (*start).to_string(),
                    // Sin su porcentaje, el nombre se llevaria el final.
                    Some(name) if *start == name && bare_end => format!("{start} 0% {end}"),
                    _ => format!("{start} {end}"),
                }
            };
            starts.iter().zip(&ends).map(layer).collect::<Vec<_>>().join(", ")
        }
        S::ScrollTimeline => {
            let (names, axes) = (split_list(&css[0]), split_list(&css[1]));
            (names.len() == axes.len()).then_some(())?;
            let layer = |(n, a): (&&str, &&str)| if *a == "block" { (*n).to_string() } else { format!("{n} {a}") };
            names.iter().zip(&axes).map(layer).collect::<Vec<_>>().join(", ")
        }
        S::WhiteSpace => match (css[0].as_str(), css[1].as_str()) {
            ("collapse", "wrap") => "normal".into(),
            ("preserve", "nowrap") => "pre".into(),
            ("preserve", "wrap") => "pre-wrap".into(),
            ("preserve-breaks", "wrap") => "pre-line".into(),
            _ => non_initial(0..2, 0),
        },
        S::Container => {
            if is_initial(1) {
                css[0].clone()
            } else {
                css.join(" / ")
            }
        }
        S::Offset => {
            let mut parts = Vec::new();
            if !is_initial(0) {
                parts.push(css[0].clone());
            }
            if !(is_initial(1) && is_initial(2) && is_initial(3)) {
                parts.push(css[1].clone());
                parts.extend((2..4).filter(|i| !is_initial(*i)).map(|i| css[i].clone()));
            }
            let mut out = if parts.is_empty() { css[0].clone() } else { parts.join(" ") };
            if !is_initial(4) {
                out.push_str(" / ");
                out.push_str(&css[4]);
            }
            out
        }
    })
}

/// Una capa de `transition` o `animation` como la escriben Chrome y Firefox: callando lo que vale
/// lo de siempre, salvo que sin ello lo escrito se leyera de otra forma. `parts` va en el orden de
/// las propiedades de la abreviatura: la primera es el nombre, la segunda la duracion y, en
/// `animation`, la ultima la linea de tiempo.
fn timed_text(animation: bool, parts: &[&str]) -> String {
    let defaults: &[&str] = if animation { &["0s", "ease", "0s", "1", "normal", "none", "running", "auto"] } else { &["0s", "ease", "0s", "normal"] };
    let (name, unnamed) = (parts[0], if animation { "none" } else { "all" });
    // Con retraso, la duracion no se puede callar: el retraso se leeria como ella.
    let delayed = parts.get(3).is_some_and(|d| *d != "0s");
    let timeline = if animation { parts[8] } else { "auto" };
    // Tras un `--x` suelto va el nombre, y `none` es antes relleno y nombre que linea.
    let after_name = timeline == "none" || timeline.starts_with("--");
    let named = name != unnamed || (animation && after_name);
    // Un nombre que es tambien palabra de otra parte solo se lee como nombre con esa ya escrita.
    let takes = |i: usize| {
        let words: &[&str] = match i {
            0 => &["auto"],
            1 => &["linear", "ease", "ease-in", "ease-out", "ease-in-out", "step-start", "step-end"],
            3 => &["infinite"],
            4 => &["normal", "reverse", "alternate", "alternate-reverse"],
            5 => &["forwards", "backwards", "both"],
            6 => &["running", "paused"],
            _ => &[],
        };
        animation && words.iter().any(|w| name.eq_ignore_ascii_case(w))
    };
    let mut out: Vec<&str> = Vec::new();
    for (i, (v, default)) in parts.iter().skip(1).zip(defaults).enumerate() {
        let needed = match i {
            // Con el reloj `auto` es `0s`; con otra linea, no.
            0 => delayed || takes(0) || (*v != "auto" && (timeline != "auto" || v != default)),
            5 => v != default || takes(5) || timeline == "none" || (after_name && name == unnamed),
            7 => false,
            _ => v != default || takes(i),
        };
        if needed {
            out.push(v);
        }
    }
    if named {
        // El nombre de la animacion va al final; la propiedad de la transicion, al principio.
        out.insert(if animation { out.len() } else { 0 }, name);
    }
    if timeline != "auto" {
        out.push(timeline);
    }
    if out.is_empty() {
        out.push(unnamed);
    }
    out.join(" ")
}

fn implied_equal(v: &PropertyValue) -> bool {
    matches!(v, V::grid_row_start(l) | V::grid_column_start(l) if l.implied() == *l)
}

/// Divide por las comas de nivel superior.
fn split_list(s: &str) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0i32, 0, Vec::new());
    let mut quote = None;
    for (i, c) in s.char_indices() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(s[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(s[start..].trim());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializar un bloque da por hecho que una abreviatura necesita tantas declaraciones como
    /// longhands tiene: ninguna puede repetir una.
    #[test]
    fn no_shorthand_repeats_a_longhand() {
        for s in ShorthandId::ALL {
            let parts = s.longhands();
            for (i, p) in parts.iter().enumerate() {
                assert!(!parts[..i].contains(p), "{}", s.name());
            }
        }
    }
}
