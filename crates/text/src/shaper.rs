//! API para layout: itemizacion (bidi, escritura, fuente con fallback por grafema),
//! shaping con cache por palabra y metricas.

use crate::caps::{self, Caps};
use crate::db::{Composite, FaceTweaks, FamilyName, FontDb, FontQuery, is_emoji_presentation};
use crate::font::{Font, Tag};
use crate::glyph::Synthesis;
use crate::shape::{self, ShapeParams, ShapedGlyph};
use crate::unicode::bidi::BidiInfo;
use crate::unicode::segment::grapheme_boundaries;
use crate::unicode::{self, Script};
use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

/// Longitud maxima de texto que se da forma de una vez (el resto se trunca).
pub const MAX_TEXT: usize = 1 << 22;
/// Tamano de letra maximo tras un `size-adjust`.
const MAX_ADJUSTED_SIZE: f32 = 10_000.0;
/// Longitud maxima de una palabra cacheada.
const MAX_CACHED_WORD: usize = 128;

/// Estilo de un tramo de texto.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub families: Vec<FamilyName>,
    /// Tamano en pixeles CSS.
    pub size: f32,
    pub query: FontQuery,
    /// Rasgos OpenType (font-feature-settings, font-variant-*).
    pub features: Vec<(Tag, u32)>,
    /// Ejes de variacion explicitos (font-variation-settings).
    pub variations: Vec<(Tag, f32)>,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    /// Idioma BCP 47.
    pub lang: Option<String>,
    /// `font-size-adjust`: cada fuente se escala hasta que esa medida suya sea esta parte de
    /// `size`.
    pub size_adjust: Option<(FontMetric, f32)>,
    /// `font-variant-caps`, y si se puede simular lo que la fuente no tenga
    /// (`font-synthesis-small-caps`).
    pub caps: Caps,
    pub synthetic_caps: bool,
}

/// La medida de una fuente que iguala `font-size-adjust`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontMetric {
    ExHeight,
    CapHeight,
    ChWidth,
    IcWidth,
    IcHeight,
}

/// Lo que mide `metric` en `font`, en partes de su tamano; `None` si no la tiene.
fn aspect(font: &Font, metric: FontMetric) -> Option<f32> {
    let upem = f32::from(font.metrics().units_per_em.max(1));
    let glyph = |c| Some(font.glyph_index(c)).filter(|&g| g != 0);
    let value = match metric {
        FontMetric::ExHeight => font.metrics().x_height / upem,
        FontMetric::CapHeight => font.metrics().cap_height / upem,
        FontMetric::ChWidth => font.advance(glyph('0')?) / upem,
        FontMetric::IcWidth => font.advance(glyph('\u{6c34}')?) / upem,
        FontMetric::IcHeight => font.vertical_advance(glyph('\u{6c34}')?).map_or(1.0, |a| a / upem),
    };
    (value > 0.0).then_some(value)
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            families: vec![FamilyName::Serif],
            size: 16.0,
            query: FontQuery::default(),
            features: Vec::new(),
            variations: Vec::new(),
            letter_spacing: 0.0,
            word_spacing: 0.0,
            lang: None,
            size_adjust: None,
            caps: Caps::Normal,
            synthetic_caps: true,
        }
    }
}

/// Metricas verticales en pixeles.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VMetrics {
    pub ascent: f32,
    pub descent: f32,
    pub line_gap: f32,
    /// La parte del cuadratin que queda sobre la linea base (`textBaseline = "top"` de un lienzo):
    /// el tamano repartido segun las metricas tipograficas, en pasos de 1/64 como Chrome.
    pub em_ascent: f32,
    pub x_height: f32,
    pub cap_height: f32,
    pub underline_position: f32,
    pub underline_thickness: f32,
    pub strikeout_position: f32,
    pub strikeout_thickness: f32,
}

impl VMetrics {
    pub fn from_font(font: &Font, size: f32) -> VMetrics {
        let m = font.metrics();
        let s = size / m.units_per_em as f32;
        let (above, below) = if m.typo_ascent + m.typo_descent > 0.0 { (m.typo_ascent, m.typo_descent) } else { (m.ascent, m.descent) };
        let em_ascent = if above + below > 0.0 { (size * above / (above + below) * 64.0).round() / 64.0 } else { size * 0.8 };
        VMetrics {
            ascent: m.ascent * s,
            descent: m.descent * s,
            line_gap: m.line_gap * s,
            em_ascent,
            x_height: m.x_height * s,
            cap_height: m.cap_height * s,
            underline_position: -m.underline_position * s,
            underline_thickness: m.underline_thickness * s,
            strikeout_position: m.strikeout_position * s,
            strikeout_thickness: m.strikeout_thickness * s,
        }
    }
    /// Las de una cara de `@font-face` con `ascent-override`, `descent-override` o
    /// `line-gap-override`; `size` es el tamano ya ajustado por su `size-adjust`.
    fn overridden(mut self, tweaks: Option<&FaceTweaks>, size: f32) -> VMetrics {
        if let Some(t) = tweaks {
            self.ascent = t.ascent.map_or(self.ascent, |p| p * size);
            self.descent = t.descent.map_or(self.descent, |p| p * size);
            self.line_gap = t.line_gap.map_or(self.line_gap, |p| p * size);
        }
        self
    }
    /// Altura de linea "normal" (ascent + descent + line_gap redondeados como Chrome).
    pub fn normal_line_height(&self) -> f32 {
        self.ascent.round() + self.descent.round() + self.line_gap.round()
    }
}

/// Tramo con forma: una fuente, una direccion, una escritura.
#[derive(Debug, Clone)]
pub struct ShapedRun {
    pub font: Font,
    pub face: Option<u32>,
    pub synthesis: Synthesis,
    pub size: f32,
    /// Nivel bidi (impar = RTL).
    pub level: u8,
    pub script: Script,
    /// Rango de bytes del texto.
    pub range: Range<usize>,
    /// Glifos en orden visual.
    pub glyphs: Vec<ShapedGlyph>,
    pub width: f32,
    pub metrics: VMetrics,
}

impl ShapedRun {
    pub fn is_rtl(&self) -> bool {
        self.level % 2 == 1
    }
    /// Memoria aproximada.
    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>() + self.glyphs.len() * std::mem::size_of::<ShapedGlyph>()
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct WordKey {
    text: String,
    font: u64,
    size: u32,
    rtl: bool,
    script: u8,
    lang: Option<Tag>,
    features: u64,
}

struct CacheEntry {
    glyphs: Arc<[ShapedGlyph]>,
    used: u64,
}

struct ShapeCache {
    map: HashMap<WordKey, CacheEntry>,
    bytes: usize,
    clock: u64,
    hits: u64,
    misses: u64,
}

/// Motor de texto: base de fuentes + caches.
pub struct TextShaper {
    pub db: Arc<FontDb>,
    cache: Mutex<ShapeCache>,
    budget: usize,
    fonts: Mutex<HashMap<InstanceKey, (Font, Synthesis)>>,
}

/// (cara, estilo, variaciones).
type InstanceKey = (u32, u32, u64);

fn features_hash(f: &[(Tag, u32)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for (t, v) in f {
        h = (h ^ t.as_u32() as u64).wrapping_mul(0x100_0000_01b3);
        h = (h ^ *v as u64).wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Resuelve escrituras Common/Inherited con el contexto (anterior o siguiente).
pub fn script_runs(text: &str) -> Vec<(Range<usize>, Script)> {
    let mut runs: Vec<(Range<usize>, Script)> = Vec::new();
    let mut cur = Script::COMMON;
    let mut start = 0;
    for (i, c) in text.char_indices() {
        let s = unicode::script(c as u32);
        if s.is_neutral() {
            continue;
        }
        if cur.is_neutral() {
            cur = s;
            continue;
        }
        if s != cur && !(is_cjk(s) && is_cjk(cur)) {
            runs.push((start..i, cur));
            start = i;
            cur = s;
        }
    }
    runs.push((start..text.len(), cur));
    // Los neutros iniciales toman la escritura siguiente; el resultado ya lo cumple
    // porque el primer tramo arranca en 0 con la primera escritura fuerte.
    runs.retain(|r| !r.0.is_empty() || text.is_empty());
    runs
}

/// El estilo con el que se forma el texto de una cara: su `size-adjust` cambia el tamano, y sus
/// rasgos van antes que los del elemento, que mandan sobre ellos.
fn face_style<'a>(style: &'a TextStyle, tweaks: Option<&FaceTweaks>, font: &Font) -> Cow<'a, TextStyle> {
    // `font-size-adjust` manda sobre el `size-adjust` de la cara.
    let adjusted = style.size_adjust.and_then(|(m, v)| Some(style.size * v / aspect(font, m)?));
    let face = tweaks.filter(|t| t.size != 1.0 || !t.features.is_empty());
    if adjusted.is_none() && face.is_none() {
        return Cow::Borrowed(style);
    }
    let asked = |tag: Tag| style.features.iter().any(|f| f.0 == tag);
    let own = face.map_or(&[][..], |t| &t.features).iter().copied().filter(|f| !asked(f.0));
    let features = own.chain(style.features.iter().copied()).collect();
    let size = adjusted.unwrap_or_else(|| style.size * face.map_or(1.0, |t| t.size));
    Cow::Owned(TextStyle { size: size.min(MAX_ADJUSTED_SIZE), features, ..style.clone() })
}

/// La primera cara de la primera fuente candidata.
fn first_face(chain: &[Arc<Composite>]) -> Option<u32> {
    chain.first().and_then(|c| c.faces().first().copied())
}

fn is_cjk(s: Script) -> bool {
    s == Script::HAN || s == Script::HIRAGANA || s == Script::KATAKANA
}

impl TextShaper {
    pub fn new(db: Arc<FontDb>, cache_budget_bytes: usize) -> TextShaper {
        TextShaper {
            db,
            cache: Mutex::new(ShapeCache { map: HashMap::new(), bytes: 0, clock: 0, hits: 0, misses: 0 }),
            budget: cache_budget_bytes,
            fonts: Mutex::new(HashMap::new()),
        }
    }

    /// Bytes usados por la cache de shaping.
    pub fn cache_bytes(&self) -> usize {
        self.cache.lock().map(|c| c.bytes).unwrap_or(0)
    }
    /// (aciertos, fallos) de la cache de palabras.
    pub fn cache_stats(&self) -> (u64, u64) {
        self.cache.lock().map(|c| (c.hits, c.misses)).unwrap_or((0, 0))
    }

    /// Lo que cambian los descriptores del `@font-face` de una cara.
    fn tweaks(&self, face: u32) -> Option<&FaceTweaks> {
        self.db.face(face)?.tweaks.as_deref()
    }

    fn instance(&self, face: u32, style: &TextStyle) -> Option<(Font, Synthesis)> {
        let key = (
            face,
            (style.query.weight as u32) << 16
                | u32::from(style.query.bold_synthesis) << 14
                | (style.query.slant_synthesis as u32) << 12
                | (style.query.stretch as u32) << 2
                | style.query.style as u32,
            features_hash(&style.variations.iter().map(|(t, v)| (*t, v.to_bits())).collect::<Vec<_>>()),
        );
        if let Some(f) = self.fonts.lock().ok().and_then(|m| m.get(&key).cloned()) {
            return Some(f);
        }
        let (mut f, s) = self.db.instance(face, &style.query)?;
        let tweaks = self.tweaks(face);
        let own = tweaks.map_or(&[][..], |t| &t.variations);
        if (!style.variations.is_empty() || !own.is_empty()) && f.is_variable() {
            let mut vals: Vec<(Tag, f32)> = f.axes().iter().filter_map(|a| f.axis_value(a.tag).map(|v| (a.tag, v))).collect();
            // Las de la cara quedan por debajo del tamano optico y de las del elemento.
            vals.extend_from_slice(own);
            // Una familia que fija su tamano optico no lo cambia por el de la letra
            // (`font-optical-sizing: auto`), como en Chrome.
            let pinned = self.db.face(face).and_then(|i| i.system.as_ref()?.opsz).is_some();
            // El tamano optico automatico (el primero) sigue al tamano con el que se pinta.
            let scale = tweaks.map_or(1.0, |t| t.size);
            let auto = |i: usize, t: Tag, v: f32| i == 0 && t == Tag(*b"opsz") && v == style.size;
            vals.extend(
                style
                    .variations
                    .iter()
                    .enumerate()
                    .filter(|(_, (t, v))| !(pinned && *t == Tag(*b"opsz") && *v == style.size))
                    .map(|(i, &(t, v))| (t, if auto(i, t, v) { v * scale } else { v })),
            );
            f = f.with_variations(&vals);
        }
        if let Ok(mut m) = self.fonts.lock() {
            if m.len() > 512 {
                m.clear();
            }
            m.insert(key, (f.clone(), s));
        }
        Some((f, s))
    }

    /// Cara principal para un estilo, la que da las medidas: la primera de la lista cuyo
    /// `unicode-range` no excluye el espacio (css-fonts-4 5.2), o la de defecto.
    pub fn primary_face(&self, style: &TextStyle) -> Option<u32> {
        let space = |&id: &u32| self.db.face(id).is_some_and(|f| f.in_range(' '));
        let lang = style.lang.as_deref();
        let found = style.families.iter().find_map(|family| {
            let first_of = |name: &str| self.db.composite(name, self.db.match_family(name, &style.query)?).faces_for(' ').iter().copied().find(space);
            match family {
                FamilyName::Named(n) => first_of(n),
                g => self.db.preferred_generic(g, &style.query).or_else(|| g.windows_families_for(lang).iter().find_map(|n| first_of(n))),
            }
        });
        found.or_else(|| self.default_face(style))
    }

    /// Lo que mide `metric` en la fuente principal, con su `size-adjust`
    /// (`font-size-adjust: from-font`).
    pub fn aspect(&self, style: &TextStyle, metric: FontMetric) -> Option<f32> {
        let id = self.primary_face(style)?;
        let (font, _) = self.instance(id, style)?;
        Some(aspect(&font, metric)? * self.tweaks(id).map_or(1.0, |t| t.size))
    }

    /// El guion de particion, como Chrome: U+2010 si la fuente principal lo tiene y, si no,
    /// U+002D. Asi no se carga la de reserva solo para el (Arial no tiene U+2010).
    pub fn hyphen(&self, style: &TextStyle) -> &'static str {
        let face = self.primary_face(style).and_then(|f| self.db.load(f));
        if face.is_some_and(|f| !f.has_char('\u{2010}')) { "-" } else { "\u{2010}" }
    }

    /// La cara de cuando no esta ninguna de las familias pedidas: la de por defecto del idioma.
    fn default_face(&self, style: &TextStyle) -> Option<u32> {
        let standard = self.db.match_families_for(&[FamilyName::Standard], &style.query, style.lang.as_deref());
        standard.or_else(|| self.db.default_face(&style.query))
    }

    /// Metricas de la fuente principal.
    pub fn metrics(&self, style: &TextStyle) -> VMetrics {
        match self.primary_face(style).and_then(|id| Some((id, self.instance(id, style)?.0))) {
            Some((id, font)) => {
                let tweaks = self.tweaks(id);
                let size = face_style(style, tweaks, &font).size;
                VMetrics::from_font(&font, size).overridden(tweaks, size)
            }
            None => VMetrics { ascent: style.size * 0.8, descent: style.size * 0.2, em_ascent: style.size * 0.8, ..Default::default() },
        }
    }

    /// Fuentes candidatas del estilo (sin fallback).
    fn chain(&self, style: &TextStyle) -> Vec<Arc<Composite>> {
        let mut v: Vec<Arc<Composite>> = Vec::new();
        for f in &style.families {
            let names: Vec<String> = match f {
                FamilyName::Named(n) => vec![n.clone()],
                g => match self.db.preferred_generic(g, &style.query) {
                    Some(id) => {
                        if !v.iter().any(|c| c.faces().contains(&id)) {
                            v.push(Arc::new(Composite::single(id)));
                        }
                        continue;
                    }
                    None => g.windows_families_for(style.lang.as_deref()).iter().map(|s| s.to_string()).collect(),
                },
            };
            for n in names {
                // Una familia de la pagina repartida por `unicode-range` entra con todas sus caras.
                if let Some(id) = self.db.match_family(&n, &style.query)
                    && !v.iter().any(|c| c.faces().contains(&id))
                {
                    v.push(self.db.composite(&n, id));
                }
            }
        }
        if let Some(d) = self.default_face(style)
            && !v.iter().any(|c| c.faces().contains(&d))
        {
            v.push(Arc::new(Composite::single(d)));
        }
        v
    }

    /// Da forma a un parrafo completo calculando bidi. Devuelve los tramos en orden logico.
    pub fn shape_paragraph(&self, text: &str, style: &TextStyle, base_level: Option<u8>) -> (BidiInfo, Vec<ShapedRun>) {
        let text = truncate(text, MAX_TEXT);
        let bidi = BidiInfo::new(text, base_level);
        let mut runs = Vec::new();
        let mut i = 0;
        while i < text.len() {
            let l = bidi.levels[i];
            let mut j = i + 1;
            while j < text.len() && bidi.levels[j] == l {
                j += 1;
            }
            runs.extend(self.shape_range(text, i..j, style, l));
            i = j;
        }
        (bidi, runs)
    }

    /// Da forma a `text[range]` con un nivel bidi fijo. Los clusters son relativos a `text`.
    pub fn shape_range(&self, text: &str, range: Range<usize>, style: &TextStyle, level: u8) -> Vec<ShapedRun> {
        let mut out = Vec::new();
        let Some(seg) = text.get(range.clone()) else { return out };
        if seg.is_empty() {
            return out;
        }
        let chain = self.chain(style);
        // Caras ya abiertas para elegir la de cada grafema: abrirlas cuesta mas que mirar su `cmap`.
        let mut loaded: Vec<(u32, Option<Font>)> = Vec::new();
        let rtl = level % 2 == 1;
        for (sr, script) in script_runs(seg) {
            let abs = range.start + sr.start..range.start + sr.end;
            // Itemizacion por fuente: por grafema, primera cara que cubre todos sus caracteres.
            let sub = &text[abs.clone()];
            let gb = grapheme_boundaries(sub);
            let mut items: Vec<(Range<usize>, Option<u32>)> = Vec::new();
            for w in gb.windows(2) {
                let g = &sub[w[0]..w[1]];
                let face = self.pick_face(g, &chain, style, &mut loaded);
                let r = abs.start + w[0]..abs.start + w[1];
                match items.last_mut() {
                    Some(last) if last.1 == face && last.0.end == r.start => last.0.end = r.end,
                    _ => items.push((r, face)),
                }
            }
            for (r, face) in items {
                let with = |id: u32| Some((id, self.instance(id, style)?));
                let Some((used, (font, synth))) = face.and_then(with).or_else(|| first_face(&chain).and_then(with)) else { continue };
                let tweaks = self.tweaks(used);
                let mut own = face_style(style, tweaks, &font);
                let lang = style.lang.as_deref().and_then(shape::ot_language);
                let plan = style.caps.plan(|tag| shape::has_feature(&font, tag, script, lang), style.synthetic_caps);
                if !plan.features.is_empty() {
                    // Delante, para que `font-feature-settings` mande sobre ellos.
                    own.to_mut().features.splice(0..0, plan.features.iter().copied());
                }
                for (r, small) in caps::segments(text, r, &plan, |c| font.has_char(c)) {
                    let glyphs = if small {
                        self.shape_small_caps(&font, text, r.clone(), &own, rtl, script)
                    } else {
                        self.shape_item(&font, text, r.clone(), &own, rtl, script)
                    };
                    let width = glyphs.iter().map(|g| g.x_advance).sum();
                    out.push(ShapedRun {
                        // Las de la linea son las del texto, no las de la versalita.
                        metrics: VMetrics::from_font(&font, own.size).overridden(tweaks, own.size),
                        font: font.clone(),
                        face,
                        synthesis: synth,
                        size: if small { own.size * caps::SMALL_CAPS_SCALE } else { own.size },
                        level,
                        script,
                        range: r,
                        glyphs,
                        width,
                    });
                }
            }
        }
        out
    }

    /// Primera cara que cubre el grafema `g`. `loaded` guarda las caras ya abiertas.
    fn pick_face(&self, g: &str, chain: &[Arc<Composite>], style: &TextStyle, loaded: &mut Vec<(u32, Option<Font>)>) -> Option<u32> {
        let relevant = || g.chars().filter(|&c| !unicode::is_default_ignorable(c as u32) && !matches!(c as u32, 0xFE0E | 0xFE0F) && !c.is_control());
        let first = relevant().next();
        let wants_emoji = g.contains('\u{FE0F}') || (is_emoji_presentation(first.unwrap_or(' ') as u32) && !g.contains('\u{FE0E}'));
        // Escrito descompuesto, vale tambien la cara que tenga el caracter compuesto (css-fonts-4 5.3).
        let composed = unicode::compose(g);
        let mut covers = |id: u32| -> bool {
            // Fuera de su `unicode-range` una cara no se usa, tenga o no el glifo; y sin mirarlo
            // no hace falta abrirla.
            let face = self.db.face(id);
            let whole = face.is_some_and(|f| f.tweaks.is_none() || relevant().all(|c| f.in_range(c)));
            let joined = composed.as_deref().filter(|s| face.is_some_and(|f| f.tweaks.is_none() || s.chars().all(|c| f.in_range(c))));
            if !whole && joined.is_none() {
                return false;
            }
            let at = match loaded.iter().position(|l| l.0 == id) {
                Some(i) => i,
                None => {
                    loaded.push((id, self.db.load(id)));
                    loaded.len() - 1
                }
            };
            loaded[at].1.as_ref().is_some_and(|f| whole && relevant().all(|c| f.has_char(c)) || joined.is_some_and(|s| s.chars().all(|c| f.has_char(c))))
        };
        if wants_emoji
            && let Some(id) = self.db.emoji_face(&style.query)
            && covers(id)
        {
            return Some(id);
        }
        let key = first.unwrap_or(' ');
        // Una familia repartida por `unicode-range` puede tener el compuesto en otra cara.
        let other = composed.as_deref().and_then(|s| s.chars().next()).filter(|&c| c != key);
        for set in chain {
            for &id in set.faces_for(key).iter().chain(other.iter().flat_map(|&c| set.faces_for(c))) {
                if covers(id) {
                    return Some(id);
                }
            }
        }
        let Some(first) = first else { return first_face(chain) };
        let lang = style.lang.as_deref();
        for c in std::iter::once(first).chain(other) {
            if let Some(id) = self.db.fallback(c, &style.query, lang)
                && covers(id)
            {
                return Some(id);
            }
        }
        // Al menos el caracter base.
        let usable = || chain.iter().flat_map(|c| c.faces_for(first)).copied().find(|&id| self.db.face(id).is_some_and(|f| f.in_range(first)));
        self.db.fallback(first, &style.query, lang).or_else(usable).or_else(|| first_face(chain))
    }

    /// `text[r]` en mayusculas pequenas, con los clusters puestos en el original.
    fn shape_small_caps(&self, font: &Font, text: &str, r: Range<usize>, style: &TextStyle, rtl: bool, script: Script) -> Vec<ShapedGlyph> {
        let (upper, from) = caps::uppercased(&text[r.clone()]);
        let small = TextStyle { size: style.size * caps::SMALL_CAPS_SCALE, letter_spacing: 0.0, word_spacing: 0.0, ..style.clone() };
        let mut glyphs = self.shape_item(font, &upper, 0..upper.len(), &small, rtl, script);
        for g in &mut glyphs {
            g.cluster = (r.start + from.get(g.cluster as usize).copied().unwrap_or(0)) as u32;
        }
        // El espaciado es el del texto, y uno por letra suya.
        apply_spacing(&mut glyphs, text, style);
        glyphs
    }

    /// Da forma a un item (una fuente) usando la cache de palabras.
    fn shape_item(&self, font: &Font, text: &str, r: Range<usize>, style: &TextStyle, rtl: bool, script: Script) -> Vec<ShapedGlyph> {
        let lang = style.lang.as_deref().and_then(shape::ot_language);
        let fh = features_hash(&style.features);
        let s = &text[r.clone()];
        // Palabras: hasta e incluido cada espacio.
        let mut words: Vec<Range<usize>> = Vec::new();
        let mut st = 0;
        for (i, c) in s.char_indices() {
            if c == ' ' || c == '\u{3000}' {
                words.push(st..i + c.len_utf8());
                st = i + c.len_utf8();
            }
        }
        if st < s.len() {
            words.push(st..s.len());
        }
        let mut out: Vec<ShapedGlyph> = Vec::with_capacity(s.len());
        let params = ShapeParams { size: style.size, rtl, script, lang, features: &style.features };
        // De derecha a izquierda, las palabras van en orden inverso.
        for i in 0..words.len() {
            let w = &words[if rtl { words.len() - 1 - i } else { i }];
            let wt = &s[w.clone()];
            let base = (r.start + w.start) as u32;
            if wt.len() <= MAX_CACHED_WORD {
                let key = WordKey { text: wt.to_string(), font: font.key(), size: style.size.to_bits(), rtl, script: script.0, lang, features: fh };
                let hit = {
                    let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
                    c.clock += 1;
                    let clock = c.clock;
                    let r = c.map.get_mut(&key).map(|e| {
                        e.used = clock;
                        e.glyphs.clone()
                    });
                    if r.is_some() {
                        c.hits += 1;
                    } else {
                        c.misses += 1;
                    }
                    r
                };
                let g = match hit {
                    Some(g) => g,
                    None => {
                        let g: Arc<[ShapedGlyph]> = shape::shape(font, wt, 0, &params).into();
                        self.insert(key, g.clone());
                        g
                    }
                };
                out.extend(g.iter().map(|x| ShapedGlyph { cluster: x.cluster + base, ..*x }));
            } else {
                out.extend(shape::shape(font, wt, base, &params));
            }
        }
        apply_spacing(&mut out, text, style);
        out
    }

    fn insert(&self, key: WordKey, g: Arc<[ShapedGlyph]>) {
        let mut c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let sz = key.text.len() + g.len() * std::mem::size_of::<ShapedGlyph>() + 96;
        c.bytes += sz;
        c.clock += 1;
        let clock = c.clock;
        if let Some(old) = c.map.insert(key, CacheEntry { glyphs: g, used: clock }) {
            c.bytes -= old.glyphs.len() * std::mem::size_of::<ShapedGlyph>() + 96;
        }
        if c.bytes > self.budget {
            let target = self.budget * 3 / 4;
            let mut v: Vec<(u64, WordKey)> = c.map.iter().map(|(k, e)| (e.used, k.clone())).collect();
            v.sort_unstable_by_key(|x| x.0);
            for (_, k) in v {
                if c.bytes <= target {
                    break;
                }
                if let Some(e) = c.map.remove(&k) {
                    c.bytes -= k.text.len() + e.glyphs.len() * std::mem::size_of::<ShapedGlyph>() + 96;
                }
            }
        }
    }

    /// Anchura de un texto en una linea (sin saltos).
    pub fn measure(&self, text: &str, style: &TextStyle) -> f32 {
        let (_, runs) = self.shape_paragraph(text, style, None);
        runs.iter().map(|r| r.width).sum()
    }
}

/// Aplica letter-spacing (tras cada grafema) y word-spacing (a los espacios).
fn apply_spacing(glyphs: &mut [ShapedGlyph], text: &str, style: &TextStyle) {
    if style.letter_spacing == 0.0 && style.word_spacing == 0.0 {
        return;
    }
    let n = glyphs.len();
    for i in 0..n {
        let c = glyphs[i].cluster;
        // Ultimo glifo del cluster (en orden visual el cluster puede ir en cualquier sentido).
        let last_of_cluster = i + 1 >= n || glyphs[i + 1].cluster != c;
        if last_of_cluster {
            glyphs[i].x_advance += style.letter_spacing;
            if text.get(c as usize..).is_some_and(|s| s.starts_with(' ') || s.starts_with('\u{A0}')) {
                glyphs[i].x_advance += style.word_spacing;
            }
        }
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut n = max;
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    &s[..n]
}
