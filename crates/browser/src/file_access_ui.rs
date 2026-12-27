//! Lo que la interfaz hace por el acceso de las paginas a archivos: la confirmacion antes de dar
//! una carpeta entera, el aviso de lo que no se da y lo del navegador que nunca se abre.

use crate::app::App;
use crate::app::window::Focus;
use crate::dialogs::PageDialog;
use crate::strings as s;
use sillar_host::{FsConfig, FsRefusal};
use sillar_protocol::{DialogKind, PageId};
use std::path::Path;

/// Lo que necesitan los selectores de archivos para scripts: lo del navegador que ninguna pagina
/// puede abrir (su ejecutable y su carpeta, y la del perfil) y donde anotar lo que se escribe.
pub(crate) fn config(profile: Option<&Path>, test_script: Option<&Path>) -> FsConfig {
    let exe = std::env::current_exe().ok();
    let folder = exe.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    FsConfig {
        own_dirs: exe.into_iter().chain(folder).chain(profile.map(Path::to_path_buf)).collect(),
        // El perfil en uso y, tambien con otro, la carpeta de datos del de siempre.
        data_dirs: profile.map(Path::to_path_buf).into_iter().chain(crate::profile::default_dir().and_then(|d| d.parent().map(Path::to_path_buf))).collect(),
        // En las pruebas, la del usuario es una carpeta junto al guion, sin nada suyo.
        user_dir: test_script.and_then(Path::parent).map(|d| d.join("usuario")),
        journal: profile.map(|p| p.join("escrituras")),
        user_folders: sillar_sys::system::user_folders(),
    }
}

impl App {
    /// El dialogo del navegador antes de dar a la pagina una carpeta entera: para subir sus
    /// `count` archivos o, con `view`, para que un script los vea.
    /// Con `edit`, lo que se deja es cambiar `view`.
    pub(crate) fn folder_confirm(&mut self, w: usize, t: usize, page: PageId, chooser: u32, (count, view, edit): (usize, Option<&str>, bool), origin: &str) {
        let tab = &self.windows[w].tabs[t];
        if tab.dialog.is_some() || tab.page != Some(page) {
            return self.s.procs.folder_confirmed(chooser, false);
        }
        let doc = self.s.procs.page_doc(page);
        let (text, title) = match view {
            Some(name) if edit => (s::edit_text(origin, false), s::edit_title(name)),
            Some(name) => (s::view_folder_text(origin, false), s::view_folder_title(name)),
            None => (s::upload_folder_text(origin, false), s::upload_folder_title(count)),
        };
        let dialog = PageDialog::new(page, 0, DialogKind::Confirm, &text, title, "").without_script(doc);
        let dialog = match view {
            Some(_) if edit => dialog.for_edit(chooser),
            Some(_) => dialog.for_view(chooser),
            None => dialog.for_folder(chooser),
        };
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
            FsRefusal::Repository => s::REFUSED_REPOSITORY,
            FsRefusal::FileType => s::REFUSED_TYPE,
            FsRefusal::Device | FsRefusal::NotFound => s::REFUSED_OTHER,
        };
        let doc = self.s.procs.page_doc(page);
        let dialog = PageDialog::notice(page, s::CANNOT_OPEN.to_string(), text).without_script(doc);
        self.show_browser_dialog(w, t, dialog);
    }

    pub(crate) fn show_browser_dialog(&mut self, w: usize, t: usize, dialog: PageDialog) {
        let win = &mut self.windows[w];
        win.tabs[t].dialog = Some(dialog);
        if t == win.active {
            win.blur_omnibox();
            win.focus = Focus::Dialog;
        }
        win.redraw();
    }
}
