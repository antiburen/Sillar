//! Lo que el entorno y los archivos de configuracion dicen del usuario: sus carpetas (XDG y
//! `user-dirs.dirs`) y sus idiomas.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Una variable del entorno con una ruta absoluta; XDG manda ignorar las relativas.
pub fn absolute(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

fn user_dirs_file(home: &Path) -> String {
    let config = absolute("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
    std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default()
}

/// Escritorio, documentos y descargas de quien tiene `home` por carpeta.
pub fn folders(home: &Path) -> Vec<PathBuf> {
    user_dirs(&user_dirs_file(home), home)
}

/// Su carpeta de descargas.
pub fn download_dir(home: &Path) -> PathBuf {
    download_dir_in(&user_dirs_file(home), home)
}

/// Escritorio, documentos y descargas segun `user-dirs.dirs` (`XDG_X_DIR="$HOME/..."`). Una
/// carpeta puesta en la propia del usuario esta desactivada.
fn user_dirs(text: &str, home: &Path) -> Vec<PathBuf> {
    ["XDG_DESKTOP_DIR=", "XDG_DOCUMENTS_DIR=", DOWNLOAD_KEY].iter().filter_map(|key| user_dir(text, home, key)).collect()
}

const DOWNLOAD_KEY: &str = "XDG_DOWNLOAD_DIR=";

fn user_dir(text: &str, home: &Path, key: &str) -> Option<PathBuf> {
    let value = text.lines().rev().find_map(|l| l.trim().strip_prefix(key))?.strip_prefix('"')?.strip_suffix('"')?;
    let dir = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => PathBuf::from(value),
    };
    (dir.is_absolute() && dir != home).then_some(dir)
}

/// Sin carpeta de descargas en `user-dirs.dirs` (o desactivada), `~/Downloads`.
fn download_dir_in(text: &str, home: &Path) -> PathBuf {
    user_dir(text, home, DOWNLOAD_KEY).unwrap_or_else(|| home.join("Downloads"))
}

/// Los idiomas del entorno (`LANGUAGE` y la configuracion regional de los mensajes), `max` como mucho.
pub fn languages(max: usize) -> Vec<String> {
    let var = |name: &str| std::env::var_os(name).and_then(|v: OsString| v.into_string().ok()).filter(|v| !v.is_empty());
    let locale = var("LC_ALL").or_else(|| var("LC_MESSAGES")).or_else(|| var("LANG"));
    languages_of(var("LANGUAGE").as_deref(), locale.as_deref(), max)
}

/// Como gettext: con la configuracion `C` no hay idioma; si no, `LANGUAGE` (una lista) va
/// delante de ella.
fn languages_of(list: Option<&str>, locale: Option<&str>, max: usize) -> Vec<String> {
    let Some(tag) = locale.and_then(bcp47) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for t in list.unwrap_or_default().split(':').filter_map(bcp47).chain([tag]) {
        if !out.contains(&t) && out.len() < max {
            out.push(t);
        }
    }
    out
}

/// `es_ES.UTF-8@euro` es `es-ES`; `C`, `POSIX` y lo que no sea una etiqueta, nada.
fn bcp47(locale: &str) -> Option<String> {
    let name = locale.split(['.', '@']).next().unwrap_or_default();
    let mut parts = name.split('_');
    let language = parts.next().filter(|l| (2..=8).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphabetic()) && *l != "POSIX")?;
    let region = parts.next().filter(|r| (2..=3).contains(&r.len()) && r.bytes().all(|b| b.is_ascii_alphanumeric()));
    Some(match region {
        Some(r) => format!("{language}-{r}"),
        None => language.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_from_the_environment() {
        let of = |list, locale| languages_of(list, locale, 16);
        assert_eq!(of(None, Some("es_ES.UTF-8@euro")), ["es-ES"]);
        assert_eq!(of(Some("ca:es_ES:en"), Some("es_ES.UTF-8")), ["ca", "es-ES", "en"]);
        for none in ["C", "C.UTF-8", "POSIX", "", "../x"] {
            assert!(of(Some("es"), Some(none)).is_empty(), "{none}");
        }
        assert!(of(Some("es"), None).is_empty());
        let found = languages(16);
        assert!(found.iter().all(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')), "{found:?}");
    }

    #[test]
    fn the_folders_of_the_user() {
        let text = "# x\nXDG_DESKTOP_DIR=\"$HOME/Escritorio\"\nXDG_DOCUMENTS_DIR=\"$HOME/\"\nXDG_DOWNLOAD_DIR=\"/d/bajadas\"\n";
        assert_eq!(user_dirs(text, Path::new("/casa/u")), [Path::new("/casa/u/Escritorio"), Path::new("/d/bajadas")]);
        assert!(user_dirs("XDG_DESKTOP_DIR=relativa\n", Path::new("/casa/u")).is_empty());
    }

    #[test]
    fn downloads_go_where_the_user_folders_say_or_to_downloads() {
        let home = Path::new("/casa/u");
        assert_eq!(download_dir_in("XDG_DOWNLOAD_DIR=\"$HOME/Descargas\"\n", home), Path::new("/casa/u/Descargas"));
        for text in ["", "XDG_DOWNLOAD_DIR=\"$HOME/\"\n", "XDG_DOWNLOAD_DIR=\"relativa\"\n"] {
            assert_eq!(download_dir_in(text, home), Path::new("/casa/u/Downloads"), "{text}");
        }
    }
}
