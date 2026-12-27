//! El documento en hojas de papel: se calcula otra vez, aparte, con `@media print` y al ancho de
//! la hoja, se corta a lo alto y se pinta cada trozo. Lo de pantalla se aparta mientras tanto y
//! vuelve intacto: ni su arbol de cajas, ni sus desplazamientos, ni sus observadores se enteran.

use super::{Env, View, state};
use crate::compose::paper::{PrintError, PrintSetup, PrintedPage, passes, sheet};
use sillar_css::{MediaType, PageBox};
use sillar_dom::Document;
use sillar_layout::{Layout, StyleChange};
use std::time::{Duration, Instant};

/// Hojas de un documento, como mucho.
const MAX_PAGES: usize = 1000;
/// Nodos de un documento que se pagina: la segunda maquetacion ocupa segun cuantos haya.
const MAX_NODES: usize = 200_000;
/// Memoria de las ordenes de pintado de todas las hojas, como mucho.
const MAX_BYTES: usize = 256 << 20;
/// Lo que puede tardar en sacar las hojas, mirado entre pasos.
const MAX_TIME: Duration = Duration::from_secs(60);

impl View {
    /// Las hojas del documento. `stop` se consulta entre pasos: `true` cancela.
    pub(crate) fn print(&mut self, doc: &Document, now: Instant, setup: &PrintSetup, stop: &mut dyn FnMut() -> bool) -> Result<Vec<PrintedPage>, PrintError> {
        // Con lo que un script cambiara sin que la vista lo sepa aun (`beforeprint`).
        self.flush_for_script(doc, now);
        let root = doc.document_element().ok_or(PrintError::Unavailable)?;
        if stop() {
            return Err(PrintError::Cancelled);
        }
        if doc.descendants(root).nth(MAX_NODES).is_some() {
            return Err(PrintError::TooLarge);
        }
        self.install_pending_styles(doc);
        self.sync_shadow(doc);

        let base = sillar_css::Device { economy: !setup.backgrounds, ..self.styles.device().clone() };
        let device = |paper: PageBox| {
            let (width, height) = paper.content();
            let dppx = setup.scale;
            sillar_css::Device { media: MediaType::Print, width, height, dppx, prefers_dark: false, scrollbar_width: 0.0, ..base.clone() }
        };
        let tied = self.hide_document_timelines(doc, now);
        let mut styles = self.styles.fork(device(setup.paper));
        // La primera, las de la izquierda y las demas de la derecha.
        let st = state(&self.ui, &self.shared, doc);
        let papers = [0, 1, 2].map(|n| styles.page_box(doc, &st, n, setup.paper));
        drop(st);
        styles.set_device(device(papers[0]));

        let (width, height) = papers[0].content();
        let mut layout = Layout::new(self.shared.shaper(), self.shared.clone());
        layout.set_viewport(width, height);
        layout.set_scrollbar_width(0.0);
        layout.set_viewport_scrollable(false);
        let env = Env {
            width: (width * setup.scale).round() as u32,
            height: (height * setup.scale).round() as u32,
            scale: setup.scale,
            zoom: 1.0,
            dark: false,
            composited: false,
            subframe: false,
            no_scrollbars: true,
            video_overlay: false,
            gl_overlay: false,
            ..self.env.clone()
        };

        let styles = std::mem::replace(&mut self.styles, styles);
        let layout = std::mem::replace(&mut self.layout, layout);
        let env = std::mem::replace(&mut self.env, env);
        let canvas = std::mem::take(&mut self.canvas);
        let hidden = std::mem::replace(&mut self.svg_hidden, ((u64::MAX, 0), Default::default()));
        // Se imprime como estan las animaciones.
        self.svg_hidden.1.animated.clone_from(&hidden.1.animated);
        let uses = self.svg_uses.take();
        let (popup, bubble) = (self.popup.take(), self.bubble.take());
        let caret = std::mem::replace(&mut self.ui.caret_on, false);
        self.printing = true;

        let out = self.sheets(doc, now, papers, stop);

        self.printing = false;
        self.ui.caret_on = caret;
        (self.popup, self.bubble) = (popup, bubble);
        (self.svg_uses, self.svg_hidden) = (uses, hidden);
        self.canvas = canvas;
        (self.styles, self.layout, self.env) = (styles, layout, env);
        if tied {
            self.show_timelines();
        }
        out
    }

    /// Con lo del papel puesto: calcula, corta y pinta.
    fn sheets(&mut self, doc: &Document, now: Instant, papers: [PageBox; 3], stop: &mut dyn FnMut() -> bool) -> Result<Vec<PrintedPage>, PrintError> {
        let st = state(&self.ui, &self.shared, doc);
        self.styles.restyle(doc, &st);
        crate::svg::page_hidden_styles(doc, &mut self.styles, &st, &mut self.svg_uses, &mut self.svg_hidden.1);
        self.layout.update(doc, &self.styles, StyleChange::Unknown);
        // Las consultas de contenedor, como en pantalla.
        for _ in 0..4 {
            let sizes = self.layout.take_container_changes();
            if sizes.is_empty() {
                break;
            }
            for (n, size) in sizes {
                self.styles.set_container_size(n, Some(size));
            }
            self.styles.restyle(doc, &st);
            self.layout.update(doc, &self.styles, StyleChange::Unknown);
        }
        drop(st);
        self.place_foreign(doc);
        if stop() {
            return Err(PrintError::Cancelled);
        }
        let scale = self.env.scale;
        let paper = |n: usize| if n == 0 { papers[0] } else { papers[2 - n % 2] };
        let slices = self.layout.paginate(MAX_PAGES, |n| paper(n).content().1).ok_or(PrintError::TooLarge)?;
        let passes = passes(self.layout.paint());
        let mut pages = Vec::new();
        let mut bytes = 0usize;
        let began = Instant::now();
        for (n, slice) in slices.into_iter().enumerate() {
            if stop() {
                return Err(PrintError::Cancelled);
            }
            let list = sheet(paper(n), scale, slice, |rec, pass| self.paint_sheet(doc, now, rec, &|i| passes[i] == pass));
            // Las imagenes son las de la pagina, compartidas entre las hojas.
            bytes += list.bytes() - list.images.iter().map(|i| i.bytes()).sum::<usize>();
            if bytes > MAX_BYTES || began.elapsed() > MAX_TIME {
                return Err(PrintError::TooLarge);
            }
            pages.push(PrintedPage { list, paper: paper(n) });
        }
        Ok(pages)
    }
}
