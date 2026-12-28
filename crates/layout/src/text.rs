//! Puente con `sillar-text`: estilos de fuente resueltos y metricas como las usa Chrome.

use sillar_css::values::{
    FontAdjustMetric, FontFamily, FontKerning, FontOpticalSizing, FontSizeAdjust, FontStyle as CssFontStyle, FontSynthesisSmallCaps, FontSynthesisStyle,
    FontSynthesisWeight, FontVariantCaps, GenericFamily, Locale, Spacing,
};
use sillar_css::{Font as CssFont, FontMetrics, FontMetricsProvider};
use sillar_text::{Caps, FamilyName, Font, FontMetric, FontQuery, FontStyle, SlantSynthesis, Synthesis, Tag, TextShaper, TextStyle};
use std::collections::HashMap;
use std::rc::Rc;

/// Estilos de fuente que se recuerdan a la vez.
const MAX_FONT_STYLES: usize = 2048;

/// Fuente con la que se dibuja un tramo de glifos.
#[derive(Clone)]
pub struct FontRef {
    pub font: Font,
    /// Cara en la base de fuentes.
    pub face: Option<u32>,
    pub synthesis: Synthesis,
    pub size: f32,
    /// Metricas redondeadas a px.
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
}

/// Estilo de fuente resuelto, con las metricas de su fuente principal redondeadas.
pub(crate) struct FontStyleInfo {
    /// Se conserva para que su direccion no se reutilice mientras la clave exista.
    _key: Rc<CssFont>,
    pub style: TextStyle,
    pub ascent: f32,
    pub descent: f32,
    pub gap: f32,
    pub x_height: f32,
    pub cap_height: f32,
    pub size: f32,
    pub space: f32,
    pub hyphen: f32,
    pub ellipsis: f32,
    line_height: sillar_css::values::LineHeight,
}

impl FontStyleInfo {
    pub fn line_height(&self) -> f32 {
        let h = self.line_height.resolve(self.size, || self.ascent + self.descent + self.gap);
        crate::geom::snap(h).max(0.0)
    }
    pub fn normal_line_height(&self) -> bool {
        matches!(self.line_height, sillar_css::values::LineHeight::Normal)
    }
    /// Ascenso y descenso con el interlineado repartido.
    pub fn strut(&self) -> (f32, f32) {
        leading(self.ascent, self.descent, self.line_height())
    }
}

/// Reparte el interlineado como Chrome: la mitad superior se redondea hacia abajo.
pub(crate) fn leading(asc: f32, desc: f32, line_height: f32) -> (f32, f32) {
    let half = ((line_height - (asc + desc)) / 2.0).floor();
    let a = asc + half;
    (a, line_height - a)
}

pub(crate) struct TextCtx {
    pub shaper: Rc<TextShaper>,
    /// Fuentes usadas por los tramos ya formados; los indices no cambian.
    pub fonts: Vec<FontRef>,
    ids: HashMap<(u64, u32, bool, bool), u32>,
    styles: HashMap<*const CssFont, Rc<FontStyleInfo>>,
}

impl TextCtx {
    pub fn new(shaper: Rc<TextShaper>) -> Self {
        Self { shaper, fonts: Vec::new(), ids: HashMap::new(), styles: HashMap::new() }
    }

    pub fn forget_styles(&mut self) {
        self.styles.clear();
    }

    pub fn font_id(&mut self, r: &sillar_text::ShapedRun) -> u32 {
        let key = (r.font.key(), r.size.to_bits(), r.synthesis.bold, r.synthesis.italic);
        *self.ids.entry(key).or_insert_with(|| {
            self.fonts.push(FontRef {
                font: r.font.clone(),
                face: r.face,
                synthesis: r.synthesis,
                size: r.size,
                ascent: r.metrics.ascent.round(),
                descent: r.metrics.descent.round(),
                line_gap: r.metrics.line_gap.round(),
            });
            (self.fonts.len() - 1) as u32
        })
    }

    pub fn style(&mut self, font: &Rc<CssFont>, lang: Option<&str>) -> Rc<FontStyleInfo> {
        if let Some(s) = self.styles.get(&Rc::as_ptr(font)) {
            return s.clone();
        }
        if self.styles.len() >= MAX_FONT_STYLES {
            self.styles.clear();
        }
        let style = text_style(font, lang);
        let m = self.shaper.metrics(&style);
        let plain = TextStyle { letter_spacing: 0.0, word_spacing: 0.0, ..style.clone() };
        let s = Rc::new(FontStyleInfo {
            _key: font.clone(),
            ascent: m.ascent.round(),
            descent: m.descent.round(),
            gap: m.line_gap.round(),
            x_height: m.x_height,
            cap_height: if m.cap_height > 0.0 { m.cap_height } else { style.size * 0.7 },
            size: style.size,
            space: self.shaper.measure(" ", &plain),
            hyphen: self.shaper.measure(self.shaper.hyphen(&plain), &plain),
            ellipsis: self.shaper.measure("…", &plain),
            line_height: font.line_height,
            style,
        });
        self.styles.insert(Rc::as_ptr(font), s.clone());
        s
    }
}

fn family(f: &FontFamily) -> FamilyName {
    use GenericFamily as G;
    match f {
        FontFamily::Named(n) => FamilyName::Named(n.to_string()),
        FontFamily::Generic(g) => match g {
            G::Standard => FamilyName::Standard,
            G::Serif => FamilyName::Serif,
            G::SansSerif => FamilyName::SansSerif,
            G::Monospace => FamilyName::Monospace,
            other => FamilyName::parse(other.as_str()),
        },
    }
}

/// Lo que un grupo de fuente de CSS pide a la eleccion de cara.
pub fn font_query(f: &CssFont) -> FontQuery {
    FontQuery {
        weight: f.font_weight.0,
        stretch: f.font_stretch.0,
        style: match f.font_style {
            CssFontStyle::Normal => FontStyle::Normal,
            CssFontStyle::Italic => FontStyle::Italic,
            CssFontStyle::Oblique(_) => FontStyle::Oblique,
        },
        bold_synthesis: f.font_synthesis_weight == FontSynthesisWeight::Auto,
        slant_synthesis: match f.font_synthesis_style {
            FontSynthesisStyle::Auto => SlantSynthesis::Auto,
            FontSynthesisStyle::None => SlantSynthesis::None,
            FontSynthesisStyle::ObliqueOnly => SlantSynthesis::ObliqueOnly,
        },
    }
}

/// Estilo de `sillar-text` equivalente a un grupo de fuente de CSS.
pub fn text_style(f: &CssFont, lang: Option<&str>) -> TextStyle {
    let size = f.font_size.0.clamp(0.0, 10_000.0);
    let mut features: Vec<(Tag, u32)> = Vec::new();
    let mut on = |t: &[u8; 4], v: u32| features.push((Tag(*t), v));
    // Los rasgos de `font-variant-caps` los pone el shaper, que sabe si la fuente los tiene.
    let caps = match f.font_variant_caps {
        FontVariantCaps::Normal => Caps::Normal,
        FontVariantCaps::SmallCaps => Caps::Small,
        FontVariantCaps::AllSmallCaps => Caps::AllSmall,
        FontVariantCaps::PetiteCaps => Caps::Petite,
        FontVariantCaps::AllPetiteCaps => Caps::AllPetite,
        FontVariantCaps::Unicase => Caps::Unicase,
        FontVariantCaps::TitlingCaps => Caps::Titling,
    };
    // css-fonts-4 7.2: lo de `font-variant-*`, despues lo que mandan otras propiedades y al final
    // `font-feature-settings`; cada uno puede con lo anterior.
    let variants = f.font_variant_ligatures.features().chain(f.font_variant_numeric.features()).chain(f.font_variant_east_asian.features());
    for (tag, value) in variants {
        on(&tag, value);
    }
    if f.font_kerning == FontKerning::None {
        on(b"kern", 0);
    }
    let letter = f.letter_spacing.resolve(0.0, size);
    if f.letter_spacing != Spacing::Normal && letter != 0.0 {
        // Con espaciado entre letras no hay ligaduras opcionales.
        on(b"liga", 0);
        on(b"clig", 0);
    }
    features.extend(f.font_feature_settings.iter().map(|s| (Tag(s.tag), s.value.max(0.0) as u32)));
    TextStyle {
        families: f.font_family.iter().map(family).collect(),
        size,
        query: font_query(f),
        features,
        // Con `font-optical-sizing: auto` el eje `opsz` sigue al tamano; lo explicito va despues
        // y prevalece.
        variations: (f.font_optical_sizing == FontOpticalSizing::Auto)
            .then_some((Tag(*b"opsz"), size))
            .into_iter()
            .chain(f.font_variation_settings.iter().map(|s| (Tag(s.tag), s.value)))
            .collect(),
        letter_spacing: letter,
        word_spacing: f.word_spacing.resolve(0.0, size),
        size_adjust: match f.font_size_adjust {
            FontSizeAdjust::Number(m, v) => Some((adjust_metric(m), v)),
            // Sin fuentes al computar: como `none`.
            FontSizeAdjust::None | FontSizeAdjust::FromFont(_) => None,
        },
        caps,
        synthetic_caps: f.font_synthesis_small_caps == FontSynthesisSmallCaps::Auto,
        // El del elemento (`lang`) antes que el del documento.
        lang: match &f.webkit_locale {
            Locale::Lang(l) => Some(l.to_string()),
            Locale::Auto => lang.map(str::to_string),
        },
    }
}

fn adjust_metric(m: FontAdjustMetric) -> FontMetric {
    match m {
        FontAdjustMetric::ExHeight => FontMetric::ExHeight,
        FontAdjustMetric::CapHeight => FontMetric::CapHeight,
        FontAdjustMetric::ChWidth => FontMetric::ChWidth,
        FontAdjustMetric::IcWidth => FontMetric::IcWidth,
        FontAdjustMetric::IcHeight => FontMetric::IcHeight,
    }
}

/// Metricas de fuente para resolver `ex`, `ch`, `cap`, `ic` y `lh` en `sillar-css`.
pub struct ShaperMetrics(pub Rc<TextShaper>);

impl FontMetricsProvider for ShaperMetrics {
    fn aspect(&self, font: &CssFont, metric: FontAdjustMetric) -> Option<f32> {
        self.0.aspect(&text_style(font, None), adjust_metric(metric))
    }

    fn metrics(&self, font: &CssFont) -> FontMetrics {
        let mut st = text_style(font, None);
        (st.letter_spacing, st.word_spacing) = (0.0, 0.0);
        let m = self.0.metrics(&st);
        let size = st.size;
        let or = |v: f32, d: f32| if v > 0.0 { v } else { d };
        FontMetrics {
            ex: or(m.x_height, size * 0.5),
            ch: or(self.0.measure("0", &st), size * 0.5),
            cap: or(m.cap_height, size * 0.7),
            ic: or(self.0.measure("水", &st), size),
            normal_line_height: m.normal_line_height(),
        }
    }
}
