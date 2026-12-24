//! "Process a URLPatternInit" (URL Pattern Standard): lo que da el diccionario, completado con su
//! `baseURL`.

use super::parser::escape_pattern;
use super::{HASH, HOSTNAME, PASSWORD, PATHNAME, PORT, PROTOCOL, SEARCH, USERNAME, canon};
use crate::{Url, is_special_scheme};

/// El diccionario `URLPatternInit`: los componentes en su orden y `baseURL`.
#[derive(Clone, Debug, Default)]
pub struct Init {
    pub values: [Option<String>; 8],
    pub base_url: Option<String>,
}

/// "Is an absolute pathname".
fn is_absolute(path: &str, for_pattern: bool) -> bool {
    path.starts_with('/') || (for_pattern && (path.starts_with("\\/") || path.starts_with("{/")))
}

/// Con `for_pattern` lo que sale son patrones; sin el, el texto de una URL ya canonico.
pub(super) fn process(init: &Init, for_pattern: bool) -> Result<[Option<String>; 8], String> {
    let mut out: [Option<String>; 8] = std::array::from_fn(|_| (!for_pattern).then(String::new));
    let base = match &init.base_url {
        Some(b) => Some(Url::parse(b).map_err(|_| "Invalid baseURL.".to_string())?),
        None => None,
    };
    let given = |i: usize| init.values[i].is_some();
    // Lo que viene de la base es texto literal: en un patron se escapa.
    let literal = |text: &str| {
        if !for_pattern {
            return text.to_string();
        }
        let mut escaped = String::new();
        escape_pattern(text, &mut escaped);
        escaped
    };
    if let Some(base) = &base {
        if !given(PROTOCOL) {
            out[PROTOCOL] = Some(literal(base.scheme()));
        }
        if !for_pattern && !given(PROTOCOL) && !given(HOSTNAME) && !given(PORT) && !given(USERNAME) {
            out[USERNAME] = Some(literal(base.username()));
            if !given(PASSWORD) {
                out[PASSWORD] = Some(literal(base.password()));
            }
        }
        // Cada uno se hereda solo si no se da ni el ni ninguno de los anteriores.
        let inherited = [
            (HOSTNAME, literal(base.hostname())),
            (PORT, base.port_str()),
            (PATHNAME, literal(base.path())),
            (SEARCH, literal(base.query().unwrap_or(""))),
            (HASH, literal(base.fragment().unwrap_or(""))),
        ];
        let mut free = !given(PROTOCOL);
        for (i, value) in inherited {
            free &= !given(i);
            if free {
                out[i] = Some(value);
            }
        }
    }
    let [protocol, username, password, hostname, port, pathname, search, hash] = &init.values;
    let canonical = |value: &str, canonicalize: fn(&str) -> Result<String, String>| {
        if for_pattern { Ok(value.to_string()) } else { canonicalize(value) }
    };
    if let Some(v) = protocol {
        out[PROTOCOL] = Some(canonical(v.strip_suffix(':').unwrap_or(v), canon::protocol)?);
    }
    if let Some(v) = username {
        out[USERNAME] = Some(canonical(v, canon::userinfo)?);
    }
    if let Some(v) = password {
        out[PASSWORD] = Some(canonical(v, canon::userinfo)?);
    }
    if let Some(v) = hostname {
        out[HOSTNAME] = Some(canonical(v, canon::hostname)?);
    }
    let scheme = out[PROTOCOL].clone().unwrap_or_default();
    if let Some(v) = port {
        out[PORT] = Some(if for_pattern { v.clone() } else { canon::port(v, &scheme)? });
    }
    if let Some(v) = pathname {
        let mut path = v.clone();
        if let Some(base) = &base
            && !base.has_opaque_path()
            && !is_absolute(&path, for_pattern)
        {
            let directory = literal(base.path());
            if let Some(slash) = directory.rfind('/') {
                path.insert_str(0, &directory[..=slash]);
            }
        }
        let opaque = !scheme.is_empty() && !is_special_scheme(&scheme);
        out[PATHNAME] = Some(canonical(&path, if opaque { canon::opaque_pathname } else { canon::pathname })?);
    }
    if let Some(v) = search {
        out[SEARCH] = Some(canonical(v.strip_prefix('?').unwrap_or(v), canon::search)?);
    }
    if let Some(v) = hash {
        out[HASH] = Some(canonical(v.strip_prefix('#').unwrap_or(v), canon::hash)?);
    }
    Ok(out)
}
