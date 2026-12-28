//! Lo que el instalador pone: los valores del registro y la lista propia con la que despues se quita.

use sillar_strings as s;
use std::path::Path;

pub(crate) const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Sillar";
const APP_PATHS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\sillar.exe";
const CLIENT_KEY: &str = r"Software\Clients\StartMenuInternet\Sillar";
const HTML_KEY: &str = r"Software\Classes\SillarHTML";
const PDF_KEY: &str = r"Software\Classes\SillarPDF";
const URL_KEY: &str = r"Software\Classes\SillarURL";
/// Las claves que son solo nuestras: se borran con lo que se escribio dentro.
const OWN_KEYS: [&str; 6] = [HTML_KEY, PDF_KEY, URL_KEY, CLIENT_KEY, APP_PATHS_KEY, UNINSTALL_KEY];

/// Los tipos de archivo para los que se ofrece, con su clase.
const EXTENSIONS: [(&str, &str); 4] = [(".htm", "SillarHTML"), (".html", "SillarHTML"), (".xhtml", "SillarHTML"), (".pdf", "SillarPDF")];
const SCHEMES: [&str; 2] = ["http", "https"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Data {
    Text(String),
    Number(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Value {
    pub key: String,
    /// Vacio: el valor por omision.
    pub name: String,
    pub data: Data,
}

impl Value {
    /// La clave tambien es de otros: solo se quita el valor.
    pub fn shared(&self) -> bool {
        !OWN_KEYS.iter().any(|k| self.key == *k || self.key.strip_prefix(k).is_some_and(|r| r.starts_with('\\')))
    }
}

/// Todo el registro, con el programa en `exe`.
pub(crate) fn registration(exe: &Path, version: &str, size_kb: u32) -> Vec<Value> {
    let exe = exe.display().to_string();
    let folder = Path::new(&exe).parent().map_or(String::new(), |p| p.display().to_string());
    let icon = format!("{exe},0");
    let open = format!("\"{exe}\" --single-argument \"%1\"");
    let mut out = Vec::new();
    let mut put = |key: &str, name: &str, value: &str| out.push(Value { key: key.into(), name: name.into(), data: Data::Text(value.into()) });
    for (class, title) in [(HTML_KEY, s::SETUP_HTML_DOC), (PDF_KEY, s::SETUP_PDF_DOC), (URL_KEY, s::SETUP_URL_DOC)] {
        put(class, "", title);
        if class == URL_KEY {
            put(class, "URL Protocol", "");
        }
        put(&format!(r"{class}\DefaultIcon"), "", &icon);
        put(&format!(r"{class}\shell\open\command"), "", &open);
        let app = format!(r"{class}\Application");
        put(&app, "ApplicationName", s::APP_NAME);
        put(&app, "ApplicationIcon", &icon);
        put(&app, "ApplicationDescription", s::SETUP_APP_NOTE);
    }
    put(CLIENT_KEY, "", s::APP_NAME);
    put(&format!(r"{CLIENT_KEY}\DefaultIcon"), "", &icon);
    put(&format!(r"{CLIENT_KEY}\shell\open\command"), "", &format!("\"{exe}\""));
    let capabilities = format!(r"{CLIENT_KEY}\Capabilities");
    put(&capabilities, "ApplicationName", s::APP_NAME);
    put(&capabilities, "ApplicationIcon", &icon);
    put(&capabilities, "ApplicationDescription", s::SETUP_APP_NOTE);
    put(&format!(r"{capabilities}\StartMenu"), "StartMenuInternet", s::APP_NAME);
    for (extension, class) in EXTENSIONS {
        put(&format!(r"{capabilities}\FileAssociations"), extension, class);
        put(&format!(r"Software\Classes\{extension}\OpenWithProgids"), class, "");
    }
    for scheme in SCHEMES {
        put(&format!(r"{capabilities}\URLAssociations"), scheme, "SillarURL");
    }
    put(r"Software\RegisteredApplications", s::APP_NAME, &capabilities);
    put(APP_PATHS_KEY, "", &exe);
    put(APP_PATHS_KEY, "Path", &folder);
    put(UNINSTALL_KEY, "DisplayName", s::APP_NAME);
    put(UNINSTALL_KEY, "DisplayVersion", version);
    put(UNINSTALL_KEY, "Publisher", s::APP_NAME);
    put(UNINSTALL_KEY, "DisplayIcon", &icon);
    put(UNINSTALL_KEY, "InstallLocation", &folder);
    put(UNINSTALL_KEY, "UninstallString", &format!("\"{exe}\" --uninstall"));
    put(UNINSTALL_KEY, "QuietUninstallString", &format!("\"{exe}\" --uninstall --silent"));
    put(UNINSTALL_KEY, "URLInfoAbout", "https://github.com/sillar-dev/Sillar");
    for (name, n) in [("EstimatedSize", size_kb), ("NoModify", 1), ("NoRepair", 1)] {
        out.push(Value { key: UNINSTALL_KEY.into(), name: name.into(), data: Data::Number(n) });
    }
    out
}

/// Las claves propias que hay que borrar para quitar `values`, las de dentro antes que las de fuera y
/// la de «Aplicaciones instaladas» al final, para que se pueda reintentar.
pub(crate) fn keys_to_delete(values: &[Value]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for v in values.iter().filter(|v| !v.shared()) {
        let mut key = v.key.as_str();
        while !keys.iter().any(|k| k == key) {
            keys.push(key.to_string());
            if OWN_KEYS.contains(&key) {
                break;
            }
            key = &key[..key.rfind('\\').unwrap_or(0)];
        }
    }
    keys.sort_by_key(|k| (k.starts_with(UNINSTALL_KEY), usize::MAX - k.len()));
    keys
}

/// La lista propia: lo que puso la instalacion.
pub(crate) const LIST_NAME: &str = "install.list";
const LIST_HEADER: &str = "sillar-install 1";
/// Bytes como mucho que se leen de la lista.
pub(crate) const MAX_LIST: u64 = 64 * 1024;

/// Los archivos que puede haber puesto el instalador en su carpeta.
pub(crate) const FILES: [&str; 8] =
    [crate::EXE_NAME, "LICENSE", "THIRD-PARTY-NOTICES.txt", crate::NEW_NAME, crate::PREVIOUS_NAME, crate::STATE_NAME, crate::LOCK_NAME, crate::START_NAME];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct List {
    pub files: Vec<String>,
    pub start_menu: bool,
    pub desktop: bool,
    /// (clave, nombre) de cada valor escrito.
    pub values: Vec<(String, String)>,
}

impl List {
    pub fn write(&self) -> String {
        let mut out = format!("{LIST_HEADER}\n");
        for f in &self.files {
            out.push_str(&format!("file\t{f}\n"));
        }
        for (there, name) in [(self.start_menu, "start-menu"), (self.desktop, "desktop")] {
            if there {
                out.push_str(&format!("shortcut\t{name}\n"));
            }
        }
        for (key, name) in &self.values {
            out.push_str(&format!("value\t{key}\t{name}\n"));
        }
        out
    }

    /// `None` si no es una lista. Lo que no se entiende se salta.
    pub fn read(text: &str) -> Option<List> {
        let mut lines = text.lines();
        if lines.next()? != LIST_HEADER {
            return None;
        }
        let mut out = List::default();
        for line in lines {
            match line.split('\t').collect::<Vec<_>>()[..] {
                ["file", f] => out.files.push(f.into()),
                ["shortcut", "start-menu"] => out.start_menu = true,
                ["shortcut", "desktop"] => out.desktop = true,
                ["value", key, name] => out.values.push((key.into(), name.into())),
                _ => {}
            }
        }
        Some(out)
    }
}
