//! El `/favicon.ico` de las paginas sin icono declarado: lo pide cada pagina, y el que no esta
//! (un error, o la pagina de error del sitio en su lugar) no se vuelve a pedir en la sesion.

use crate::{Event, NetError};
use sillar_url::Url;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, PoisonError};

/// Los apuntados como mucho; llegado el tope se olvidan todos.
const MAX_MISSING: usize = 4096;

/// Los que no estaban: (incognito, direccion).
#[derive(Clone, Default)]
pub struct Missing(Arc<Mutex<HashSet<(bool, String)>>>);

/// Un icono implicito que no sale: no es el del documento o ya se sabe que no esta.
#[derive(Debug)]
pub struct NotSent;

impl Missing {
    /// Sale `url`? Lo que no es un icono implicito (`implicit`), siempre y sin nada que apuntar. El
    /// implicito, solo si es el del documento principal `own` (`None`: quien lo pide no lo es) y no se
    /// sabe que falta; devuelve entonces con que apuntar como acaba.
    pub fn ask(&self, implicit: bool, url: &str, own: Option<&Url>, incognito: bool) -> Result<Option<Watch>, NotSent> {
        if !implicit {
            return Ok(None);
        }
        let theirs = own.and_then(|u| u.join("/favicon.ico").ok()).filter(|u| matches!(u.scheme(), "http" | "https"));
        let key = (incognito, url.to_string());
        if theirs.is_none_or(|u| u.as_str() != url) || self.0.lock().unwrap_or_else(PoisonError::into_inner).contains(&key) {
            return Err(NotSent);
        }
        Ok(Some(Watch { missing: self.clone(), key }))
    }

    /// Se cerro el perfil de incognito.
    pub fn forget_private(&self) {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).retain(|k| !k.0);
    }
}

/// La peticion en curso de un icono implicito.
pub struct Watch {
    missing: Missing,
    key: (bool, String),
}

impl Watch {
    /// Lo que llega de la red: si no es el icono, queda apuntado.
    pub fn see(&self, ev: &Event) {
        let absent = match ev {
            Event::Head(h) => !(200..300).contains(&h.status) || h.headers.get("content-type").is_some_and(is_page),
            Event::Error(e) => !matches!(e, NetError::Cancelled),
            _ => false,
        };
        if absent {
            let mut seen = self.missing.0.lock().unwrap_or_else(PoisonError::into_inner);
            if seen.len() >= MAX_MISSING {
                seen.clear();
            }
            seen.insert(self.key.clone());
        }
    }
}

/// El tipo de una pagina: un sitio que contesta a cualquier ruta con la suya no tiene icono.
fn is_page(content_type: &str) -> bool {
    content_type.trim_start().get(..9).is_some_and(|t| t.eq_ignore_ascii_case("text/html"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_documents_own_icon_goes_out_and_only_until_it_fails() {
        let m = Missing::default();
        let own = Url::parse("https://a.test/dir/p.html?x=1").unwrap();
        let goes = |url: &str, incognito| m.ask(true, url, Some(&own), incognito).ok().flatten();
        for other in ["https://b.test/favicon.ico", "https://a.test/dir/favicon.ico", "https://a.test/favicon.ico?x", "nada"] {
            assert!(goes(other, false).is_none(), "{other}");
        }
        let file = Url::parse("file:///p.html").unwrap();
        assert!(m.ask(true, "file:///favicon.ico", Some(&file), false).is_err());
        let url = "https://a.test/favicon.ico";
        assert!(m.ask(true, url, None, false).is_err(), "solo el documento principal");
        assert!(matches!(m.ask(false, url, None, false), Ok(None)), "lo demas sale como siempre");
        let watch = goes(url, false).expect("la primera vez sale");
        watch.see(&Event::Error(NetError::Cancelled));
        assert!(goes(url, false).is_some(), "cancelarla no dice nada del icono");
        watch.see(&Event::Error(NetError::ConnectionClosed));
        assert!(goes(url, false).is_none());
        // El de incognito es aparte, y se olvida al cerrarlo.
        goes(url, true).expect("aparte").see(&Event::Error(NetError::ConnectionClosed));
        assert!(goes(url, true).is_none());
        m.forget_private();
        assert!(goes(url, true).is_some());
        assert!(goes(url, false).is_none());
    }
}
