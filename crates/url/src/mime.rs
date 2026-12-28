//! Tipos MIME (MIME Sniffing Standard, «MIME type»), lo que Fetch saca de `Content-Type`
//! («extract a MIME type») y el tipo de una URL `data:`.

use std::fmt::{self, Write as _};

/// Espacio en blanco de HTTP.
const WHITESPACE: [char; 4] = ['\t', '\n', '\r', ' '];
/// Parametros que se guardan como mucho: la entrada es hostil y los repetidos se buscan en orden.
const MAX_PARAMS: usize = 64;

/// Un tipo MIME analizado. Se serializa con `to_string`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MimeType {
    essence: String,
    params: Vec<(String, String)>,
}

fn is_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

/// El contenido de una cadena entre comillas (sin la primera) y lo que la sigue.
fn quoted(s: &str) -> (String, &str) {
    let mut out = String::new();
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (out, &s[i + 1..]),
            '\\' => out.push(chars.next().map_or('\\', |(_, c)| c)),
            c => out.push(c),
        }
    }
    (out, "")
}

impl MimeType {
    /// «Parse a MIME type»; `None` si no lo es.
    pub fn parse(input: &str) -> Option<MimeType> {
        let (kind, rest) = input.trim_matches(WHITESPACE).split_once('/')?;
        let (sub, mut rest) = rest.split_at(rest.find(';').unwrap_or(rest.len()));
        let sub = sub.trim_end_matches(WHITESPACE);
        if !is_token(kind) || !is_token(sub) {
            return None;
        }
        let mut out = MimeType { essence: format!("{kind}/{sub}").to_ascii_lowercase(), params: Vec::new() };
        while let Some(r) = rest.strip_prefix(';') {
            let r = r.trim_start_matches(WHITESPACE);
            let (name, r) = r.split_at(r.find([';', '=']).unwrap_or(r.len()));
            let Some(r) = r.strip_prefix('=') else {
                rest = r;
                continue;
            };
            if r.is_empty() {
                break;
            }
            let value = if let Some(q) = r.strip_prefix('"') {
                let (value, after) = quoted(q);
                rest = &after[after.find(';').unwrap_or(after.len())..];
                value
            } else {
                let (value, after) = r.split_at(r.find(';').unwrap_or(r.len()));
                rest = after;
                let value = value.trim_end_matches(WHITESPACE);
                if value.is_empty() {
                    continue;
                }
                value.to_string()
            };
            let name = name.to_ascii_lowercase();
            let valid = is_token(&name) && value.chars().all(|c| matches!(c, '\t' | ' '..='~' | '\u{80}'..='\u{ff}'));
            if valid && out.params.len() < MAX_PARAMS && out.param(&name).is_none() {
                out.params.push((name, value));
            }
        }
        Some(out)
    }

    /// «Extract a MIME type» del valor de `Content-Type`, con sus varias cabeceras ya unidas
    /// por comas: manda el ultimo valido, que hereda el `charset` si repite el tipo.
    pub fn extract(header: &str) -> Option<MimeType> {
        let mut charset = None;
        let mut found: Option<MimeType> = None;
        let (mut start, mut inside, mut escaped) = (0, false, false);
        for (i, c) in header.char_indices().chain([(header.len(), '\0')]) {
            let end = i == header.len();
            match c {
                _ if escaped && !end => escaped = false,
                '\\' if inside => escaped = true,
                '"' => inside = !inside,
                _ => {}
            }
            if !(end || c == ',' && !inside) {
                continue;
            }
            let value = &header[start..i];
            start = i + 1;
            let Some(mut m) = MimeType::parse(value).filter(|m| m.essence != "*/*") else { continue };
            if found.as_ref().is_none_or(|f| f.essence != m.essence) {
                charset = m.param("charset").map(str::to_string);
            } else if m.param("charset").is_none()
                && let Some(c) = &charset
            {
                m.params.push(("charset".into(), c.clone()));
            }
            found = Some(m);
        }
        found
    }

    /// `tipo/subtipo`, en minusculas.
    pub fn essence(&self) -> &str {
        &self.essence
    }

    /// El valor del parametro `name` (en minusculas).
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.iter().find(|p| p.0 == name).map(|p| p.1.as_str())
    }

    /// Cambia el valor de un parametro que ya tiene (`name` en minusculas).
    pub fn set_param(&mut self, name: &str, value: &str) {
        for p in self.params.iter_mut().filter(|p| p.0 == name) {
            p.1 = value.to_string();
        }
    }

    /// Si es un tipo XML.
    pub fn is_xml(&self) -> bool {
        self.essence == "text/xml" || self.essence == "application/xml" || self.essence.ends_with("+xml")
    }
}

impl fmt::Display for MimeType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.essence)?;
        for (name, value) in &self.params {
            write!(f, ";{name}=")?;
            if is_token(value) {
                f.write_str(value)?;
                continue;
            }
            f.write_char('"')?;
            for c in value.chars() {
                if matches!(c, '"' | '\\') {
                    f.write_char('\\')?;
                }
                f.write_char(c)?;
            }
            f.write_char('"')?;
        }
        Ok(())
    }
}

/// El tipo de una URL `data:` y si su cuerpo va en base64, segun lo que hay antes de la coma
/// («data: URL processor» de Fetch).
pub fn data_type(meta: &str) -> (String, bool) {
    let mut meta = meta.trim_matches(['\t', '\n', '\u{c}', '\r', ' ']);
    let mut base64 = false;
    if let Some(cut) = meta.len().checked_sub(6)
        && meta.get(cut..).is_some_and(|t| t.eq_ignore_ascii_case("base64"))
        && let Some(before) = meta[..cut].trim_end_matches(' ').strip_suffix(';')
    {
        (meta, base64) = (before, true);
    }
    let full = if meta.starts_with(';') { format!("text/plain{meta}") } else { meta.to_string() };
    let mime = MimeType::parse(&full).map_or_else(|| "text/plain;charset=US-ASCII".to_string(), |m| m.to_string());
    (mime, base64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analiza_y_serializa() {
        let s = |i: &str| MimeType::parse(i).map(|m| m.to_string());
        assert_eq!(s(" TEXT/HTML;CHARSET=GBK ").as_deref(), Some("text/html;charset=GBK"));
        assert_eq!(s("text/html;charset=gbk(").as_deref(), Some("text/html;charset=\"gbk(\""));
        assert_eq!(s("text/html;x=\"a\\\"b\" ;y; x=2;z=").as_deref(), Some("text/html;x=\"a\\\"b\""));
        assert_eq!(s("text"), None);
        assert_eq!(s("te xt/html"), None);
        assert_eq!(s("text/"), None);
    }

    #[test]
    fn extrae_de_la_cabecera() {
        let e = |i: &str| MimeType::extract(i).map(|m| m.to_string());
        assert_eq!(e("text/plain;charset=gbk, text/html").as_deref(), Some("text/html"));
        assert_eq!(e("text/html;charset=gbk, text/html;x=\",\"").as_deref(), Some("text/html;x=\",\";charset=gbk"));
        assert_eq!(e("text/html, */*, nada").as_deref(), Some("text/html"));
        assert_eq!(e(""), None);
    }

    #[test]
    fn tipo_de_data() {
        assert_eq!(data_type(""), ("text/plain;charset=US-ASCII".into(), false));
        assert_eq!(data_type(";base64"), ("text/plain;charset=US-ASCII".into(), true));
        assert_eq!(data_type(" Text/CSS ; BASE64"), ("text/css".into(), true));
        assert_eq!(data_type("base64"), ("text/plain;charset=US-ASCII".into(), false));
        assert_eq!(data_type(";x=x"), ("text/plain;x=x".into(), false));
    }
}
