//! El icono de la pagina (HTML, `rel=icon`): cual de los declarados se pide, el que sigue si no
//! vale, y su dibujo.

use super::{Doc, Fetch};
use crate::host::*;
use crate::limits::MAX_SVG_BYTES;
use crate::util::trim;
use crate::view::loads;
use sillar_css::{Device, MediaList, NoState, Origin, ParseOptions, StyleEngine, StyleSheet};
use sillar_dom::{Namespace, NodeId};
use sillar_gfx::DisplayList;
use sillar_svg::pixels::{looks_like_svg, rasterize};
use sillar_text::TextShaper;
use std::rc::Rc;

/// Lado al que se dibuja o reduce.
const SIDE: u32 = 32;
/// Iconos que se prueban cuando los preferidos no valen.
const MAX_TRIES: usize = 8;

#[derive(Default)]
pub(crate) struct Icons {
    /// El `<link>` elegido y la direccion que se pidio.
    pub(super) node: Option<NodeId>,
    asked: String,
    /// Las que no valieron (error de red o formato que no se entiende).
    failed: Vec<String>,
    /// El documento ya disparo `load`: si no declara icono, toca `/favicon.ico`.
    loaded: bool,
}

/// Lo que dicen `type` y `sizes` de un candidato: mayor es mejor; `None` si su tipo no se admite.
fn rank(kind: &str, sizes: &str, path: &str) -> Option<(u8, i64)> {
    let kind = kind.split(';').next().map(trim).unwrap_or("").to_ascii_lowercase();
    let vector = match kind.as_str() {
        "image/svg+xml" => true,
        "" => path.ends_with(".svg") || path.starts_with("image/svg+xml"),
        "image/png" | "image/apng" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" => false,
        "image/x-icon" | "image/vnd.microsoft.icon" | "image/ico" | "image/icon" => false,
        _ => return None,
    };
    if vector {
        return Some((4, 0));
    }
    let (mut any, mut over, mut under) = (false, i64::MAX, 0);
    for word in sizes.split_ascii_whitespace() {
        any |= word.eq_ignore_ascii_case("any");
        let Some((w, h)) = word.split_once(['x', 'X']) else { continue };
        let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>()) else { continue };
        let side = i64::from(w.min(h));
        if side >= i64::from(SIDE) {
            over = over.min(side);
        } else {
            under = under.max(side);
        }
    }
    Some(match () {
        () if any => (3, 0),
        () if over < i64::MAX => (2, -over),
        () if under > 0 => (0, under),
        () => (1, 0),
    })
}

impl Doc {
    /// El mejor de los `<link rel=icon>` del documento (con `media` que se aplique), y entre
    /// iguales el ultimo en orden de arbol. Y si declara alguno, valga o no.
    fn best_icon(&self) -> (Option<(NodeId, String)>, bool) {
        let doc = self.dom.doc();
        let mut declared = false;
        let links = doc.descendants(doc.root()).filter_map(|n| {
            let e = doc.element(n).filter(|e| e.is_html("link"))?;
            if !e.attr("rel")?.split_ascii_whitespace().any(|w| w.eq_ignore_ascii_case("icon")) {
                return None;
            }
            if e.attr("media").is_some_and(|m| !MediaList::parse_str(m).matches(self.view.styles.device())) {
                return None;
            }
            let href = e.attr("href").map(trim).filter(|h| !h.is_empty())?;
            let url = self.base.join(href).ok().filter(|u| loads(u, &self.base))?;
            declared = true;
            let rank = rank(e.attr("type").unwrap_or(""), e.attr("sizes").unwrap_or(""), url.path())?;
            let url = url.as_str().to_string();
            (!self.icons.failed.contains(&url)).then_some((rank, n, url))
        });
        let best = links.max_by_key(|c| c.0).map(|(_, n, url)| (n, url));
        (best, declared)
    }

    /// Pide el icono que toca, si no es el que ya se pidio.
    pub(crate) fn pick_icon(&mut self, host: &mut dyn Host) {
        let (best, declared) = self.best_icon();
        let Some((n, url)) = best else {
            if !declared {
                self.default_icon(host);
            }
            return;
        };
        self.icons.node = Some(n);
        if url == self.icons.asked {
            return;
        }
        self.icons.asked.clone_from(&url);
        let Some(e) = self.dom.doc().element(n) else { return };
        let (cors, policy) = (e.attr("crossorigin").map(str::to_string), e.attr("referrerpolicy").map(str::to_string));
        let req = self.request(&url, Destination::Image, cors.as_deref(), policy.as_deref());
        self.start(host, req, Fetch::Icon(url));
    }

    /// Acabada la carga se pide `/favicon.ico` si no hay icono declarado; antes no, para no
    /// pedirlo cuando un script aun puede declarar uno.
    pub(crate) fn icon_after_load(&mut self, host: &mut dyn Host) {
        self.icons.loaded = true;
        self.pick_icon(host);
    }

    /// Abandona el icono a medio pedir: el documento se va a la cache de ida y vuelta.
    pub(crate) fn drop_icon_fetches(&mut self, host: &mut dyn Host) {
        let icon = |f: &Fetch| matches!(f, Fetch::Icon(_));
        let gone: Vec<RequestId> = self.fetches.iter().filter(|f| icon(f.1)).map(|f| *f.0).collect();
        let waiting = self.queue.len();
        self.queue.retain(|q| !icon(&q.1));
        let dropped = gone.len() + (waiting - self.queue.len());
        for id in gone {
            self.fetches.remove(&id);
            self.buffers.remove(&id);
            host.cancel_fetch(id);
            self.js(move |w| w.resource_claimed(super::perf_key(id)));
        }
        if dropped > 0 {
            self.counts.1 += dropped as u32;
            self.icons.asked.clear();
        }
    }

    /// HTML, `rel=icon`: sin ninguno declarado, el `/favicon.ico` de una pagina HTTP(S). Solo el
    /// documento principal de un integrador que ensena iconos.
    fn default_icon(&mut self, host: &mut dyn Host) {
        self.icons.node = None;
        if !self.icons.loaded || self.view.env.subframe || !matches!(self.url.scheme(), "http" | "https") || !host.default_icon() {
            return;
        }
        let Ok(url) = self.url.join("/favicon.ico") else { return };
        let url = url.as_str().to_string();
        if url == self.icons.asked || self.icons.failed.contains(&url) {
            return;
        }
        self.icons.asked.clone_from(&url);
        let req = self.request(&url, Destination::Favicon, None, None);
        self.start(host, req, Fetch::Icon(url));
    }

    /// Un script toco `n`: si es un `<link>` de icono, o el que lo era, se vuelve a elegir.
    pub(crate) fn icon_link_changed(&mut self, host: &mut dyn Host, n: NodeId, icon: bool) {
        if icon || self.icons.node == Some(n) {
            self.icons.failed.clear();
            self.pick_icon(host);
        }
    }

    /// Un script quito algo del documento: si era el icono elegido, se elige otro.
    pub(crate) fn prune_icon(&mut self, host: &mut dyn Host) {
        if self.icons.node.is_some_and(|n| !self.dom.doc().is_connected(n)) {
            self.icons.node = None;
            self.pick_icon(host);
        }
    }

    /// Llego (o no) la respuesta de `url`. La de una direccion que ya no es la elegida no cuenta.
    pub(crate) fn icon_arrived(&mut self, host: &mut dyn Host, url: String, response: Option<(&str, &[u8])>) {
        if url != self.icons.asked {
            return;
        }
        if response.is_some_and(|(mime, bytes)| self.favicon(host, mime, bytes)) {
            return;
        }
        if self.icons.failed.len() < MAX_TRIES {
            self.icons.failed.push(url);
            self.icons.asked.clear();
            self.pick_icon(host);
        }
    }

    /// Un icono SVG, dibujado con su proporcion en [`SIDE`] px de lado y sin premultiplicar. Sin
    /// medidas ni `viewBox`, en un cuadrado de ese lado.
    fn vector_favicon(&self, bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
        let shaper = self.view.shared.shaper();
        let svg = sillar_svg::load(bytes, &shaper)?;
        let size = svg.size;
        let unsized_ = size.width.is_none() && size.height.is_none() && size.ratio.is_none();
        let (w, h) = if unsized_ { (SIDE as f32, SIDE as f32) } else { size.concrete() };
        // `load` dibuja en claro y, sin medidas, en 300x150: en esos dos casos se dibuja aqui.
        let dark = self.view.styles.device().prefers_dark && bytes.windows(20).any(|w| w == b"prefers-color-scheme");
        let list = if unsized_ || dark { render_as(bytes, &shaper, (w, h), dark)? } else { svg.list };
        let k = SIDE as f32 / w.max(h).max(1e-3);
        let side = |v: f32| (v * k).round().clamp(1.0, SIDE as f32) as u32;
        let img = rasterize(&list, (w, h), (side(w), side(h)))?;
        let mut out = Vec::with_capacity(img.data.len());
        for p in img.data.as_chunks::<4>().0 {
            let a = u32::from(p[3]);
            let un = |c: u8| (u32::from(c) * 255).checked_div(a).unwrap_or(0).min(255) as u8;
            out.extend_from_slice(&[un(p[2]), un(p[1]), un(p[0]), p[3]]);
        }
        Some((img.width, img.height, out))
    }

    /// Falso si no se entiende.
    fn favicon(&mut self, host: &mut dyn Host, mime: &str, bytes: &[u8]) -> bool {
        if mime == "image/svg+xml" || looks_like_svg(bytes) {
            let Some((w, h, rgba)) = self.vector_favicon(bytes) else { return false };
            host.set_favicon(w, h, rgba);
            return true;
        }
        let limits = sillar_image::Limits { max_pixels: 1 << 22, max_bytes: 16 << 20, max_dimension: 2048 };
        let Ok(img) = sillar_image::decode(bytes, &limits) else { return false };
        // Reduccion por puntos a `SIDE` px de lado como mucho y sin premultiplicar.
        let k = (img.width.max(img.height) as f32 / SIDE as f32).max(1.0);
        let (w, h) = (((img.width as f32 / k) as u32).max(1), ((img.height as f32 / k) as u32).max(1));
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = (((x as f32 + 0.5) * k) as u32, ((y as f32 + 0.5) * k) as u32);
                let at = ((sy.min(img.height - 1) * img.width + sx.min(img.width - 1)) * 4) as usize;
                let p = &img.rgba[at..at + 4];
                let a = u32::from(p[3]);
                let un = |c: u8| (u32::from(c) * 255).checked_div(a).unwrap_or(0).min(255) as u8;
                out.extend_from_slice(&[un(p[0]), un(p[1]), un(p[2]), p[3]]);
            }
        }
        host.set_favicon(w, h, out);
        true
    }
}

/// El archivo SVG `bytes` dibujado en `size`, con el esquema de color oscuro si `dark`.
fn render_as(bytes: &[u8], shaper: &TextShaper, size: (f32, f32), dark: bool) -> Option<DisplayList> {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_SVG_BYTES)]);
    let doc = sillar_html::parse_document(&text, sillar_html::ParserOptions { scripting: false, ..Default::default() });
    let root = doc.descendants(doc.root()).find(|n| doc.element(*n).is_some_and(|e| e.namespace == Namespace::Svg && e.name == *"svg"))?;
    let mut styles = StyleEngine::new(Device { scripting: false, prefers_dark: dark, ..Device::default() });
    for n in doc.descendants(root).filter(|n| doc.element(*n).is_some_and(|e| e.name == *"style")) {
        styles.add_sheet(Rc::new(StyleSheet::parse(&doc.text_content(n), ParseOptions::default())), Origin::Author);
    }
    styles.restyle(&doc, &NoState);
    let mut hidden = sillar_svg::Hidden::new();
    sillar_svg::page_hidden_styles(&doc, &mut styles, &NoState, &mut None, &mut hidden);
    Some(sillar_svg::render(&doc, Some((&styles, &hidden)), shaper, root, size, None, &mut Default::default()))
}
