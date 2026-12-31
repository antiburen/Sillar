//! Guardar como PDF: el usuario ya eligio el destino; el renderer de la pagina manda el archivo en
//! trozos y aqui se escribe, sin mirarlo, en un temporal a su lado marcado como venido de internet,
//! que al acabar pasa a ser el destino.

use crate::host::{HostMsg, PageEvent, Processes};
use sillar_fswrite::Temp;
use sillar_protocol::{DocumentId, PageId, ToBrowser, ToRenderer, limits, print_reply};
use std::io::Write;
use std::path::{Path, PathBuf};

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
    /// Si ya se esta guardando un PDF de la pestana de `page`, suyo o de un marco.
    pub fn printing(&self, page: PageId) -> bool {
        let top = self.top_of(page);
        self.printing.keys().any(|p| self.top_of(*p) == top)
    }

    /// Si se esta guardando alguno.
    pub fn printing_any(&self) -> bool {
        !self.printing.is_empty()
    }

    /// Guarda como PDF el documento de `page` en `target`, que ha elegido el usuario. `false`: no
    /// se puede. Como acaba lo dice [`PageEvent::Printed`].
    pub fn print_to(&mut self, page: PageId, target: PathBuf, backgrounds: bool) -> bool {
        let Some(doc) = self.page_doc(page) else { return false };
        if !self.print_job(page, target) {
            return false;
        }
        let sent = self.send_page(page, ToRenderer::Print { page, doc, backgrounds });
        if !sent {
            self.printing.remove(&page);
        }
        sent
    }

    /// Apunta que el renderer de `page` va a mandar el PDF de `target`.
    fn print_job(&mut self, page: PageId, target: PathBuf) -> bool {
        let Some(host) = self.pages.get(&page).map(|p| p.host) else { return false };
        if self.printing(page) {
            return false;
        }
        let Some(target) = written_as(&target) else { return false };
        let Ok(temp) = Temp::beside(&target, self.cfg.fs.journal.as_deref()) else { return false };
        self.printing.insert(page, Printing { host, target, written: 0, temp: Some(temp), failed: false });
        true
    }

    /// Lo decidido para el `window.print()` del dialogo `dialog` de la pestana `page`: guardarlo en
    /// `target`, o no. Si el script ya no espera, nada. `false`: se queria guardar y no se puede.
    pub fn print_script(&mut self, page: PageId, dialog: u32, backgrounds: bool, target: Option<PathBuf>) -> bool {
        if !self.dialog_waiting(page, dialog) {
            return true;
        }
        let owner = self.dialog_owner(page);
        let cancelled = target.is_none();
        let saving = target.is_some_and(|t| self.print_job(owner, t));
        let answer = match saving {
            true if backgrounds => print_reply::BACKGROUNDS,
            true => print_reply::PLAIN,
            false => print_reply::CANCELLED,
        };
        if cancelled {
            let top = self.top_of(owner);
            if let Some(p) = self.pages.get_mut(&top) {
                p.print_refused = true;
            }
        }
        self.dialog_reply(page, dialog, true, Some(answer.into()));
        cancelled || saving
    }

    /// El usuario hizo algo en la pestana de `page`: lo que cancelo se vuelve a poder preguntar.
    pub fn user_gesture(&mut self, page: PageId) {
        let top = self.top_of(page);
        if let Some(p) = self.pages.get_mut(&top) {
            p.print_refused = false;
        }
    }

    /// Para contestar desde el hilo del dialogo de Windows donde guardar el PDF de `page`; con
    /// `script`, el dialogo de su `window.print()`. Si entretanto cambio de documento, no se guarda.
    pub fn print_reply(&self, page: PageId, script: Option<u32>, backgrounds: bool) -> impl FnOnce(Option<Vec<PathBuf>>, bool) + Send + 'static {
        let (inbox, doc) = (self.inbox.clone(), self.page_doc(page));
        move |paths, failed| {
            let target = if failed { Err(()) } else { Ok(paths.and_then(|p| p.into_iter().next())) };
            // Al script hay que contestarle tambien si se cerro sin elegir.
            if !matches!(target, Ok(None)) || script.is_some() {
                inbox.push(HostMsg::PrintPicked { page, doc, script, backgrounds, target });
            }
        }
    }

    pub(crate) fn print_picked(
        &mut self,
        page: PageId,
        doc: Option<DocumentId>,
        script: Option<u32>,
        backgrounds: bool,
        target: Result<Option<PathBuf>, ()>,
        out: &mut Vec<PageEvent>,
    ) {
        // Sin selector no hay donde, y se dice.
        let (failed, target) = (target.is_err(), target.unwrap_or_default());
        let ok = match (script, target) {
            (Some(dialog), target) => self.print_script(page, dialog, backgrounds, target),
            (None, Some(target)) => self.page_doc(page) == doc && self.print_to(page, target, backgrounds),
            (None, None) => true,
        };
        if !ok || failed {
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
        // Lo de un marco se avisa en su pestana.
        out.push(PageEvent::Printed { page: self.top_of(page), ok });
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

/// `target` con su carpeta ya resuelta (con los enlaces que tenga puestos quien la eligio), que
/// es como la quiere [`Temp`].
fn written_as(target: &Path) -> Option<PathBuf> {
    Some(std::fs::canonicalize(target.parent()?).ok()?.join(target.file_name()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostConfig;
    use crate::host::fonts::FontShare;
    use sillar_protocol::Bytes;
    use std::path::Path;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// Un trabajo como el que apunta `print_to`, del renderer 1.
    fn job(p: &mut Processes, target: &Path) {
        let target = &written_as(target).unwrap();
        let temp = Temp::beside(target, None).unwrap();
        p.printing.insert(7, Printing { host: 1, target: target.into(), written: 0, temp: Some(temp), failed: false });
    }

    fn chunk(data: &[u8]) -> ToBrowser {
        ToBrowser::PrintData { page: 7, data: Bytes(data.to_vec()) }
    }

    #[test]
    fn a_pdf_that_fails_halfway_leaves_nothing_in_the_next_one() {
        let dir = std::env::temp_dir().join(format!("sillar-host-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = Processes::new(HostConfig::default(), Arc::new(FontShare::system()), Arc::new(|| {}));
        let (first, second) = (dir.join("primero.pdf"), dir.join("segundo.pdf"));
        let end = || ToBrowser::PrintEnd { page: 7, ok: true };
        let mut out = Vec::new();
        job(&mut p, &first);
        p.on_print(1, chunk(b"%PDF uno"), &mut out);
        // Como si no cupiera (o fallara el disco).
        p.printing.get_mut(&7).unwrap().written = limits::MAX_PDF;
        p.on_print(1, chunk(b"x"), &mut out);
        // Mientras no acabe de llegar no se puede empezar otro.
        assert!(p.printing(7) && out.is_empty());
        p.on_print(1, chunk(b"resto del primero"), &mut out);
        p.on_print(1, end(), &mut out);
        assert!(matches!(out[..], [PageEvent::Printed { page: 7, ok: false }]));
        out.clear();

        job(&mut p, &second);
        p.on_print(1, chunk(b"%PDF dos %%EOF"), &mut out);
        p.on_print(1, end(), &mut out);
        // Se lleva a su sitio en el hilo de las escrituras; el tope es solo contra cuelgues.
        let give_up = Instant::now() + Duration::from_secs(120);
        while out.is_empty() && Instant::now() < give_up {
            p.wait(Duration::from_millis(10));
            p.poll(&mut out);
        }
        assert!(matches!(out[..], [PageEvent::Printed { page: 7, ok: true }]));
        assert_eq!(std::fs::read(&second).unwrap(), b"%PDF dos %%EOF");
        let left = std::fs::read_dir(&dir).unwrap().count();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(left, 1, "del primero no queda nada");
    }
}
