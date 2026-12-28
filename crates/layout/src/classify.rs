//! Preguntas sobre el estilo que deciden que clase de caja genera cada elemento.

use crate::DefaultText;
use crate::tree::{Kind, flag::*};
use sillar_css::values::*;
use sillar_css::{ComputedStyle, LonghandId};
use sillar_dom::{Element, Namespace};
use std::rc::Rc;

/// Propiedades que solo afectan a la pintura, incluido el orden de apilamiento.
fn paint_only(id: LonghandId) -> bool {
    use LonghandId as L;
    let decoration = (L::transition_property.index()..=L::timeline_scope.index()).contains(&id.index())
        || (L::background_color.index()..=L::background_blend_mode.index()).contains(&id.index())
        || (L::mask_image.index()..=L::mask_composite.index()).contains(&id.index())
        || (L::scroll_padding_top.index()..=L::scroll_margin_left.index()).contains(&id.index())
        || (L::border_top_color.index()..=L::border_image_repeat.index()).contains(&id.index())
        // Las de SVG no tocan la disposicion de las cajas.
        || (L::fill.index()..=L::paint_order.index()).contains(&id.index())
        || (L::stop_color.index()..=L::svg_y.index()).contains(&id.index());
    decoration
        || matches!(
            id,
            L::color
                | L::z_index
                | L::object_fit
                | L::object_position
                | L::text_shadow
                | L::text_underline_offset
                | L::text_decoration_skip_ink
                | L::text_decoration_line
                | L::text_decoration_style
                | L::text_decoration_color
                | L::text_decoration_thickness
                | L::webkit_text_fill_color
                | L::webkit_text_stroke_color
                | L::webkit_text_stroke_width
                | L::text_emphasis_color
                | L::visibility
                | L::cursor
                | L::pointer_events
                | L::color_scheme
                | L::caret_color
                | L::accent_color
                | L::image_rendering
                | L::opacity
                | L::perspective_origin
                | L::backface_visibility
                | L::box_shadow
                | L::mix_blend_mode
                | L::isolation
                | L::clip
                | L::clip_path
                | L::user_select
                | L::touch_action
                | L::scroll_behavior
                | L::overscroll_behavior_x
                | L::overscroll_behavior_y
                | L::overflow_anchor
                | L::column_rule_color
                | L::row_rule_color
        )
}

pub(crate) fn only_paint_differs(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    same_placement(a, b) && differ_only(a, b, paint_only)
}

/// Todo lo que cambia de `a` a `b` cumple `kind`. Con `zoom`, su entrada de la diferencia tambien salta
/// si cambio algo del computado que lleva dentro: cuenta solo si cambia lo que multiplica.
fn differ_only(a: &ComputedStyle, b: &ComputedStyle, kind: impl Fn(LonghandId) -> bool) -> bool {
    let same_zoom = a.zoom_factor() == b.zoom_factor() && a.effective_zoom() == b.effective_zoom();
    a.diff(b).into_iter().all(|id| kind(id) || same_zoom && id == LonghandId::zoom)
}

/// Coinciden en lo que decide la colocacion sin ser una propiedad que comparar.
fn same_placement(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    let collapse = |s: &ComputedStyle| s.inherited.visibility == Visibility::Collapse;
    // Lo que decide la colocacion y no es ninguna propiedad (la posicion estatica y el bloque
    // contenedor de la capa superior).
    let placed = a.original_display == b.original_display && a.top_layer == b.top_layer && a.position_tries == b.position_tries;
    collapse(a) == collapse(b) && placed
}

/// Con solo estas diferencias la lista de pintado es la misma: sus elementos nombran cajas, y los
/// colores y fondos se leen al grabarla. El lienzo elige entre la raiz y el `<body>` por sus
/// fondos, asi que de esas dos cajas no vale.
pub(crate) fn same_paint_list(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    differ_only(a, b, |id| kept_in_list(a, b, id))
}

/// Cambiar `id` de `a` a `b` deja la lista de pintado como esta.
fn kept_in_list(a: &ComputedStyle, b: &ComputedStyle, id: LonghandId) -> bool {
    use LonghandId as L;
    (L::background_color.index()..=L::background_blend_mode.index()).contains(&id.index())
        // Con o sin grupo de opacidad el apilamiento es otro; entre dos grupos, no.
        || (id == L::opacity && a.effects.opacity.0 < 1.0 && b.effects.opacity.0 < 1.0)
        || matches!(
            id,
            L::color
                | L::border_top_color
                | L::border_right_color
                | L::border_bottom_color
                | L::border_left_color
                | L::outline_color
                | L::text_decoration_color
                | L::text_emphasis_color
                | L::webkit_text_fill_color
                | L::webkit_text_stroke_color
                | L::column_rule_color
                | L::row_rule_color
                | L::caret_color
                | L::accent_color
                | L::box_shadow
                | L::text_shadow
                | L::cursor
        )
}

/// La lista vale cambiando solo las matrices de sus `PushTransform`.
pub(crate) fn only_matrices_differ(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    has_transform(a) == has_transform(b) && differ_only(a, b, |id| moves(id) || kept_in_list(a, b, id))
}

/// Con solo estas diferencias ninguna caja cambia de sitio ni de tamano, salvo lo posicionado si
/// cambia quien es su bloque contenedor.
pub(crate) fn only_transform_differs(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    same_placement(a, b) && differ_only(a, b, |id| paint_only(id) || moves(id))
}

/// Con solo estas diferencias las cajas y su texto preparado valen: basta volver a colocar la caja
/// y las que la contienen.
pub(crate) fn only_spacing_differs(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    use LonghandId as L;
    let spaces = |id| {
        matches!(
            id,
            L::margin_top
                | L::margin_right
                | L::margin_bottom
                | L::margin_left
                | L::padding_top
                | L::padding_right
                | L::padding_bottom
                | L::padding_left
                | L::row_gap
                | L::column_gap
        )
    };
    // Que los margenes la atraviesen se decide al ordenar las cajas, que aqui no se rehace.
    same_placement(a, b) && collapses_through(a) == collapses_through(b) && differ_only(a, b, |id| paint_only(id) || spaces(id))
}

/// Las propiedades de la matriz de una caja.
fn moves(id: LonghandId) -> bool {
    use LonghandId as L;
    matches!(id, L::transform | L::translate | L::rotate | L::scale | L::transform_origin | L::transform_box)
}

pub(crate) fn is_scroller(st: &ComputedStyle) -> bool {
    st.layout.overflow_x.is_scroll_container() || st.layout.overflow_y.is_scroll_container()
}

pub(crate) fn has_transform(st: &ComputedStyle) -> bool {
    let e = &st.effects;
    !e.transform.is_none() || e.translate.0.is_some() || e.rotate.0.is_some() || e.scale.0.is_some() || !e.offset_path.is_none()
}

/// El elemento es bloque contenedor tambien de los descendientes `fixed`.
pub(crate) fn contains_fixed(st: &ComputedStyle) -> bool {
    let e = &st.effects;
    has_transform(st)
        || e.perspective != AutoLength::Auto
        || !e.filter.is_empty()
        || !e.backdrop_filter.is_empty()
        || e.transform_style == TransformStyle::Preserve3d
        || e.will_change
            .0
            .iter()
            .any(|w| matches!(&*w.0, "transform" | "translate" | "rotate" | "scale" | "offset-path" | "perspective" | "filter" | "backdrop-filter"))
}

pub(crate) fn pct_height(st: &ComputedStyle) -> bool {
    let pct = |s: &Size| matches!(s, Size::Length(l) if l.has_percent()) || *s == Size::Stretch;
    pct(&st.layout.height) || pct(&st.layout.min_height) || pct(&st.layout.max_height)
}

/// Todo el texto son espacios que se colapsan con ese estilo.
pub(crate) fn all_collapsible(text: &str, st: &ComputedStyle) -> bool {
    use WhiteSpaceCollapse as W;
    let mode = st.text.white_space_collapse;
    text.bytes().all(|c| match c {
        b' ' | b'\t' => matches!(mode, W::Collapse | W::PreserveBreaks),
        b'\n' | b'\r' | b'\x0c' => mode == W::Collapse,
        _ => false,
    })
}

/// Estilo de una caja anonima: hereda de `p` y lo demas es inicial.
pub(crate) fn anonymous(p: &ComputedStyle) -> ComputedStyle {
    thread_local! {
        // En el estilo inicial los bordes miden 3 px aunque no tengan estilo.
        static BASE: ComputedStyle = {
            let mut s = (*ComputedStyle::initial()).clone();
            let r = Rc::make_mut(&mut s.surround);
            for w in [
                &mut r.border_top_width,
                &mut r.border_right_width,
                &mut r.border_bottom_width,
                &mut r.border_left_width,
                &mut r.outline_width,
            ] {
                *w = Length(0.0);
            }
            s
        };
    }
    let mut s = BASE.with(ComputedStyle::clone);
    s.font = p.font.clone();
    s.text = p.text.clone();
    s.inherited = p.inherited.clone();
    s.custom = p.custom.clone();
    s
}

/// Nada en la propia caja impide que sus margenes superior e inferior se junten.
pub(crate) fn collapses_through(st: &ComputedStyle) -> bool {
    let (s, l) = (&st.surround, &st.layout);
    s.border_top_width.0 == 0.0
        && s.border_bottom_width.0 == 0.0
        && s.padding_top.is_zero()
        && s.padding_bottom.is_zero()
        // Un alto con porcentaje cuenta como `auto` si su bloque contenedor no tiene alto
        // definido (10.5), y un alto que `max-height` puede dejar en cero tambien vale; eso solo
        // se sabe al colocarla (`Engine::collapses_now`).
        && (!matches!(&l.height, Size::Length(v) if !v.is_zero() && !v.has_percent())
            || matches!(&l.max_height, Size::Length(v) if v.is_zero() || v.has_percent()) || l.max_height == Size::Stretch)
        && !matches!(&l.min_height, Size::Length(v) if !v.is_zero() && !v.has_percent())
        && l.aspect_ratio.ratio.is_none()
}

/// Sin margen, borde ni relleno en los extremos de una caja en linea.
pub(crate) fn no_inline_edges(st: &ComputedStyle) -> bool {
    let s = &st.surround;
    let zero = |m: &AutoLength| matches!(m, AutoLength::Auto) || *m == AutoLength::ZERO;
    s.border_left_width.0 == 0.0
        && s.border_right_width.0 == 0.0
        && s.padding_left.is_zero()
        && s.padding_right.is_zero()
        && zero(&s.margin_left)
        && zero(&s.margin_right)
}

/// Elementos cuyo contenido puede pintar el integrador.
pub(crate) fn maybe_replaced(e: &Element) -> bool {
    match e.namespace {
        Namespace::Svg => e.name == "svg",
        Namespace::MathMl | Namespace::Other => false,
        Namespace::Html => match &*e.name.as_str() {
            "input" => button_input(e).is_none(),
            n => matches!(n, "img" | "video" | "audio" | "canvas" | "iframe" | "frame" | "embed" | "object" | "textarea" | "select" | "meter" | "progress"),
        },
    }
}

/// Una casilla o un boton de radio sin aspecto nativo: como en Chrome, una caja corriente, con
/// sus `::before` y `::after`.
pub(crate) fn plain_toggle(e: &Element, st: &ComputedStyle) -> bool {
    st.misc.appearance == Appearance::None
        && e.is_html("input")
        && e.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox") || t.eq_ignore_ascii_case("radio"))
}

/// Si un `<input>` se comporta como boton, el texto que le pone el navegador cuando no tiene
/// `value` (`type=button` no pone ninguno).
pub(crate) fn button_input(e: &Element) -> Option<Option<DefaultText>> {
    if !e.is_html("input") {
        return None;
    }
    match &*e.attr("type")?.to_ascii_lowercase() {
        "button" => Some(None),
        "submit" => Some(Some(DefaultText::Submit)),
        "reset" => Some(Some(DefaultText::Reset)),
        _ => None,
    }
}

pub(crate) fn classify(e: &Element, st: &ComputedStyle, replaced: bool, in_flex: bool, is_root: bool) -> (Kind, u32) {
    let (mut kind, mut flags) = classify_display(st, in_flex || is_root);
    if is_root {
        flags |= BFC;
        flags &= !(FLOAT | INLINE_LEVEL | OOF);
    }
    if in_flex && flags & OOF == 0 {
        flags = (flags | BFC | ITEM) & !FLOAT;
    }
    if replaced {
        let field = e.namespace == Namespace::Html
            && (e.name == "select" || e.name == "textarea" || e.name == "input" && !e.attr("type").is_some_and(|t| t.eq_ignore_ascii_case("image")));
        if field {
            flags |= CONTROL;
        }
        return (Kind::Replaced, (flags | BFC) & !(CELL | CAPTION | CLAMP | MULTICOL));
    }
    if e.namespace != Namespace::Html {
        return (kind, flags);
    }
    if e.name == "button" || button_input(e).is_some() {
        flags |= FIT;
    }
    match &*e.name.as_str() {
        "br" => return (Kind::Br, INLINE_LEVEL),
        // Aun con `display: inline` son cajas atomicas, y no centran su contenido como un boton.
        "input" if plain_toggle(e, st) && matches!(kind, Kind::Inline | Kind::Block) => {
            if kind == Kind::Inline {
                flags |= INLINE_LEVEL;
            }
            kind = Kind::Block;
            flags |= BFC;
        }
        "wbr" => return (Kind::Wbr, INLINE_LEVEL),
        "button" | "input" if matches!(kind, Kind::Inline | Kind::Block) => {
            if kind == Kind::Inline {
                flags |= INLINE_LEVEL;
            }
            kind = Kind::Block;
            flags |= BFC | BUTTON;
        }
        // Como Chrome: en un `<fieldset>`, `inline` vale como `inline-block` y los `display` de
        // tabla como `block`.
        "fieldset" if !matches!(kind, Kind::Flex | Kind::Grid) => {
            if kind == Kind::Inline {
                flags |= INLINE_LEVEL;
            }
            kind = Kind::Block;
            flags = flags & !(CELL | CAPTION | HEADER | FOOTER) | BFC | FIELDSET;
        }
        "legend" if flags & (FLOAT | OOF) == 0 && kind == Kind::Block => flags |= BFC | LEGEND,
        _ => {}
    }
    (kind, flags)
}

pub(crate) fn classify_display(st: &ComputedStyle, blockify: bool) -> (Kind, u32) {
    let l = &st.layout;
    let display = if blockify { l.display.blockified() } else { l.display };
    let mut f = 0;
    if matches!(l.position, Position::Absolute | Position::Fixed) {
        f |= OOF | BFC;
    } else if l.float != Float::None {
        f |= FLOAT | BFC;
    } else if display.is_inline_level() {
        f |= INLINE_LEVEL;
    }
    let kind = match display {
        Display::Inline | Display::Ruby | Display::RubyText => Kind::Inline,
        Display::Flex | Display::InlineFlex => Kind::Flex,
        Display::WebkitBox | Display::WebkitInlineBox => {
            let vertical = st.misc.box_orient == BoxOrient::Vertical;
            if vertical && st.misc.line_clamp != AutoInteger::Auto {
                f |= CLAMP | BFC;
                Kind::Block
            } else {
                Kind::Flex
            }
        }
        Display::Grid | Display::InlineGrid => Kind::Grid,
        Display::Table | Display::InlineTable => Kind::Table,
        Display::TableRow => Kind::Row,
        Display::TableRowGroup => Kind::RowGroup,
        Display::TableHeaderGroup => {
            f |= HEADER;
            Kind::RowGroup
        }
        Display::TableFooterGroup => {
            f |= FOOTER;
            Kind::RowGroup
        }
        Display::TableColumn => Kind::Col,
        Display::TableColumnGroup => Kind::ColGroup,
        Display::TableCell => {
            f |= CELL | BFC;
            Kind::Block
        }
        Display::TableCaption => {
            f |= CAPTION | BFC;
            Kind::Block
        }
        Display::InlineBlock | Display::FlowRoot => {
            f |= BFC;
            Kind::Block
        }
        _ => Kind::Block,
    };
    if !matches!(kind, Kind::Block | Kind::Inline) {
        f |= BFC;
    }
    if kind == Kind::Block {
        if is_scroller(st) || l.container_type != ContainerType::Normal {
            f |= BFC;
        }
        if st.misc.column_count != AutoInteger::Auto || st.misc.column_width != AutoLength::Auto {
            f |= BFC | MULTICOL;
        }
    }
    if l.position != Position::Static {
        f |= CB_ABS;
    }
    // La contencion de disposicion o de pintura aisla la caja: contexto de formato propio y
    // bloque contenedor de todo lo posicionado.
    let contains = crate::engine::containment(st).any(Contain::LAYOUT | Contain::PAINT);
    if kind != Kind::Inline && (contains || contains_fixed(st)) {
        f |= CB_ABS | CB_FIXED;
    }
    // `align-content` en un bloque le da contexto de formato propio (css-align-3, 5.1.1).
    if kind == Kind::Block && (contains || st.flex.align_content.kind != AlignKind::Normal) {
        f |= BFC;
    }
    (kind, f)
}

/// El texto solo tiene espacios en blanco de documento (espacio, tabulador, saltos de linea).
pub(crate) fn only_white_space(text: &str) -> bool {
    text.bytes().all(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c'))
}
