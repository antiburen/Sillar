//! Lo que la interfaz hace por el acceso de las paginas a archivos: la confirmacion antes de dar
//! una carpeta entera, el aviso de lo que no se da y lo del navegador que nunca se abre.

use crate::app::App;
use crate::app::window::Focus;
use crate::dialogs::PageDialog;
use crate::strings as s;
use rsm_host::FsRefusal;
use rsm_protocol::{DialogKind, PageId};

/// Lo del navegador que ninguna pagina puede abrir: su ejecutable y su carpeta, y la del perfil.
pub(crate) fn own_dirs(profile: Option<&std::path::Path>) -> Vec<std::path::PathBuf> {
    let exe = std::env::current_exe().ok();
    let folder = exe.as_deref().and_then(std::path::Path::parent).map(std::path::Path::to_path_buf);
    exe.into_iter().chain(folder).chain(profile.map(std::path::Path::to_path_buf)).collect()
}

impl App {
    /// El dialogo del navegador antes de dar a la pagina una carpeta entera: para subir sus
    /// `count` archivos o, con `view`, para que un script los vea.
    pub(crate) fn folder_confirm(&mut self, w: usize, t: usize, page: PageId, chooser: u32, (count, view): (usize, Option<&str>), origin: &str) {
        let tab = &self.windows[w].tabs[t];
        if tab.dialog.is_some() || tab.page != Some(page) {
            return self.s.procs.folder_confirmed(chooser, false);
        }
        let doc = self.s.procs.page_doc(page);
        let (text, title) = match view {
            Some(name) => (s::view_folder_text(origin, false), s::view_folder_title(name)),
            None => (s::upload_folder_text(origin, false), s::upload_folder_title(count)),
        };
        let dialog = PageDialog::new(page, 0, DialogKind::Confirm, &text, title, "").without_script(doc);
        let dialog = if view.is_some() { dialog.for_view(chooser) } else { dialog.for_folder(chooser) };
        self.show_browser_dialog(w, t, dialog);
    }

    /// Dice por que lo elegido no se da a la pagina.
    pub(crate) fn refused(&mut self, w: usize, t: usize, page: PageId, reason: FsRefusal) {
        let tab = &self.windows[w].tabs[t];
        if tab.dialog.is_some() || tab.page != Some(page) {
            return;
        }
        let text = match reason {
            FsRefusal::Network => s::REFUSED_NETWORK,
            FsRefusal::System => s::REFUSED_SYSTEM,
            FsRefusal::Credentials => s::REFUSED_CREDENTIALS,
            FsRefusal::DriveRoot => s::REFUSED_DRIVE,
            FsRefusal::WholeFolder => s::REFUSED_WHOLE,
            FsRefusal::Device | FsRefusal::NotFound => s::REFUSED_OTHER,
        };
        let doc = self.s.procs.page_doc(page);
        let dialog = PageDialog::notice(page, s::CANNOT_OPEN.to_string(), text).without_script(doc);
        self.show_browser_dialog(w, t, dialog);
    }

    fn show_browser_dialog(&mut self, w: usize, t: usize, dialog: PageDialog) {
        let win = &mut self.windows[w];
        win.tabs[t].dialog = Some(dialog);
        if t == win.active {
            win.blur_omnibox();
            win.focus = Focus::Dialog;
        }
        win.redraw();
    }
}
