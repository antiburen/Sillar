//! El selector de `<input type=file>` y de los de script (`showOpenFilePicker` y los demas). Las
//! rutas no salen del proceso navegador.

use super::*;
use sillar_protocol::PageId;
use sillar_sys::window::dialog::{DialogOwner, FileFilter};

/// Los filtros del dialogo para el atributo `accept`: lo admitido y, como en Chrome, todo.
fn filters(accept: &str) -> Vec<FileFilter> {
    let extensions = sillar_host::accepted_extensions(accept);
    let mut out = Vec::new();
    if !extensions.is_empty() {
        let patterns: Vec<String> = extensions.iter().map(|e| format!("*.{e}")).collect();
        out.push(FileFilter { name: s::ACCEPTED_FILES.to_string(), patterns: patterns.join(";") });
    }
    out.push(FileFilter { name: s::ALL_FILES.to_string(), patterns: "*.*".into() });
    out
}

/// Lo que se pide al usuario en el dialogo del sistema.
pub(super) struct Ask {
    pub title: String,
    pub filters: Vec<FileFilter>,
    pub multiple: bool,
    pub folder: bool,
    pub remember: bool,
    /// Es para guardar, con este nombre sugerido.
    pub save: Option<String>,
}

/// La unica llamada al dialogo del sistema (en Linux, el portal) para una pagina, en su propio hilo
/// para no parar las demas pestanas. `false`: no se pudo abrir. `reply` recibe lo elegido y, en
/// Linux, si no hubo dialogo que valga (sin portal, o contesta algo que no son archivos de este
/// equipo), que no es que el usuario lo cerrara. De una pagina no llega nunca la carpeta.
pub(super) fn native_chooser(owner: DialogOwner, ask: Ask, reply: impl FnOnce(Option<Vec<std::path::PathBuf>>, bool) + Send + 'static) -> bool {
    std::thread::Builder::new()
        .name("sillar-dialog".into())
        .spawn(move || {
            use sillar_sys::window::dialog::{choose, choose_save};
            let chosen = match &ask.save {
                Some(name) => choose_save(owner, &ask.title, &ask.filters, name, ask.remember),
                None => choose(owner, &ask.title, &ask.filters, ask.multiple, ask.folder, ask.remember),
            };
            let failed = cfg!(target_os = "linux") && chosen.is_err();
            reply(chosen.ok().filter(|p| !p.is_empty()), failed);
        })
        .is_ok()
}

/// Lo que la interfaz sabe de un selector que pide una pagina.
pub(super) struct Request {
    pub chooser: u32,
    pub multiple: bool,
    pub directory: bool,
    pub accept: String,
    pub origin: String,
    pub embedded: bool,
    pub save: Option<String>,
}

impl App {
    /// La pagina de la pestana `t` pide elegir archivos: solo con su pestana a la vista.
    pub(super) fn file_chooser(&mut self, w: usize, t: usize, page: PageId, r: Request) {
        let win = &self.windows[w];
        let tab = &win.tabs[t];
        let watched = t == win.active && tab.page == Some(page) && matches!(tab.view, View::Web);
        let focused = win.focused || self.s.test;
        if !watched || !focused || tab.question().is_some() || tab.dialog.is_some() || tab.hung || win.win.is_minimized() {
            return self.s.procs.files_chosen(r.chooser, None);
        }
        // En el modo de prueba se contesta con lo que dejo la orden `elegir`; sin nada, cancelar.
        if self.s.test && !self.s.test_desktop {
            let paths = self.s.test_files.pop_front().filter(|p| !p.is_empty());
            return self.s.procs.files_chosen(r.chooser, paths);
        }
        let ask = Ask {
            title: match r.save {
                Some(_) => s::save_title(&r.origin, r.embedded),
                None => s::chooser_title(&r.origin, r.embedded, r.multiple, r.directory),
            },
            filters: filters(&r.accept),
            multiple: r.multiple,
            folder: r.directory,
            remember: !win.incognito,
            save: r.save,
        };
        let owner = DialogOwner::of(&win.win);
        let reply = self.s.procs.file_chooser_reply(r.chooser);
        if !native_chooser(owner, ask, move |paths, _| reply(paths)) {
            self.s.procs.files_chosen(r.chooser, None);
        }
    }
}
