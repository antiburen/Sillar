//! Las rutas que alguien escribe, pega o arrastra, y lo que un programa recibe al arrancar, como URL `file:`.
//! Lo contrario de [`crate::file_path`].

#[cfg(unix)]
use std::path::Path;

use sillar_url::Url;

/// La URL `file:` de una ruta de Windows: con letra de unidad (`C:\x`) o de red (`\\servidor\x`,
/// tambien con `/`, `\\?\` y `\\?\UNC\`), con o sin las comillas de «Copiar como ruta de acceso».
/// Una ruta nunca queda como estaba: iria al buscador o se pediria por HTTP a un servidor con ese
/// nombre. La de otro equipo la rechaza la red sin salir de este. `None`: no es una ruta.
pub fn path_url(text: &str) -> Option<String> {
    let path = text.strip_prefix('"').and_then(|t| t.strip_suffix('"')).unwrap_or(text);
    let slash = |b: &u8| matches!(b, b'\\' | b'/');
    let drive = |p: &str| matches!(p.as_bytes(), [letter, b':', s, ..] if letter.is_ascii_alphabetic() && slash(s));
    let network = matches!(path.as_bytes(), [a, b, c, ..] if slash(a) && slash(b) && !c.is_ascii_whitespace());
    #[cfg(unix)]
    if let Some(url) = whole_path_url(path) {
        return Some(url);
    }
    if !network && !drive(path) {
        return None;
    }
    let backslashes = path.starts_with('\\');
    let mut path = path.replace('\\', "/");
    // `//?/C:/x` y `//?/UNC/servidor/x` son las mismas rutas escritas largas.
    if let Some(long) = path.strip_prefix("//?/").or_else(|| path.strip_prefix("//./")) {
        if drive(long) {
            path = long.to_string();
        } else if long.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("UNC/")) {
            path = format!("//{}", &long[4..]);
        }
    }
    let path = path.replace('%', "%25").replace('#', "%23").replace('?', "%3F");
    let url = if path.starts_with("//") { format!("file:{path}") } else { format!("file:///{path}") };
    // Lo que no es un servidor (un volumen, un dispositivo, un puerto) va entero en un solo tramo de
    // una ruta sin equipo, que no es de ningun disco: sus `..` no cuentan.
    // Fuera de Windows `//localhost/x` y `\\\x` se leerian como rutas de este disco que nadie ha escrito.
    let here = cfg!(unix) && (path.get(..12).is_some_and(|p| p.eq_ignore_ascii_case("//localhost/")) || backslashes && path.starts_with("///"));
    let url = Url::parse(&url).ok().filter(|_| !here).map_or_else(|| Url::parse(&format!("file:////{}", path.replace('/', "%2F"))), Ok);
    Some(url.map_or_else(|_| "file:////".to_string(), |u| u.as_str().to_string()))
}

/// La URL de una ruta entera de Unix (`/x`) o de la carpeta del usuario (`~/x`), exista o no: mal
/// escrita tampoco va al buscador.
#[cfg(unix)]
fn whole_path_url(path: &str) -> Option<String> {
    let full = match path.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", std::env::var("HOME").ok().filter(|h| h.starts_with('/'))?),
        None => path.to_string(),
    };
    if !full.starts_with('/') || full.starts_with("//") {
        return None;
    }
    let full = full.replace('%', "%25").replace('#', "%23").replace('?', "%3F").replace('\\', "%5C").replace('|', "%7C");
    Some(Url::parse(&format!("file://{full}")).ok()?.as_str().to_string())
}

/// La URL del archivo `path`, si existe. Sin resolver sus enlaces: abrir uno tiene sus reglas.
#[cfg(unix)]
pub fn existing_file_url(path: &Path, cwd: Option<&Path>) -> Option<String> {
    let mut full = if path.is_absolute() { path.to_path_buf() } else { cwd?.join(path) };
    if !std::fs::metadata(&full).is_ok_and(|m| m.is_file()) {
        return None;
    }
    // En una URL `..` borra el nombre anterior; en el disco, detras de un enlace, sube desde el
    // destino. Con `..`, la carpeta se resuelve antes.
    if full.components().any(|c| c == std::path::Component::ParentDir) {
        full = std::fs::canonicalize(full.parent()?).ok()?.join(full.file_name()?);
    }
    Some(crate::file_url(&full))
}
