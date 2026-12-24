//! Lo que viene de la pagina o de fuera y va al documento: titulo, fecha y enlaces. Nada mas se
//! escribe de quien imprime ni de su equipo.

use crate::object::text_string;

/// Letras de un titulo, como mucho.
const MAX_TITLE: usize = 1000;
/// Bytes de una direccion ya escapada, como mucho.
const MAX_URL: usize = 2048;

/// Fecha y hora en UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// El diccionario de informacion: titulo y fecha, si los hay.
pub(crate) fn info(title: &str, created: Option<Date>) -> Option<String> {
    let mut entries = String::new();
    let title: String = title.chars().filter(|c| !c.is_control()).take(MAX_TITLE).collect();
    if !title.is_empty() {
        entries = format!("/Title {}", text_string(&title));
    }
    if let Some(d) =
        created.filter(|d| d.year < 10_000 && (1..=12).contains(&d.month) && (1..=31).contains(&d.day) && d.hour < 24 && d.minute < 60 && d.second < 61)
    {
        let Date { year, month, day, hour, minute, second } = d;
        entries.push_str(&format!(" /CreationDate (D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z)"));
    }
    (!entries.is_empty()).then(|| format!("<< {entries} >>"))
}

/// La direccion en ASCII, si es `http`, `https` o `mailto` y no es demasiado larga.
pub(crate) fn link_url(url: &str) -> Option<String> {
    let url = url.trim_matches(|c: char| c <= ' ');
    let (scheme, rest) = url.split_once(':')?;
    if !["http", "https", "mailto"].iter().any(|s| scheme.eq_ignore_ascii_case(s)) || rest.is_empty() || url.len() > MAX_URL {
        return None;
    }
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        if b.is_ascii_graphic() && !matches!(b, b'"' | b'<' | b'>' | b'\\') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    (out.len() <= MAX_URL).then_some(out)
}
