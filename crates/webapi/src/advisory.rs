//! Lo que un `<input>` ensena bajo el raton cuando ningun `title` dice nada. La norma no lo pide;
//! es lo que hace Chrome: un selector de archivos, los nombres de los elegidos, y los demas, por
//! que no vale lo que tienen (salvo en un formulario `novalidate`).

use crate::Window;
use sillar_dom::NodeId;
use sillar_webapi_core::files::picked;
use sillar_webapi_core::forms::form_owner;

/// Nombres que se ponen como mucho: quien lo ensena recorta mucho antes.
const MAX_NAMES: usize = 64;

impl Window {
    /// Vacio: nada que ensenar (un selector sin nada elegido lo dice quien pregunta).
    pub fn default_tooltip(&mut self, n: NodeId) -> String {
        self.run(move |cx, rt| {
            if cx.doc().attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("file")) {
                let names: Vec<String> =
                    picked(cx, n).map_or_else(Vec::new, |p| p.files.iter().take(MAX_NAMES).filter_map(|f| Some(f.file.as_ref()?.0.clone())).collect());
                return names.join("\n");
            }
            let novalidate = {
                let d = cx.doc();
                form_owner(cx, &d, n).is_some_and(|f| d.attr(f, "novalidate").is_some())
            };
            if novalidate || !sillar_webapi_forms::will_validate(&cx.doc(), n) {
                return String::new();
            }
            sillar_webapi_forms::validation_message(cx, rt, n).unwrap_or_default()
        })
        .unwrap_or_default()
    }
}
