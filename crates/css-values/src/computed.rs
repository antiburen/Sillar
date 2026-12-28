//! Consultas sobre el estilo computado: imagenes que referencia y valores serializados para
//! `getComputedStyle`.

use crate::calc::LengthPercentage;
use crate::color::Color;
use crate::declaration::PropertyId;
use crate::properties::{ComputedStyle, LonghandId, PropertyValue};
use crate::shorthand;
use crate::values::*;

impl ComputedStyle {
    /// Llama a `f` con cada imagen referenciada por URL.
    pub fn image_urls(&self, f: &mut dyn FnMut(&UrlRef)) {
        let mut image = |i: &Image| {
            if let Image::Url(u) = i {
                f(u);
            }
        };
        self.background.background_image.iter().for_each(&mut image);
        self.mask.mask_image.iter().for_each(&mut image);
        image(&self.inherited.list_style_image);
        image(&self.surround.border_image_source);
        if let Content::Items(items) = &self.misc.content {
            for item in items.iter() {
                if let ContentItem::Image(i) = item {
                    image(i);
                }
            }
        }
        for (u, _) in self.inherited.cursor.images.iter() {
            f(u);
        }
    }

    /// El `content` computado: `attr()` se sustituye por lo que de `attr` y los textos seguidos
    /// se unen, como en Chrome. `None` si es `normal` o `none`.
    pub fn content_value(&self, attr: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        let Content::Items(items) = &self.misc.content else { return None };
        let mut out: Vec<ContentItem> = Vec::new();
        for item in items.iter() {
            let item = match item {
                ContentItem::Attr(a, fallback) => ContentItem::Text(attr(a).map_or_else(|| fallback.clone(), Into::into)),
                other => other.clone(),
            };
            match (out.last_mut(), item) {
                (Some(ContentItem::Text(last)), ContentItem::Text(t)) => *last = [&**last, &*t].concat().into(),
                (_, item) => out.push(item),
            }
        }
        Some(Content::Items(out.into()).to_css())
    }

    /// Valor computado serializado de una propiedad, shorthand o propiedad personalizada.
    /// Cadena vacia si el nombre no se reconoce.
    pub fn property_value(&self, name: &str) -> String {
        self.unzoomed().serialize(name, &|v| v)
    }

    /// Como [`Self::property_value`], con `currentcolor` sustituido en las propiedades de
    /// color, que es lo que devuelve `getComputedStyle`. Los tamanos y margenes usados los
    /// conoce el layout, no este crate.
    /// Bit de una propiedad de SVG en `svg_declared`; 0 para las demas.
    pub fn svg_bit(id: LonghandId) -> u64 {
        let n = (id as u32).wrapping_sub(LonghandId::fill as u32);
        if n < 64 && id <= LonghandId::svg_y { 1 << n } else { 0 }
    }

    /// La cascada dio a este elemento la propiedad de SVG `id`.
    pub fn declares(&self, id: LonghandId) -> bool {
        self.svg_declared & Self::svg_bit(id) != 0
    }

    pub fn resolved_value(&self, name: &str) -> String {
        self.resolved_with(name, None)
    }

    /// Como [`Self::resolved_value`], con cada `url()` de las imagenes pasada por `url`:
    /// `getComputedStyle` las da absolutas.
    pub fn resolved_value_with_urls(&self, name: &str, url: &dyn Fn(&UrlRef) -> UrlRef) -> String {
        self.resolved_with(name, Some(url))
    }

    fn resolved_with(&self, name: &str, url: Option<&dyn Fn(&UrlRef) -> UrlRef>) -> String {
        use PropertyValue as V;
        let this = self.unzoomed();
        this.serialize(name, &|v| {
            let c = |c: &Color| Color::Abs(this.resolve_color(c));
            let v = match url {
                Some(url) => map_urls(v, url),
                None => v,
            };
            match &v {
                V::background_color(x) => V::background_color(c(x)),
                // Con el reloj, `auto` se lee como `0s` (css-animations-2 4.1).
                V::animation_duration(x) if this.animation.animation_timeline[..] == [AnimationTimeline::Auto] => {
                    V::animation_duration(x.iter().map(|d| AnimationDuration(Some(d.0.unwrap_or_default()))).collect::<Vec<_>>().into())
                }
                V::border_top_color(x) => V::border_top_color(c(x)),
                V::border_right_color(x) => V::border_right_color(c(x)),
                V::border_bottom_color(x) => V::border_bottom_color(c(x)),
                V::border_left_color(x) => V::border_left_color(c(x)),
                V::outline_color(x) => V::outline_color(c(x)),
                V::column_rule_color(x) => V::column_rule_color(x.map(c)),
                V::row_rule_color(x) => V::row_rule_color(x.map(c)),
                V::text_decoration_color(x) => V::text_decoration_color(c(x)),
                V::webkit_text_fill_color(x) => V::webkit_text_fill_color(c(x)),
                V::webkit_text_stroke_color(x) => V::webkit_text_stroke_color(c(x)),
                V::text_emphasis_color(x) => V::text_emphasis_color(c(x)),
                V::stop_color(x) => V::stop_color(c(x)),
                V::flood_color(x) => V::flood_color(c(x)),
                V::box_shadow(x) => V::box_shadow(x.iter().map(|s| Shadow { color: c(&s.color), ..s.clone() }).collect::<Vec<_>>().into()),
                V::text_shadow(x) => V::text_shadow(x.iter().map(|s| Shadow { color: c(&s.color), ..s.clone() }).collect::<Vec<_>>().into()),
                // Como en Chrome: `auto` es el color del texto, y `normal` entre palabras, `0px`.
                V::caret_color(AutoColor::Auto) => V::caret_color(AutoColor::Color(c(&Color::Current))),
                V::caret_color(AutoColor::Color(x)) => V::caret_color(AutoColor::Color(c(x))),
                V::accent_color(AutoColor::Color(x)) => V::accent_color(AutoColor::Color(c(x))),
                V::filter(x) => V::filter(crate::interpolate::shadow_colors(x, c)),
                V::backdrop_filter(x) => V::backdrop_filter(crate::interpolate::shadow_colors(x, c)),
                V::word_spacing(Spacing::Normal) => V::word_spacing(Spacing::Length(LengthPercentage::Px(0.0))),
                V::fill(x) => V::fill(x.map_color(c)),
                V::stroke(x) => V::stroke(x.map_color(c)),
                // Los numeros sin unidad ya son pixeles, y los trazados pasan a absolutos.
                V::stroke_width(x) => V::stroke_width(x.computed()),
                V::line_height(LineHeight::Number(n)) => V::line_height(LineHeight::Length(n * this.font.font_size.0)),
                V::stroke_dashoffset(x) => V::stroke_dashoffset(x.computed()),
                V::stroke_dasharray(x) => V::stroke_dasharray(x.computed()),
                V::cx(x) => V::cx(x.computed()),
                V::cy(x) => V::cy(x.computed()),
                V::svg_r(v) => V::svg_r(v.computed()),
                V::svg_x(v) => V::svg_x(v.computed()),
                V::svg_y(v) => V::svg_y(v.computed()),
                V::rx(SvgRadius::Length(x)) => V::rx(SvgRadius::Length(x.computed())),
                V::ry(SvgRadius::Length(x)) => V::ry(SvgRadius::Length(x.computed())),
                V::svg_d(v) => V::svg_d(v.absolute()),
                V::offset_rotate(v) => V::offset_rotate(v.computed()),
                V::offset_path(v) => V::offset_path(v.absolute()),
                _ => v,
            }
        })
    }

    fn serialize(&self, name: &str, map: &dyn Fn(PropertyValue) -> PropertyValue) -> String {
        let base = |l: LonghandId| Some(map(self.get(l)).retarget(l.logical().map_or(l, |x| x.0)));
        match PropertyId::parse(name) {
            Some(PropertyId::Longhand(l)) => map(self.get(l)).to_css(),
            Some(PropertyId::Shorthand(s)) => {
                // En `text-decoration`, un color que sigue al del texto se calla.
                let follows = |l| l == LonghandId::text_decoration_color && matches!(self.get(l), PropertyValue::text_decoration_color(Color::Current));
                shorthand::serialize_computed(s, &|l| if follows(l) { Some(self.get(l)) } else { base(l) }).unwrap_or_default()
            }
            Some(PropertyId::Custom(n)) => self.custom.get(&n).map(|v| v.to_string()).unwrap_or_default(),
            None => String::new(),
        }
    }
}

fn map_urls(v: PropertyValue, url: &dyn Fn(&UrlRef) -> UrlRef) -> PropertyValue {
    use PropertyValue as V;
    let image = |i: &Image| match i {
        Image::Url(u) => Image::Url(url(u)),
        other => other.clone(),
    };
    let list = |l: &List<Image>| List::from(l.iter().map(image).collect::<Vec<_>>());
    match v {
        V::background_image(l) => V::background_image(list(&l)),
        V::mask_image(l) => V::mask_image(list(&l)),
        V::list_style_image(i) => V::list_style_image(image(&i)),
        V::shape_outside(ShapeOutside::Image(i)) => V::shape_outside(ShapeOutside::Image(image(&i))),
        V::border_image_source(i) => V::border_image_source(image(&i)),
        V::cursor(mut x) => {
            x.images = x.images.iter().map(|(u, hot)| (url(u), *hot)).collect();
            V::cursor(x)
        }
        v => v,
    }
}

// Cada propiedad de SVG necesita su bit en `svg_declared`.
const _: () = assert!((LonghandId::svg_y as u32 - LonghandId::fill as u32) < 64);
