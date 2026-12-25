//! Guardar como PDF: el usuario ya eligio el destino; el renderer de la pagina manda el archivo en
//! trozos y aqui se escribe, sin mirarlo, en un temporal a su lado marcado como venido de internet,
//! que al acabar pasa a ser el destino.

use crate::fs_write::Temp;
use crate::host::{HostMsg, PageEvent, Processes};
use rsm_protocol::{DocumentId, PageId, ToBrowser, ToRenderer, limits};
use std::io::Write;
use std::path::PathBuf;

/// El PDF a medias de una pagina.
pub(crate) struct Printing {
    /// El renderer que tiene que mandarlo.
    host: u32,
    target: PathBuf,
    written: u64,
    /// `None` mientras se lleva a su sitio, ya entero.
    temp: Option<Temp>,
    /// No se pudo escribir: falta que el renderer acabe de mandarlo.
    failed: bool,
}

impl Processes {
    /// Si ya se esta guardando un PDF de la pagina.
    pub fn printing(&self, page: PageId) -> bool {
        self.printing.contains_key(&page)
    }

    /// Si se esta guardando alguno.
    pub fn printing_any(&self) -> bool {
        !self.printing.is_empty()
    }

    /// Guarda como PDF el documento de `page` en `target`, que ha elegido el usuario. `false`: no
    /// se puede. Como acaba lo dice [`PageEvent::Printed`].
    pub fn print_to(&mut self, page: PageId, target: PathBuf, backgrounds: bool) -> bool {
        let (Some(doc), Some(p)) = (self.page_doc(page), self.pages.get(&page)) else { return false };
        let host = p.host;
        if self.printing(page) {
            return false;
        }
        let Ok(temp) = Temp::beside(&target, self.cfg.fs.journal.as_deref()) else { return false };
        self.printing.insert(page, Printing { host, target, written: 0, temp: Some(temp), failed: false });
        let sent = self.send_page(page, ToRenderer::Print { page, doc, backgrounds });
        if !sent {
            self.printing.remove(&page);
        }
        sent
    }

    /// Para contestar desde el hilo del dialogo de Windows donde guardar el PDF de `page`. Si
    /// entretanto cambio de documento, no se guarda y se dice que no se pudo.
    pub fn print_reply(&self, page: PageId, backgrounds: bool) -> impl FnOnce(Option<Vec<PathBuf>>) + Send + 'static {
        let (inbox, doc) = (self.inbox.clone(), self.page_doc(page));
        move |paths| {
            if let Some(target) = paths.and_then(|p| p.into_iter().next()) {
                inbox.push(HostMsg::PrintPicked { page, doc, backgrounds, target });
            }
        }
    }

    pub(crate) fn print_picked(&mut self, page: PageId, doc: Option<DocumentId>, backgrounds: bool, target: PathBuf, out: &mut Vec<PageEvent>) {
        if self.page_doc(page) != doc || !self.print_to(page, target, backgrounds) {
            out.push(PageEvent::Printed { page, ok: false });
        }
    }

    /// Un trozo del PDF o su final. Sin nada pedido a ese renderer no hace nada.
    pub(crate) fn on_print(&mut self, host: u32, m: ToBrowser, out: &mut Vec<PageEvent>) {
        let (page, data, ok) = match m {
            ToBrowser::PrintData { page, data } => (page, Some(data), true),
            ToBrowser::PrintEnd { page, ok } => (page, None, ok),
            _ => return,
        };
        let Some(job) = self.printing.get_mut(&page).filter(|j| j.host == host) else { return };
        if let Some(data) = data {
            job.written += data.0.len() as u64;
            let fits = job.written <= limits::MAX_PDF;
            // Si falla, lo que quede por llegar se descarta hasta su final: no puede acabar en otro PDF.
            if job.temp.as_mut().is_some_and(|t| !fits || !t.file().is_ok_and(|f| f.write_all(&data.0).is_ok())) {
                (job.temp, job.failed) = (None, true);
            }
            return;
        }
        let temp = job.temp.take();
        if temp.is_none() && !job.failed {
            // Ya se esta llevando a su sitio.
            return;
        }
        if ok && temp.is_some() && job.written > 0 {
            // Llevarlo al disco puede tardar: en el hilo de las escrituras.
            let (inbox, target) = (self.inbox.clone(), job.target.clone());
            let put = move |_: &mut _| inbox.push(HostMsg::Printed { page, ok: temp.is_some_and(|t| t.put(&target).is_ok()) });
            if self.fs.writer.run(self.cfg.fs.journal.as_deref(), put) {
                return;
            }
        }
        self.printed(page, false, out);
    }

    /// El PDF de `page` ha acabado.
    pub(crate) fn printed(&mut self, page: PageId, ok: bool, out: &mut Vec<PageEvent>) {
        self.printing.remove(&page);
        out.push(PageEvent::Printed { page, ok });
    }

    /// Lo que ya no va a acabar (la pagina se cerro o paso a otro renderer, o el suyo ya no esta)
    /// se tira, con su temporal, y se dice que no se pudo. Un documento nuevo en el mismo renderer
    /// no cuenta: este contesta antes a lo que se le pidio.
    pub(crate) fn print_tick(&mut self) {
        for (page, job) in &mut self.printing {
            let alive = self.pages.get(page).is_some_and(|p| p.host == job.host) && self.hosts.contains_key(&job.host);
            if !alive && (job.temp.take().is_some() || std::mem::take(&mut job.failed)) {
                self.inbox.push(HostMsg::Printed { page: *page, ok: false });
            }
        }
    }
}
