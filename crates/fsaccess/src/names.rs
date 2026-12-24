//! Los nombres que una pagina puede pedir y los tipos de archivo que no se tocan, con las reglas
//! de Chrome (`IsSafePathComponent`).

/// Unidades UTF-16 de un nombre en NTFS.
const MAX_NAME: usize = 255;

/// Extensiones que Chrome no deja abrir, listar ni crear por nombre: los accesos directos y las
/// que marca como peligrosas en `download_file_types.asciipb` (menos `.local`).
const REFUSED: [&str; 7] = ["cfg", "dll", "ini", "lnk", "manifest", "scf", "url"];

/// Ademas, no se escriben: el explorador o el sistema las obedecen solo con verlas o ejecutan
/// codigo al abrirlas.
const NOT_WRITTEN: [&str; 12] = [
    "appref-ms",
    "deskthemepack",
    "library-ms",
    "local",
    "pif",
    "scr",
    "search-ms",
    "searchconnector-ms",
    "settingcontent-ms",
    "theme",
    "themepack",
    "website",
];

fn extension(name: &str) -> String {
    name.rsplit_once('.').map_or_else(String::new, |(_, e)| e.to_ascii_lowercase())
}

/// Si `name` puede ser el nombre de una entrada: sin separadores ni caracteres que Windows no
/// admite, sin caracteres de formato (que lo disfrazan), sin espacios, puntos ni `~` en los
/// extremos (salvo un punto inicial), sin nombres de dispositivo y de un tipo que se pueda dar.
pub fn valid_name(name: &str) -> bool {
    let inner = name.strip_prefix('.').unwrap_or(name);
    let edge = |c: char| matches!(c, '.' | '~' | '\u{200c}' | '\u{200d}') || c.is_whitespace();
    if inner.is_empty() || inner.starts_with(edge) || inner.ends_with(edge) || name.encode_utf16().count() > MAX_NAME {
        return false;
    }
    if name.chars().any(|c| c.is_control() || format(c) || matches!(c, '/' | '\\' | ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
        return false;
    }
    let extension = extension(name);
    let class_id = extension.starts_with('{') && extension.ends_with('}');
    !class_id && !REFUSED.contains(&extension.as_str()) && !reserved(name)
}

/// Si ademas se puede escribir un archivo con ese nombre.
pub fn writable_name(name: &str) -> bool {
    valid_name(name) && !NOT_WRITTEN.contains(&extension(name).as_str()) && !name.eq_ignore_ascii_case("autorun.inf")
}

/// Los caracteres de formato (categoria Cf) que no unen letras.
fn format(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{600}'
            ..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}' | '\u{891}' | '\u{8e2}' | '\u{180e}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
    ) || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
        || matches!(c, '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}')
}

/// Los nombres de dispositivo de Windows, con o sin extension, y los que el explorador se reserva.
fn reserved(name: &str) -> bool {
    if name.eq_ignore_ascii_case("desktop.ini") || name.eq_ignore_ascii_case("thumbs.db") {
        return true;
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end_matches(' ').to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|n| {
        let mut c = n.chars();
        matches!((c.next(), c.next()), (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None))
    })
}
