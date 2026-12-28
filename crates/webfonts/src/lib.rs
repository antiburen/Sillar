//! Fuentes web (`@font-face`): que caras hacen falta, su descarga, los plazos de
//! `font-display` y la base de fuentes de la pagina con las que ya llegaron.
//!
//! La base del proceso es comun a todas las paginas; la de una pagina con fuentes web lee los
//! archivos del sistema a traves de ella, sin copiarlos.
//!
//! Las caras de una familia con la misma anchura, estilo y pesos forman una fuente repartida por
//! `unicode-range`: cada caracter va a la ultima declarada que lo tenga en su rango y en su
//! archivo (lo hace `sillar-text`).
//!
//! No soportado: los dos valores (horizontal y vertical) de `ascent-override` y compania,
//! `font-named-instance` y `font-language-override`.

#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod index;
pub mod limits;
mod scripts;

pub use index::FaceKeys;
use index::Group;
pub use scripts::ScriptFontSet;

use limits::*;
use sillar_css::values::{ContentItem, Display, FontFamily};
use sillar_css::{
    ComputedStyle, DeclarationBlock, Font as CssFont, FontDisplay, FontFaceRule, FontSource as CssSource, ParseOptions, PropertyValue, PseudoElement,
    StyleEngine, values::Content,
};
use sillar_dom::{Document, NodeId};
use sillar_pool::{self as pool, Waker};
use sillar_text::{FaceInfo, FaceTweaks, Font, FontBytes, FontDb, FontSource, FontStyle};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Los archivos a partir de este numero son de la pagina.
const WEB_FILE: u32 = 1 << 24;
const LONG_BLOCK: Duration = Duration::from_secs(3);
const SHORT_BLOCK: Duration = Duration::from_millis(100);
/// Lo que se espera a las demas antes de adoptar las que acaban de llegar.
const GATHER: Duration = Duration::from_millis(100);

enum State {
    Idle,
    Loading { since: Instant },
    Ready { info: Box<FaceInfo>, data: Option<FontBytes>, key: u64 },
    Failed,
}

struct Face {
    id: usize,
    rule: Rc<FontFaceRule>,
    family: String,
    state: State,
    /// Siguiente origen que probar.
    next: usize,
    buf: Vec<u8>,
    /// La descarga no cupo: no vale.
    overflow: bool,
    /// La descarga termino: falta abrir la fuente o adoptarla.
    arrived: bool,
    /// Cara de un `FontFace` que se carga sin estar en `document.fonts`: no se usa para pintar.
    hidden: bool,
    /// Un script pidio cargarla: entonces su estado dice tambien si una fuente `local()` estaba.
    asked: bool,
    /// Ya se conto a `document.fonts` como terminada.
    reported: bool,
}

impl Face {
    fn done(&self) -> bool {
        matches!(self.state, State::Ready { .. } | State::Failed)
    }

    /// Una cara solo con `local()` que ningun script pidio no dice que fue de ella.
    fn silent(&self) -> bool {
        !self.asked && self.rule.sources.iter().all(|s| matches!(s, CssSource::Local(_)))
    }
}

/// Las caras visibles de una familia; sus grupos se montan la primera vez que un texto la pide.
#[derive(Default)]
struct Family {
    faces: Vec<usize>,
    groups: OnceCell<Vec<Group>>,
}

/// Los grupos que usa cada fuente calculada y, por grupo, los caracteres que se pintan con el.
type GroupsByFont<'a> = HashMap<*const CssFont, Vec<&'a Group>>;
type CharsByGroup<'a> = HashMap<*const Group, (&'a Group, HashSet<u32>)>;

struct PageSource {
    base: Arc<FontDb>,
    /// Alguna cara de cada archivo de la base.
    faces: HashMap<u32, u32>,
    web: Vec<FontBytes>,
}

impl FontSource for PageSource {
    fn file_count(&self) -> u32 {
        WEB_FILE + self.web.len() as u32
    }
    fn read(&self, file: u32, offset: u64, len: usize) -> Option<Vec<u8>> {
        let d = self.load(file)?;
        let a = usize::try_from(offset).ok()?.min(d.len());
        Some(d[a..a.saturating_add(len).min(d.len())].to_vec())
    }
    fn load(&self, file: u32) -> Option<FontBytes> {
        if file >= WEB_FILE {
            return self.web.get((file - WEB_FILE) as usize).cloned();
        }
        Some(self.base.load(*self.faces.get(&file)?)?.data().clone())
    }
}

/// Descarga que hay que iniciar; `face` es el identificador de la cara.
#[doc(hidden)]
pub struct FontRequest {
    pub face: usize,
    pub url: sillar_css::values::UrlRef,
}

type Opened = (usize, Option<Font>);

/// Lo que pide un atajo `font` en `document.fonts`: familias con nombre, peso e inclinacion.
#[doc(hidden)]
pub struct FontQuery {
    families: Vec<String>,
    weight: f32,
    style: FontStyle,
}

impl FontQuery {
    /// `None` si no es un atajo `font` valido; `inherit` y `var()` tampoco lo son aqui.
    pub fn parse(font: &str, opts: &ParseOptions) -> Option<Self> {
        let mut block = DeclarationBlock::default();
        if !block.set_property("font", font, false, opts) {
            return None;
        }
        let (mut families, mut weight, mut style) = (None, 400.0, FontStyle::Normal);
        for d in block.declarations() {
            let sillar_css::Value::Parsed(v) = &d.value else { continue };
            match v {
                PropertyValue::font_family(list) => {
                    let named = list.iter().filter_map(|f| match f {
                        FontFamily::Named(n) => Some(n.trim().to_lowercase()),
                        FontFamily::Generic(_) => None,
                    });
                    families = Some(named.collect());
                }
                PropertyValue::font_weight(w) => weight = w.0,
                PropertyValue::font_style(s) => style = index::style_of(*s),
                _ => {}
            }
        }
        Some(Self { families: families?, weight, style })
    }

    /// La de la fuente de un lienzo, ya interpretada.
    pub fn of(font: &sillar_webapi_host::canvas_api::FontSpec) -> Self {
        let named = font.families.iter().filter_map(|f| match sillar_text::FamilyName::parse(f) {
            sillar_text::FamilyName::Named(n) => Some(n.to_lowercase()),
            _ => None,
        });
        let style = match (font.italic, font.oblique) {
            (true, _) => FontStyle::Italic,
            (_, true) => FontStyle::Oblique,
            _ => FontStyle::Normal,
        };
        Self { families: named.collect(), weight: font.weight, style }
    }
}

#[doc(hidden)]
pub struct WebFonts {
    base: Arc<FontDb>,
    faces: Vec<Face>,
    by_family: HashMap<String, Family>,
    /// La posicion de cada cara por la direccion de su regla y por su identificador.
    by_rule: HashMap<*const FontFaceRule, usize>,
    by_id: HashMap<usize, usize>,
    /// Bytes de las descargas en curso.
    buffered: usize,
    /// Ultimo identificador de cara repartido: una descarga cuya cara ya no existe se ignora.
    next_id: usize,
    bytes: usize,
    tx: Sender<Opened>,
    rx: Receiver<Opened>,
    waker: Waker,
    /// Estilos de fuente ya revisados en la ultima pasada, para no repetir el trabajo.
    stale: bool,
    /// Alguna cara cambio de estado desde que se aviso a los scripts.
    progressed: bool,
    /// Cuando se adoptaron las ultimas que llegaron.
    adopted: Option<Instant>,
    /// Las fuentes se abren en este hilo (un worker), no en la cola comun.
    inline: bool,
}

impl WebFonts {
    pub fn new(base: Arc<FontDb>, waker: Waker) -> Self {
        let (tx, rx) = channel();
        Self {
            base,
            faces: Vec::new(),
            by_family: HashMap::new(),
            by_rule: HashMap::new(),
            by_id: HashMap::new(),
            buffered: 0,
            next_id: 0,
            bytes: 0,
            tx,
            rx,
            waker,
            stale: false,
            progressed: false,
            adopted: None,
            inline: false,
        }
    }

    /// Para un worker: nada espera a quien despertar y cada fuente se abre al llegar.
    fn inline(base: Arc<FontDb>) -> Self {
        Self { inline: true, ..Self::new(base, Arc::new(|| {})) }
    }

    /// Estado de la cara de `rule` como lo da `FontFace.status`. Una cara que solo tiene origenes
    /// `local()` se queda en `unloaded` mientras ningun script pida cargarla (huella digital);
    /// al pedirla dice si la fuente estaba, como en Chrome.
    pub fn status(&self, rule: &Rc<FontFaceRule>) -> &'static str {
        let face = self.position(rule).map(|i| &self.faces[i]);
        match face.filter(|f| !f.silent()).map(|f| &f.state) {
            Some(State::Loading { .. }) => "loading",
            Some(State::Ready { .. }) => "loaded",
            Some(State::Failed) => "error",
            Some(State::Idle) | None => "unloaded",
        }
    }

    /// Empieza a cargar la cara de `rule` aunque ningun texto la pida (`FontFace.load()`). Da la
    /// descarga que haga falta y si una fuente `local()` en uso quedo ya disponible.
    pub fn force(&mut self, rule: &Rc<FontFaceRule>, now: Instant) -> (Option<FontRequest>, bool) {
        let Some(i) = self.position(rule) else { return (None, false) };
        if !std::mem::replace(&mut self.faces[i].asked, true) {
            self.progressed = true;
            (self.waker)();
        }
        if !matches!(self.faces[i].state, State::Idle) {
            return (None, false);
        }
        let r = self.start(i, now);
        let f = &self.faces[i];
        (r, !f.hidden && matches!(f.state, State::Ready { .. }))
    }

    /// Una cara creada desde un `ArrayBuffer`: su fuente ya esta abierta. `false` si no cabe.
    pub fn adopt(&mut self, rule: &Rc<FontFaceRule>, font: Font) -> bool {
        let fits = self.bytes + font.data_bytes() <= FONT_BUDGET;
        let Some(f) = self.faces.iter_mut().find(|f| Rc::ptr_eq(&f.rule, rule)).filter(|_| fits) else { return false };
        self.bytes += font.data_bytes();
        let info = describe(file_info(&font), &f.rule, Some(&font));
        f.state = State::Ready { info: Box::new(info), data: Some(font.data().clone()), key: sillar_text::font::fresh_key() };
        (f.asked, f.reported) = (true, true);
        true
    }

    /// Hay algo que contar a los scripts desde la ultima llamada.
    pub fn take_progressed(&mut self) -> bool {
        std::mem::take(&mut self.progressed)
    }

    /// Alguna cara de `document.fonts` se esta cargando (`FontFaceSet.status`).
    pub fn set_loading(&self) -> bool {
        self.faces.iter().any(|f| !f.hidden && matches!(f.state, State::Loading { .. }))
    }

    /// Las caras de `document.fonts` que terminaron desde la ultima llamada, con si cargaron.
    pub fn finished(&mut self) -> Vec<(Rc<FontFaceRule>, bool)> {
        let new = self.faces.iter_mut().filter(|f| !f.hidden && !f.reported && f.done() && !f.silent());
        new.map(|f| {
            f.reported = true;
            (f.rule.clone(), matches!(f.state, State::Ready { .. }))
        })
        .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// Caras de `document.fonts` que harian falta para pintar `text` con lo que pide `query`: de
    /// cada familia, las del peso y estilo mas cercanos cuyo `unicode-range` toca el texto.
    pub fn matching(&self, query: &FontQuery, text: &str) -> Vec<usize> {
        let mut out = Vec::new();
        let mut chars: Vec<u32> = text.chars().map(u32::from).collect();
        chars.sort_unstable();
        chars.dedup();
        for family in query.families.iter().filter_map(|n| self.by_family.get(n)) {
            let mut found = Vec::new();
            for g in self.best(family, query.style.preference(Default::default()), query.weight) {
                found.extend_from_slice(&g.any);
                g.covered(&chars, |i| found.push(i));
            }
            found.sort_unstable();
            found.dedup();
            out.append(&mut found);
        }
        out
    }

    /// La posicion de la cara de `rule`, o de una igual.
    fn position(&self, rule: &Rc<FontFaceRule>) -> Option<usize> {
        self.by_rule.get(&Rc::as_ptr(rule)).copied().or_else(|| self.faces.iter().position(|f| *f.rule == **rule))
    }

    /// La regla de la cara `i` de [`WebFonts::matching`].
    pub fn rule_at(&self, i: usize) -> Option<Rc<FontFaceRule>> {
        self.faces.get(i).map(|f| f.rule.clone())
    }

    /// `FontFace.status` de la cara `i` de [`WebFonts::matching`].
    pub fn status_at(&self, i: usize) -> &'static str {
        self.faces.get(i).map_or("error", |f| self.status(&f.rule))
    }

    /// Hay caras de `document.fonts` sin pedir.
    pub fn has_idle(&self) -> bool {
        self.faces.iter().any(|f| !f.hidden && matches!(f.state, State::Idle))
    }

    /// Alguna cara sin pedir tiene un origen `local()`, que se carga sin esperar a la red.
    pub fn has_local(&self) -> bool {
        self.faces.iter().any(|f| matches!(f.state, State::Idle) && f.rule.sources.iter().any(|s| matches!(s, CssSource::Local(_))))
    }

    /// Adopta las reglas activas; las que van con `false` solo se descargan (`FontFace.load()` sin
    /// `document.fonts.add`). Las caras que siguen conservan su estado. Devuelve `true` si
    /// desaparecio alguna que se estaba usando o cambio cuales se usan.
    pub fn set_rules(&mut self, rules: Vec<(Rc<FontFaceRule>, bool)>) -> bool {
        // Las que pasan del tope no cuentan: si no, con ellas nada seria nunca igual que antes.
        let same =
            rules.len().min(MAX_WEB_FONTS) == self.faces.len() && rules.iter().zip(&self.faces).all(|(a, b)| Rc::ptr_eq(&a.0, &b.rule) && a.1 != b.hidden);
        if same {
            return false;
        }
        let mut lost = false;
        // Las caras que siguen, esten donde esten, conservan su estado y su descarga.
        let mut old: Vec<Option<Face>> = std::mem::take(&mut self.faces).into_iter().map(Some).collect();
        let at: HashMap<*const FontFaceRule, usize> = old.iter().enumerate().filter_map(|(i, f)| Some((Rc::as_ptr(&f.as_ref()?.rule), i))).collect();
        // Las reglas leidas de nuevo son otras pero iguales: suelen seguir en su sitio y, si no,
        // se buscan entre las de su familia, su primer rango y su peso.
        let key = |r: &FontFaceRule| (r.family.to_string(), r.unicode_range.first().copied(), r.weight.0.to_bits());
        let mut alike: Option<HashMap<_, Vec<usize>>> = None;
        for (n, (rule, shown)) in rules.into_iter().take(MAX_WEB_FONTS).enumerate() {
            let equal = |f: &Option<Face>| f.as_ref().is_some_and(|f| *rule == *f.rule);
            let found =
                at.get(&Rc::as_ptr(&rule)).copied().filter(|&i| old[i].is_some()).or_else(|| Some(n).filter(|&n| old.get(n).is_some_and(equal))).or_else(
                    || {
                        let alike = alike.get_or_insert_with(|| {
                            let mut map: HashMap<_, Vec<usize>> = HashMap::new();
                            old.iter().enumerate().filter_map(|(i, f)| Some((key(&f.as_ref()?.rule), i))).for_each(|(k, i)| map.entry(k).or_default().push(i));
                            map
                        });
                        alike.get(&key(&rule))?.iter().copied().find(|&i| equal(&old[i]))
                    },
                );
            let mut face = found.and_then(|i| old[i].take()).unwrap_or_else(|| {
                self.next_id += 1;
                let family = rule.family.trim().to_lowercase();
                let (state, buf) = (State::Idle, Vec::new());
                Face { id: self.next_id, family, rule, state, next: 0, buf, overflow: false, arrived: false, hidden: !shown, asked: false, reported: false }
            });
            if face.hidden == shown {
                // Una cara ya cargada que empieza o deja de usarse cambia la base de fuentes.
                lost |= matches!(face.state, State::Ready { .. });
                face.hidden = !shown;
                // Lo que entra al conjunto ya terminado no se cuenta como una carga suya.
                face.reported |= shown && face.done();
            }
            self.faces.push(face);
        }
        for f in old.into_iter().flatten() {
            self.buffered = self.buffered.saturating_sub(f.buf.len());
            if let State::Ready { data, .. } = f.state {
                lost = true;
                self.bytes = self.bytes.saturating_sub(data.map_or(0, |d| d.len()));
            }
        }
        self.reindex();
        lost
    }

    fn reindex(&mut self) {
        self.by_family.clear();
        for (i, f) in self.faces.iter().enumerate().filter(|(_, f)| !f.hidden) {
            self.by_family.entry(f.family.clone()).or_default().faces.push(i);
        }
        self.by_rule = self.faces.iter().enumerate().map(|(i, f)| (Rc::as_ptr(&f.rule), i)).collect();
        self.by_id = self.faces.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        self.stale = true;
        self.progressed = true;
    }

    /// La regla de una cara cambio de descriptores (`FontFace`): conserva su fuente y su estado.
    /// `false` si no la tiene.
    pub fn replace(&mut self, old: &Rc<FontFaceRule>, new: &Rc<FontFaceRule>) -> bool {
        let Some(f) = self.faces.iter_mut().find(|f| Rc::ptr_eq(&f.rule, old)) else { return false };
        f.rule = new.clone();
        f.family = new.family.trim().to_lowercase();
        if let State::Ready { info, .. } = &mut f.state {
            // Sin el descriptor vale lo que se leyo del archivo al abrirlo.
            let declared = |name: &str| new.descriptors.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
            let mut fresh = describe((**info).clone(), new, None);
            if !declared("font-weight") {
                fresh.weight = info.weight;
            }
            if !declared("font-stretch") {
                fresh.stretch = info.stretch;
            }
            **info = fresh;
        }
        self.reindex();
        true
    }

    /// Busca que caras necesita el texto que se muestra e inicia sus descargas. Como en Chrome,
    /// el texto que no se pinta (`display: none`, el de `<script>` y `<style>`) no pide fuentes.
    /// `apart`: los estilos de lo que se pinta sin tener caja (el texto SVG de un `<pattern>`, de
    /// una mascara...), que el recorrido del arbol no ve.
    pub fn needed(&mut self, doc: &Document, styles: &StyleEngine, apart: &HashMap<NodeId, Rc<ComputedStyle>>, now: Instant) -> (Vec<FontRequest>, bool) {
        let mut out = Vec::new();
        if !self.faces.iter().any(|f| matches!(f.state, State::Idle)) {
            return (out, false);
        }
        // Los caracteres de cada grupo se juntan en toda la pasada y sus caras se buscan una vez.
        let mut groups = HashMap::new();
        let mut seen = HashMap::new();
        // Por el arbol aplanado, que es lo que se pinta: con sus arboles de sombra y sin los hijos
        // de un anfitrion que no van a ningun slot.
        let mut next = doc.flat_first_child(doc.root());
        while let Some(n) = next {
            let Some(node) = doc.get(n) else { break };
            let mut descend = false;
            if let Some(t) = node.as_text() {
                if let Some(st) = doc.flat_parent(n).and_then(|p| styles.style(p)) {
                    self.want(&st.font, t, &mut groups, &mut seen);
                }
            } else if node.as_element().is_some() {
                let st = styles.style(n);
                // Sin estilo o sin caja, nada de lo de dentro se pinta.
                descend = st.as_ref().is_some_and(|s| s.layout.display != Display::None);
                if descend {
                    for p in [PseudoElement::Before, PseudoElement::After] {
                        let Some(pst) = styles.pseudo_style(n, p) else { continue };
                        if let Content::Items(items) = &pst.misc.content {
                            for i in items.iter() {
                                if let ContentItem::Text(s) = i {
                                    self.want(&pst.font, s, &mut groups, &mut seen);
                                }
                            }
                        }
                    }
                    let control = node.as_element().is_some_and(|e| e.is_html("input") || e.is_html("textarea") || e.is_html("select"));
                    if control && let Some(st) = &st {
                        self.want(&st.font, "a", &mut groups, &mut seen);
                    }
                }
            } else {
                descend = true;
            }
            next = if descend { doc.flat_first_child(n) } else { None };
            // Siguiente en orden sin bajar.
            let mut at = n;
            while next.is_none() {
                if let Some(s) = doc.flat_next_sibling(at) {
                    next = Some(s);
                } else if let Some(p) = doc.flat_parent(at).filter(|p| *p != doc.root()) {
                    at = p;
                } else {
                    break;
                }
            }
        }
        for (&n, st) in apart {
            if st.layout.display == Display::None || !doc.element(n).is_some_and(|e| matches!(&*e.name.as_str(), "text" | "tspan" | "textPath" | "a")) {
                continue;
            }
            for t in doc.children(n).filter_map(|c| doc.get(c)?.as_text()) {
                self.want(&st.font, t, &mut groups, &mut seen);
            }
        }
        let mut ready = false;
        let mut wanted = Vec::new();
        for (g, chars) in seen.into_values() {
            let mut chars: Vec<u32> = chars.into_iter().collect();
            chars.sort_unstable();
            wanted.extend_from_slice(&g.any);
            g.covered(&chars, |i| wanted.push(i));
        }
        wanted.sort_unstable();
        wanted.dedup();
        for i in wanted {
            if matches!(self.faces[i].state, State::Idle) {
                match self.start(i, now) {
                    Some(r) => out.push(r),
                    None => ready |= matches!(self.faces[i].state, State::Ready { .. }),
                }
            }
        }
        (out, ready)
    }

    /// Junta en `seen` los caracteres de `text` para cada grupo que `font` usaria y al que le
    /// quede alguna cara sin pedir.
    fn want<'a>(&'a self, font: &Rc<CssFont>, text: &str, groups: &mut GroupsByFont<'a>, seen: &mut CharsByGroup<'a>) {
        let lists = groups.entry(Rc::as_ptr(font)).or_insert_with(|| {
            let named = font.font_family.iter().filter_map(|f| match f {
                FontFamily::Named(n) => self.by_family.get(&n.trim().to_lowercase()),
                FontFamily::Generic(_) => None,
            });
            let query = sillar_layout::font_query(font);
            let order = query.style.preference(query.slant_synthesis);
            let idle = |g: &&Group| g.faces.iter().any(|&i| matches!(self.faces[i].state, State::Idle));
            named.flat_map(|l| self.best(l, order, query.weight)).filter(idle).collect()
        });
        if lists.is_empty() || text.trim().is_empty() {
            return;
        }
        for &g in lists.iter() {
            let chars = &mut seen.entry(std::ptr::from_ref(g)).or_insert_with(|| (g, HashSet::new())).1;
            // Un espacio entre palabras tambien se pinta con su cara, como en Chrome.
            chars.extend(text.chars().map(|c| if c.is_ascii_whitespace() { 0x20 } else { u32::from(c) }));
            // Lo escrito descompuesto puede pintarse con la cara que tiene el compuesto.
            chars.extend(sillar_text::unicode::compose(text).iter().flat_map(|s| s.chars().map(u32::from)));
        }
    }

    /// Los grupos de una familia con el peso mas cercano al pedido y el primer estilo de `order`.
    fn best<'a>(&'a self, family: &'a Family, order: [FontStyle; 3], weight: f32) -> Vec<&'a Group> {
        let groups = family.groups.get_or_init(|| index::groups(family.faces.iter().map(|&i| (i, &*self.faces[i].rule))));
        let score = |g: &Group| {
            let (a, b) = g.weight;
            let d = if (a..=b).contains(&weight) {
                0.0
            } else {
                let near = weight.clamp(a, b);
                // Los pesos normales buscan antes hacia abajo y los altos hacia arriba.
                let wrong = (weight >= 500.0) != (near > weight);
                (near - weight).abs() + if wrong { 1000.0 } else { 0.0 }
            };
            (order.iter().position(|&s| s == g.style), d)
        };
        let Some(top) = groups.iter().map(score).min_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))) else { return Vec::new() };
        groups.iter().filter(|g| score(g) == top).collect()
    }

    /// Prueba el siguiente origen de una cara. `None` si no hay nada que descargar.
    fn start(&mut self, i: usize, now: Instant) -> Option<FontRequest> {
        self.progressed = true;
        (self.waker)();
        let base = self.base.clone();
        let busy = |f: &&Face| matches!(f.state, State::Loading { .. } | State::Ready { .. });
        let full = !matches!(self.faces[i].state, State::Loading { .. }) && self.faces.iter().filter(busy).count() >= MAX_LOADED_FONTS;
        let f = &mut self.faces[i];
        self.buffered = self.buffered.saturating_sub(f.buf.len());
        f.buf = Vec::new();
        f.overflow = false;
        f.arrived = false;
        if full {
            f.next = f.rule.sources.len();
        }
        while let Some(s) = f.rule.sources.get(f.next) {
            f.next += 1;
            match s {
                CssSource::Local(name) => {
                    if let Some(info) = base.local_face(name).and_then(|id| base.face(id)) {
                        let info = describe(info.clone(), &f.rule, None);
                        f.state = State::Ready { info: Box::new(info), data: None, key: sillar_text::font::fresh_key() };
                        return None;
                    }
                }
                CssSource::Url { url, format } => {
                    let known = format.as_deref().is_none_or(|k| {
                        let k = k.to_ascii_lowercase();
                        k.starts_with("woff") || k.starts_with("truetype") || k.starts_with("opentype") || k == "collection"
                    });
                    if known {
                        let since = match f.state {
                            State::Loading { since } => since,
                            _ => now,
                        };
                        f.state = State::Loading { since };
                        return Some(FontRequest { face: f.id, url: url.clone() });
                    }
                }
            }
        }
        f.state = State::Failed;
        None
    }

    pub fn receive(&mut self, id: usize, data: &[u8]) {
        let Some(f) = self.by_id.get(&id).map(|&i| &mut self.faces[i]) else { return };
        if f.overflow || f.buf.len() + data.len() > MAX_FONT_BYTES || self.buffered + data.len() > FONT_BUDGET {
            f.overflow = true;
            return;
        }
        self.buffered += data.len();
        f.buf.extend_from_slice(data);
    }

    /// Fin de una descarga. Si fallo, devuelve la del siguiente origen.
    pub fn finish(&mut self, id: usize, ok: bool, now: Instant) -> Option<FontRequest> {
        let i = *self.by_id.get(&id)?;
        let f = &mut self.faces[i];
        if !ok || f.overflow || f.buf.is_empty() || f.buf.len() >= MAX_FONT_BYTES {
            return self.start(i, now);
        }
        self.buffered = self.buffered.saturating_sub(f.buf.len());
        f.arrived = true;
        let (buf, tx, waker) = (std::mem::take(&mut f.buf), self.tx.clone(), self.waker.clone());
        let open = move || {
            if tx.send((id, Font::from_bytes(buf, 0).ok())).is_ok() {
                waker();
            }
        };
        if self.inline {
            open()
        } else {
            pool::spawn(open)
        }
        None
    }

    /// Fuentes ya abiertas: descargas que hay que iniciar, si hay que rehacer la base de la
    /// pagina y si alguna cara se descarto (su texto, quiza oculto, pasa a la de reserva).
    pub fn poll(&mut self, now: Instant) -> (Vec<FontRequest>, bool, bool) {
        let (mut retry, mut changed, mut dropped) = (Vec::new(), false, false);
        if self.held(now).is_some() {
            return (retry, changed, dropped);
        }
        while let Ok((id, font)) = self.rx.try_recv() {
            let Some(&i) = self.by_id.get(&id) else { continue };
            let fits = font.as_ref().is_some_and(|f| self.bytes + f.data_bytes() <= FONT_BUDGET);
            let Some(font) = font.filter(|_| fits) else {
                retry.extend(self.start(i, now));
                dropped |= matches!(self.faces[i].state, State::Failed);
                continue;
            };
            let f = &mut self.faces[i];
            let late = match (&f.state, f.rule.display) {
                (State::Loading { since }, FontDisplay::Fallback) => now - *since > LONG_BLOCK + SHORT_BLOCK,
                (State::Loading { since }, FontDisplay::Optional) => now - *since > SHORT_BLOCK,
                _ => false,
            };
            self.progressed = true;
            if late {
                f.state = State::Failed;
                dropped = true;
                continue;
            }
            self.bytes += font.data_bytes();
            let info = describe(file_info(&font), &f.rule, Some(&font));
            f.state = State::Ready { info: Box::new(info), data: Some(font.data().clone()), key: sillar_text::font::fresh_key() };
            changed = true;
        }
        if changed {
            self.adopted = Some(now);
        }
        (retry, changed, dropped)
    }

    /// Hasta cuando esperan las que van llegando, para adoptarlas juntas: cada adopcion rehace el
    /// layout entero, y una familia repartida por `unicode-range` trae decenas de archivos.
    /// Solo mientras quede alguna bajando, y nunca si el plazo de una (`fallback`, `optional`)
    /// decide si se usa. Un worker no tiene reloj que lo despierte.
    fn held(&self, now: Instant) -> Option<Instant> {
        let until = self.adopted? + GATHER;
        if self.inline || now >= until {
            return None;
        }
        let mut coming = false;
        for f in self.faces.iter().filter(|f| matches!(f.state, State::Loading { .. })) {
            if matches!(f.rule.display, FontDisplay::Fallback | FontDisplay::Optional) {
                return None;
            }
            coming |= !f.arrived;
        }
        coming.then_some(until)
    }

    /// Base de fuentes con las del sistema y las que ya llegaron.
    pub fn database(&mut self, budget: usize) -> Arc<FontDb> {
        let mut faces = self.base.faces().to_vec();
        let mut files = HashMap::new();
        for (i, f) in faces.iter().enumerate() {
            files.entry(f.file).or_insert(i as u32);
        }
        let mut web = Vec::new();
        let mut keys = Vec::new();
        // En el orden en que se declararon, que decide cual se mira antes (`FontDb::composite`).
        for f in self.faces.iter().filter(|f| !f.hidden && matches!(f.state, State::Ready { .. })) {
            let State::Ready { info, data, key } = &f.state else { continue };
            let mut info = (**info).clone();
            if let Some(d) = data {
                info.file = WEB_FILE + web.len() as u32;
                web.push(d.clone());
            }
            keys.push((faces.len() as u32, *key));
            faces.push(info);
        }
        let source = PageSource { base: self.base.clone(), faces: files, web };
        let mut db = FontDb::new(faces, Arc::new(source), budget);
        // Cada cara lleva su clave en la fuente que abre: los tramos ya formados con una base
        // anterior (donde la cara tenia otro id) siguen pintando sus propios glifos.
        for (face, key) in keys {
            db.set_face_key(face, key);
        }
        Arc::new(db)
    }

    /// El texto con esta fuente aun no se muestra porque la suya esta en plazo de llegar.
    pub fn hides(&self, font: &CssFont, now: Instant) -> bool {
        if self.faces.is_empty() {
            return false;
        }
        for f in font.font_family.iter() {
            let FontFamily::Named(n) = f else { return false };
            let name = n.trim().to_lowercase();
            let Some(list) = self.by_family.get(&name) else {
                if self.base.match_family(&name, &Default::default()).is_none() {
                    continue;
                }
                return false;
            };
            let query = sillar_layout::font_query(font);
            let order = query.style.preference(query.slant_synthesis);
            for &i in self.best(list, order, query.weight).into_iter().flat_map(|g| &g.faces) {
                match &self.faces[i].state {
                    State::Ready { .. } => return false,
                    State::Loading { since } if now < *since + block(self.faces[i].rule.display) => return true,
                    _ => {}
                }
            }
        }
        false
    }

    /// Proximo final de un plazo de bloqueo o de espera de [`Self::poll`].
    pub fn next_due(&self, now: Instant) -> Option<Instant> {
        let ends = self.faces.iter().filter_map(|f| match f.state {
            State::Loading { since } => Some(since + block(f.rule.display)),
            _ => None,
        });
        ends.filter(|t| *t > now).chain(self.held(now)).min()
    }

    pub fn loading(&self) -> bool {
        self.faces.iter().any(|f| matches!(f.state, State::Loading { .. }))
    }

    /// Hay reglas nuevas que aun no se han contrastado con el texto.
    pub fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale)
    }

    pub fn memory(&self) -> usize {
        self.bytes + self.faces.iter().map(|f| f.buf.capacity()).sum::<usize>()
    }
}

fn block(d: FontDisplay) -> Duration {
    match d {
        FontDisplay::Auto | FontDisplay::Block => LONG_BLOCK,
        FontDisplay::Swap => Duration::ZERO,
        FontDisplay::Fallback | FontDisplay::Optional => SHORT_BLOCK,
    }
}

/// Datos de una cara de pagina que salen del propio archivo.
fn file_info(font: &Font) -> FaceInfo {
    let m = font.style();
    FaceInfo {
        file: 0,
        index: 0,
        family: String::new(),
        families: Vec::new(),
        full_name: String::new(),
        postscript_name: String::new(),
        weight: (m.weight, m.weight),
        stretch: (m.stretch, m.stretch),
        style: FontStyle::Normal,
        monospace: m.monospace,
        color: font.has_color_glyphs(),
        variable: font.is_variable(),
        unicode_ranges: [0; 4],
        system: None,
        tweaks: None,
    }
}

/// Datos de la cara segun los descriptores de la regla, que mandan sobre los del archivo.
fn describe(info: FaceInfo, r: &FontFaceRule, font: Option<&Font>) -> FaceInfo {
    // Sin el descriptor (`auto`), una fuente variable ofrece todo su eje, como en Chrome.
    let range = |name: &str, tag: &[u8; 4], ruled: (f32, f32)| {
        let declared = r.descriptors.iter().any(|(n, v)| n.eq_ignore_ascii_case(name) && !v.trim().eq_ignore_ascii_case("auto"));
        let axis = font.and_then(|f| f.axes().iter().find(|a| a.tag == sillar_text::Tag(*tag)));
        axis.filter(|_| !declared).map_or(ruled, |a| (a.min, a.max))
    };
    FaceInfo {
        family: r.family.to_string(),
        families: vec![r.family.to_string()],
        full_name: String::new(),
        postscript_name: String::new(),
        weight: range("font-weight", b"wght", r.weight),
        stretch: range("font-stretch", b"wdth", r.stretch),
        style: index::style_of(r.style),
        system: None,
        tweaks: tweaks(r),
        ..info
    }
}

/// Los descriptores de la regla que cambian las medidas o la forma de la cara (css-fonts-4 y 5).
fn tweaks(r: &FontFaceRule) -> Option<Arc<FaceTweaks>> {
    let declared = |name: &str| r.descriptors.iter().find(|d| d.0.eq_ignore_ascii_case(name)).map(|d| d.1.trim());
    // `normal` (o nada) no es un porcentaje: vale lo del archivo.
    let share = |name: &str| {
        let value = declared(name)?.strip_suffix('%')?.parse::<f32>().ok()?;
        (value >= 0.0).then(|| (value / 100.0).min(MAX_FACE_FACTOR))
    };
    let settings = |name: &str| {
        let text = declared(name).map_or_else(String::new, |value| format!("{name}: {value}"));
        let block = DeclarationBlock::parse(&text, &ParseOptions::default());
        let list = block.declarations().iter().find_map(|d| match &d.value {
            sillar_css::Value::Parsed(PropertyValue::font_feature_settings(l) | PropertyValue::font_variation_settings(l)) => Some(l.clone()),
            _ => None,
        });
        list.iter().flat_map(|l| l.iter()).take(MAX_FACE_SETTINGS).map(|s| (sillar_text::Tag(s.tag), s.value)).collect::<Vec<_>>()
    };
    // Ordenado y sin solapes, para buscar por mitades.
    let mut unicode_range = r.unicode_range.clone();
    unicode_range.sort_unstable();
    unicode_range.dedup_by(|next, last| {
        let joins = next.0 <= last.1.saturating_add(1);
        if joins {
            last.1 = last.1.max(next.1);
        }
        joins
    });
    let slant = declared("font-style").map(str::to_ascii_lowercase).filter(|v| v.starts_with("oblique"));
    let tweaks = FaceTweaks {
        slant: slant.map(Into::into),
        unicode_range,
        size: share("size-adjust").unwrap_or(1.0),
        ascent: share("ascent-override"),
        descent: share("descent-override"),
        line_gap: share("line-gap-override"),
        features: settings("font-feature-settings").into_iter().map(|(t, v)| (t, v.max(0.0) as u32)).collect(),
        variations: settings("font-variation-settings"),
    };
    (tweaks != FaceTweaks::default()).then(|| Arc::new(tweaks))
}

/// Lo que `FontFace` muestra de una regla: los descriptores como se escribieron (como Chrome) y el
/// rango de caracteres ya normalizado.
#[doc(hidden)]
pub fn entry(rule: &Rc<FontFaceRule>, key: u32, status: &'static str) -> sillar_webapi_host::host::FontFaceEntry {
    let desc = |name: &str, default: &str| {
        rule.descriptors.iter().rev().find(|d| d.0.eq_ignore_ascii_case(name)).map_or(default.to_string(), |d| d.1.trim().to_string())
    };
    sillar_webapi_host::host::FontFaceEntry {
        key: key as usize,
        family: rule.family.trim().to_string(),
        style: desc("font-style", "normal"),
        weight: desc("font-weight", "normal"),
        stretch: desc("font-stretch", "normal"),
        unicode_range: rule.unicode_range_text(),
        display: desc("font-display", "auto"),
        feature_settings: desc("font-feature-settings", "normal"),
        variation_settings: desc("font-variation-settings", "normal"),
        ascent_override: desc("ascent-override", "normal"),
        descent_override: desc("descent-override", "normal"),
        line_gap_override: desc("line-gap-override", "normal"),
        size_adjust: desc("size-adjust", "100%"),
        status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Con mas caras que el tope, volver a dar las mismas no cambia nada: ni se rehace la lista ni
    /// se vuelve a buscar en el documento que caras hacen falta.
    #[test]
    fn the_same_rules_past_the_limit_change_nothing() {
        let css: String = (0..MAX_WEB_FONTS + 10).map(|i| format!("@font-face{{font-family:f{i};src:url(a.woff2)}}")).collect();
        let sheet = sillar_css::StyleSheet::parse(&css, ParseOptions::default());
        let rules: Vec<_> = sheet.rules.iter().filter_map(|r| if let sillar_css::CssRule::FontFace(f) = r { Some((f.clone(), true)) } else { None }).collect();
        assert_eq!(rules.len(), MAX_WEB_FONTS + 10);
        let none = sillar_text::db::DirSource::new(std::path::Path::new("no-fonts"));
        let mut fonts = WebFonts::new(Arc::new(FontDb::new(Vec::new(), Arc::new(none), 1 << 16)), Arc::new(|| {}));
        fonts.set_rules(rules.clone());
        assert!(fonts.take_stale());
        fonts.set_rules(rules);
        assert!(!fonts.take_stale());
    }

    /// Las caras que pasan del tope de cargadas fallan sin pedirse.
    #[test]
    fn faces_past_the_loaded_limit_are_not_fetched() {
        let css: String = (0..MAX_LOADED_FONTS + 10).map(|i| format!("@font-face{{font-family:f{i};src:url(a.woff2)}}")).collect();
        let sheet = sillar_css::StyleSheet::parse(&css, ParseOptions::default());
        let rules: Vec<_> = sheet.rules.iter().filter_map(|r| if let sillar_css::CssRule::FontFace(f) = r { Some(f.clone()) } else { None }).collect();
        let none = sillar_text::db::DirSource::new(std::path::Path::new("no-fonts"));
        let mut fonts = WebFonts::new(Arc::new(FontDb::new(Vec::new(), Arc::new(none), 1 << 16)), Arc::new(|| {}));
        fonts.set_rules(rules.iter().map(|r| (r.clone(), true)).collect());
        let asked = rules.iter().filter(|r| fonts.force(r, Instant::now()).0.is_some()).count();
        assert_eq!(asked, MAX_LOADED_FONTS);
        assert_eq!(fonts.status(&rules[MAX_LOADED_FONTS]), "error");
    }
}
