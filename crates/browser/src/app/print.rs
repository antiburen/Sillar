//! «Guardar como PDF», del menu y de Ctrl+P: se pregunta (con los graficos de fondo o sin ellos),
//! se elige donde con el dialogo de Windows y el renderer de la pagina manda el archivo.

use super::App;
use super::files::{Ask, native_chooser};
use super::tab::View;
use crate::dialogs::PageDialog;
use crate::strings as s;
use sillar_protocol::PageId;
use sillar_sys::window::dialog::{DialogOwner, FileFilter};

impl App {
    /// Pregunta sobre la pestana activa de la ventana `w`.
    pub(crate) fn print_ask(&mut self, w: usize) {
        let t = self.windows[w].active;
        let tab = &self.windows[w].tabs[t];
        let Some(page) = tab.page.filter(|_| matches!(tab.view, View::Web) && tab.dialog.is_none() && !tab.hung) else { return };
        if self.s.procs.printing(page) {
            return;
        }
        let doc = self.s.procs.page_doc(page);
        self.show_browser_dialog(w, t, PageDialog::print(page).without_script(doc));
    }

    /// Se acepto: donde guardarlo. `script`: el dialogo de `window.print()`, cuyo script espera.
    pub(crate) fn print_accepted(&mut self, w: usize, page: PageId, backgrounds: bool, script: Option<u32>) {
        let win = &self.windows[w];
        let (t, name) = (win.active, file_name(&win.tab().title()));
        // En el modo de prueba se contesta con lo que dejo la orden `elegir`; sin nada, cancelar. En
        // Linux, sin nada se sigue como fuera de las pruebas, con el portal si lo hay.
        if self.s.test && (!cfg!(target_os = "linux") || !self.s.test_files.is_empty()) {
            let target = self.s.test_files.pop_front().and_then(|p| p.into_iter().next());
            let ok = match script {
                Some(dialog) => self.s.procs.print_script(page, dialog, backgrounds, target),
                None => target.is_none_or(|path| self.s.procs.print_to(page, path, backgrounds)),
            };
            if !ok {
                self.printed(w, t, page, false);
            }
            return;
        }
        let ask = Ask {
            title: s::PRINT_TITLE.to_string(),
            filters: vec![FileFilter { name: s::PDF_FILES.to_string(), patterns: "*.pdf".into() }],
            multiple: false,
            folder: false,
            remember: !win.incognito,
            save: Some(name),
        };
        let owner = DialogOwner::of(&win.win);
        let reply = self.s.procs.print_reply(page, script, backgrounds);
        if !native_chooser(owner, ask, reply) {
            if let Some(dialog) = script {
                self.s.procs.print_script(page, dialog, backgrounds, None);
            }
            self.printed(w, t, page, false);
        }
    }

    /// Como acabo de guardarse.
    pub(crate) fn printed(&mut self, w: usize, t: usize, page: PageId, ok: bool) {
        let tab = &self.windows[w].tabs[t];
        if ok || tab.dialog.is_some() || tab.page != Some(page) {
            return;
        }
        let doc = self.s.procs.page_doc(page);
        let dialog = PageDialog::notice(page, s::PRINT_TITLE.to_string(), s::PRINT_FAILED).without_script(doc);
        self.show_browser_dialog(w, t, dialog);
    }
}

/// El nombre propuesto: el titulo entero (sus barras no son carpetas), limpio como en las descargas.
fn file_name(title: &str) -> String {
    let name = crate::downloads::sanitize(&title.replace(['/', '\\'], "_"));
    if name.to_ascii_lowercase().ends_with(".pdf") { name } else { format!("{name}.pdf") }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_proposed_name_is_the_title_made_safe() {
        assert_eq!(super::file_name("Factura 3/7: junio"), "Factura 3_7_ junio.pdf");
        assert_eq!(super::file_name("informe.PDF"), "informe.PDF");
        assert_eq!(super::file_name("..\\..\\run.exe"), "_.._run.exe.download.pdf");
        assert_eq!(super::file_name(""), "descarga.pdf");
    }
}
