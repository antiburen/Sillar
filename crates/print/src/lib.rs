//! Generador de PDF 1.7 a partir de las hojas pintadas para imprimir ([`PrintedPage`]).
//!
//! El documento sale por trozos segun llegan las hojas: en memoria solo quedan la hoja que se
//! escribe, las imagenes ya escritas (para no repetirlas) y los glifos usados. No hace E/S, no
//! lee el reloj ni nada del equipo: la misma entrada da los mismos bytes.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

mod content;
mod font;
mod image;
mod jpeg;
mod meta;
mod object;
mod raster;
mod shading;

use content::{Document, Sheet, State};
pub use meta::Date;
use object::{Pdf, num, op};
use sillar_compose::paper::PrintedPage;
use sillar_gfx::render::{RenderOptions, Renderer};
use sillar_gfx::{Color, Image, Rect};
use std::fmt::Write as _;
use std::io::Write;
use std::sync::Arc;

/// Enlaces de una hoja, como mucho.
const MAX_LINKS: usize = 4096;
/// Imagenes de todo lo de debajo en una hoja, como mucho.
const MAX_BELOW: usize = 64;

/// Topes de un documento.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub pages: usize,
    /// Bytes del PDF.
    pub bytes: u64,
    /// Bytes de pixeles de las imagenes, sin comprimir.
    pub image_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { pages: 1000, bytes: 256 << 20, image_bytes: 512 << 20 }
    }
}

/// Lo que se sabe del documento aparte de sus hojas.
#[derive(Debug, Clone)]
pub struct Settings {
    pub title: String,
    pub created: Option<Date>,
    /// Pixeles de las listas por px CSS, como en `PrintSetup`.
    pub scale: f32,
    pub limits: Limits,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { title: String::new(), created: None, scale: 1.0, limits: Limits::default() }
    }
}

/// Un enlace de una hoja: donde esta, en coordenadas de su lista, y adonde lleva.
#[derive(Debug, Clone)]
pub struct Link {
    pub area: Rect,
    pub url: String,
}

#[derive(Debug)]
pub enum Error {
    /// Demasiadas hojas, bytes, imagenes o fuentes.
    TooLarge,
    Cancelled,
    /// No se pudo entregar un trozo.
    Sink(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::TooLarge => f.write_str("el documento pasa de sus topes"),
            Error::Cancelled => f.write_str("cancelado"),
            Error::Sink(e) => write!(f, "no se pudo escribir: {e}"),
        }
    }
}

impl std::error::Error for Error {}

/// Lo que se ha hecho.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub pages: usize,
    pub bytes: u64,
    /// Familias cuyo texto va como trazados porque no dejan incrustarse.
    pub outlined: Vec<String>,
    /// Zonas que han salido como imagen.
    pub rasterized: usize,
    /// Enlaces que no se han puesto: otro esquema, demasiado largos o de sobra.
    pub dropped_links: usize,
}

/// Un PDF que se esta escribiendo en `W`.
pub struct Writer<W: Write> {
    document: Document<W>,
    pages: Vec<u32>,
    max_pages: usize,
    info: Option<String>,
    dropped_links: usize,
}

impl<W: Write> Writer<W> {
    pub fn new(out: W, settings: &Settings) -> Result<Self, Error> {
        let pdf = Pdf::new(out, settings.limits.bytes)?;
        let images = image::Images::new(settings.limits.image_bytes);
        let renderer = Renderer::new(RenderOptions { threads: 1, ..RenderOptions::default() }, 4 << 20, 4 << 20);
        let scale = if settings.scale.is_finite() && settings.scale > 0.0 { settings.scale } else { 1.0 };
        Ok(Writer {
            document: Document::new(pdf, images, renderer, scale),
            pages: Vec::new(),
            max_pages: settings.limits.pages,
            info: meta::info(&settings.title, settings.created),
            dropped_links: 0,
        })
    }

    /// Dice de que JPEG salio `image`: si se puede limpiar de lo que no es imagen, van sus bytes.
    pub fn original(&mut self, image: &Arc<Image>, jpeg: Arc<[u8]>) {
        self.document.images.original(image, jpeg);
    }

    /// Escribe una hoja. `stop` se consulta antes, cada tantas ordenes y en cada zona que sale como
    /// imagen; `true` cancela, y el documento ya no sirve.
    pub fn page(&mut self, page: &PrintedPage, links: &[Link], stop: &mut dyn FnMut() -> bool) -> Result<(), Error> {
        if stop() {
            return Err(Error::Cancelled);
        }
        if self.pages.len() >= self.max_pages {
            return Err(Error::TooLarge);
        }
        let document = &mut self.document;
        let scale = document.scale;
        // De px CSS a puntos.
        let side = |v: f32| v.clamp(1.0, 20_000.0) * 0.75;
        let (width, height) = (side(page.paper.width), side(page.paper.height));
        let k = 0.75 / scale;
        let dictionary = document.pdf.id();
        let mut sheet = Sheet::new(&page.list, dictionary, MAX_BELOW, stop);
        let mut content = String::new();
        op(&mut content, &[k, 0.0, 0.0, -k, 0.0, height], "cm");
        let whole = Rect::new(0.0, 0.0, width / k, height / k);
        let background = page.list.background;
        if background.a > 0 && background != Color::WHITE {
            op(&mut content, &[background.r, background.g, background.b].map(|c| f32::from(c) / 255.0), "rg");
            op(&mut content, &[0.0, 0.0, whole.w, whole.h], "re f");
        }
        document.walk(&mut sheet, 0, page.list.items.len(), State::new(whole), &mut content)?;
        let resources = sheet.resources.dictionary();
        document.pdf.object(dictionary, &resources)?;
        let stream = document.pdf.id();
        document.pdf.stream(stream, "", content.as_bytes())?;

        let mut annotations = String::new();
        let mut placed = 0;
        for link in links {
            let area = link.area.intersect(&whole);
            let Some(url) = meta::link_url(&link.url).filter(|_| placed < MAX_LINKS && !area.is_empty() && area.is_finite()) else {
                self.dropped_links += 1;
                continue;
            };
            placed += 1;
            let id = document.pdf.id();
            let mut body = String::from("<< /Type /Annot /Subtype /Link /Border [0 0 0] /Rect [");
            for v in [area.x * k, height - area.bottom() * k, area.right() * k, height - area.y * k] {
                num(&mut body, v);
                body.push(' ');
            }
            body.push_str("] /A << /Type /Action /S /URI /URI <");
            for b in url.bytes() {
                let _ = write!(body, "{b:02X}");
            }
            body.push_str("> >> >>");
            document.pdf.object(id, &body)?;
            let _ = write!(annotations, "{id} 0 R ");
        }
        let id = document.pdf.id();
        let mut body = String::from("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 ");
        num(&mut body, width);
        body.push(' ');
        num(&mut body, height);
        let _ = write!(body, "] /Group << /S /Transparency /CS /DeviceRGB >> /Resources {dictionary} 0 R /Contents {stream} 0 R");
        if !annotations.is_empty() {
            let _ = write!(body, " /Annots [{annotations}]");
        }
        body.push_str(" >>");
        document.pdf.object(id, &body)?;
        self.pages.push(id);
        Ok(())
    }

    /// Escribe las fuentes, el arbol de hojas y el cierre. `stop` se consulta en cada fuente y en
    /// cada glifo.
    pub fn finish(self, stop: &mut dyn FnMut() -> bool) -> Result<(W, Report), Error> {
        let Writer { mut document, pages, info, dropped_links, .. } = self;
        let Document { pdf, fonts, images, renderer, .. } = &mut document;
        fonts.finish(pdf, images, renderer, stop)?;
        let mut kids = String::new();
        for id in &pages {
            let _ = write!(kids, "{id} 0 R ");
        }
        document.pdf.object(2, &format!("<< /Type /Pages /Count {} /Kids [{kids}] >>", pages.len()))?;
        document.pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")?;
        let info = match info {
            Some(body) => {
                let id = document.pdf.id();
                document.pdf.object(id, &body)?;
                Some(id)
            }
            None => None,
        };
        let outlined = std::mem::take(&mut document.fonts.outlined);
        let rasterized = document.rasterized;
        let (out, bytes) = document.pdf.finish(info)?;
        Ok((out, Report { pages: pages.len(), bytes, outlined, rasterized, dropped_links }))
    }
}
