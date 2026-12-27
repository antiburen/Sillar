//! CSP en el navegador, como segunda barrera del renderer: con las cabeceras
//! `Content-Security-Policy` que conoce de cada documento aplica a cada peticion la directiva de
//! su destino, y comprueba cada redireccion antes de conectar con su destino. Las listas que
//! manda el renderer (las de `<meta>`) se suman y solo restringen. Las cabeceras y las listas
//! estan en `sillar-headerpolicy`; aqui, lo que toca la red.

pub(crate) use sillar_headerpolicy::csp::{
    add_meta_policy, allowed, document_headers, inheritable, inherited_headers, lists, renderer_headers, socket_allowed,
};
use sillar_net::isolation::Coep;
use sillar_protocol::Destination;
use sillar_url::Url;
use sillar_webapi::CspPolicy;
use std::sync::{Arc, Mutex, OnceLock};

/// Comprobacion de las redirecciones de una peticion. Al negar deja en `blocked` solo el origen
/// del destino.
pub(crate) fn redirect_check(lists: Vec<Vec<String>>, own: Url, blocked: Arc<Mutex<Option<String>>>) -> sillar_net::RedirectCheck {
    sillar_net::RedirectCheck(Arc::new(move |u: &Url| {
        let ok = allowed(&lists, u, &own);
        if !ok && let Ok(mut b) = blocked.lock() {
            *b = Some(u.origin().serialize());
        }
        ok
    }))
}

/// La peticion de un reproductor (`media-src`): negada con sus listas (ver [`lists`]), o con sus
/// redirecciones comprobadas. `own`: la URL del documento.
pub(crate) fn media(
    req: Result<sillar_net::Request, crate::host::broker::Reject>,
    lists: Vec<Vec<String>>,
    own: Url,
) -> Result<sillar_net::Request, crate::host::broker::Reject> {
    let mut r = req?;
    if lists.is_empty() {
        return Ok(r);
    }
    if !allowed(&lists, &r.url, &own) {
        return Err(crate::host::broker::Reject::Policy("CSP media-src"));
    }
    r.redirect_check = Some(redirect_check(lists, own, Arc::new(Mutex::new(None))));
    Ok(r)
}

/// `form-action` de las politicas de un documento (cabeceras y `<meta>`) para el envio de un
/// formulario a `url`: `Err` si lo niega; si no, la comprobacion de sus redirecciones (`None` sin
/// la directiva). Todo POST cuenta como envio; un renderer comprometido aun puede hacer pasar un
/// envio con GET por un enlace: es una segunda barrera.
pub(crate) fn form_action(form: bool, headers: &[String], url: &Url, ctx: &crate::host::broker::DocContext) -> Result<Option<sillar_net::RedirectCheck>, ()> {
    if !form {
        return Ok(None);
    }
    let own = ctx.network_url().unwrap_or_else(|| ctx.url.clone());
    let lists: Vec<Vec<String>> =
        headers.iter().flat_map(|h| CspPolicy::parse_list(h)).filter_map(|p| p.effective(&["form-action"]).map(<[String]>::to_vec)).collect();
    if lists.is_empty() {
        return Ok(None);
    }
    if !allowed(&lists, url, &own) {
        return Err(());
    }
    Ok(Some(redirect_check(lists, own, Arc::new(Mutex::new(None)))))
}

/// Hueco donde el que bombea la respuesta del script principal de un worker deja las cabeceras
/// CSP de esa respuesta (`None` mientras no llegan, o si no es un script valido del mismo
/// origen que el documento `origin`).
#[derive(Clone)]
pub struct WorkerSlot {
    origin: sillar_url::Origin,
    csp: Arc<Mutex<Option<Vec<String>>>>,
    coep: Arc<OnceLock<Coep>>,
}

impl WorkerSlot {
    /// Para un script que tiene que ser de `origin`.
    pub(crate) fn new(origin: sillar_url::Origin) -> WorkerSlot {
        WorkerSlot { origin, csp: Arc::default(), coep: Arc::default() }
    }

    /// Para un script sin respuesta de red (`blob:` o `data:`): rige la politica heredada.
    pub(crate) fn inherited(origin: sillar_url::Origin, csp: Vec<String>) -> WorkerSlot {
        WorkerSlot { origin, csp: Arc::new(Mutex::new(Some(csp))), coep: Arc::default() }
    }

    /// Las cabeceras CSP de la respuesta; `None` mientras no llega una que valga como script.
    pub(crate) fn policies(&self) -> Option<Vec<String>> {
        self.csp.lock().ok()?.clone()
    }
}

/// Workers de red que el navegador conoce de un documento: su CSP es la de la respuesta de su
/// script principal, que el navegador recibio (el renderer no puede elegirla). Los que no conoce
/// (`blob:`, `data:`, o pasado el tope) se juzgan con la del documento, que heredan.
#[derive(Default)]
pub(crate) struct Workers(Mutex<(sillar_protocol::DocumentId, std::collections::HashMap<u32, WorkerSlot>)>);

/// Workers que se recuerdan por documento.
const MAX_WORKERS: usize = 64;

impl Workers {
    /// Listas CSP de una peticion del documento `doc` (cabeceras `headers`) o de su worker
    /// `worker` (0: el documento), mas las que manda el renderer; y, si es el script principal de
    /// un worker nuevo, el hueco para la CSP de su respuesta.
    ///
    /// Lo de destino `Worker` (el script principal y los `import` estaticos de un worker de
    /// modulo) se juzga siempre con la CSP del documento, que lo crea. Un worker solo se
    /// registra con un script principal pedido en modo `same-origin` a una URL del mismo origen
    /// que el documento (como exige el estandar), y su CSP solo cuenta si la respuesta final
    /// tambien lo es ([`note_worker`]): un renderer no puede hacer pasar las peticiones del
    /// documento por las de un worker de otra procedencia, ni con una redireccion.
    pub(crate) fn lists(
        &self,
        (doc, headers, own): (sillar_protocol::DocumentId, &[String], &Url),
        (worker, url, dest, mode): (u32, &str, Destination, sillar_protocol::RequestMode),
        from_renderer: Vec<Vec<String>>,
    ) -> (Vec<Vec<String>>, Option<WorkerSlot>) {
        let Ok(mut g) = self.0.lock() else { return (lists(headers, dest, from_renderer), None) };
        if g.0 != doc {
            *g = (doc, Default::default());
        }
        if worker == 0 {
            return (lists(headers, dest, from_renderer), None);
        }
        if dest == Destination::Worker {
            let origin = own.origin();
            let same = mode == sillar_protocol::RequestMode::SameOrigin && Url::parse(url).is_ok_and(|u| u.origin().same_origin(&origin));
            let fresh = same && g.1.len() < MAX_WORKERS && !g.1.contains_key(&worker);
            let slot = fresh.then(|| WorkerSlot::new(origin));
            if let Some(s) = &slot {
                g.1.insert(worker, s.clone());
            }
            return (lists(headers, dest, from_renderer), slot);
        }
        let own_csp = g.1.get(&worker).and_then(|s| s.csp.lock().ok().and_then(|c| c.clone()));
        (lists(own_csp.as_deref().unwrap_or(headers), dest, from_renderer), None)
    }

    /// La COEP de la respuesta del script del worker `worker` del documento `doc`; `None` si no
    /// es un worker de red conocido (hereda la del documento).
    pub(crate) fn coep(&self, doc: sillar_protocol::DocumentId, worker: u32) -> Option<Coep> {
        let g = self.0.lock().ok()?;
        g.1.get(&worker).filter(|_| g.0 == doc)?.coep.get().copied()
    }
}

/// Deja en `slot` las cabeceras CSP (y la COEP) de la respuesta del script principal de un
/// worker, si es un script (2xx y tipo JavaScript) cuya URL final `url` es del mismo origen que el
/// documento; si no, el worker se sigue juzgando con las del documento.
pub(crate) fn note_worker(slot: &WorkerSlot, url: &Url, status: u16, headers: &sillar_net::Headers) {
    let essence = headers.get("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let script = (200..300).contains(&status) && (essence.ends_with("/javascript") || essence.ends_with("/ecmascript"));
    if script
        && url.origin().same_origin(&slot.origin)
        && let Ok(mut s) = slot.csp.lock()
    {
        *s = Some(document_headers(headers.get_all("content-security-policy")));
        let _ = slot.coep.set(sillar_net::isolation::coep(headers, url.is_potentially_trustworthy()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    /// Medios: las listas de `<meta>` que manda el renderer se suman a las de las cabeceras y
    /// solo restringen; lo admitido sale con la comprobacion de sus redirecciones.
    #[test]
    fn media_adds_the_renderers_lists() {
        let own = u("https://a.test/");
        let req = |s: &str| Ok(sillar_net::Request::get(u(s)));
        let h = vec!["media-src https://a.test https://b.test".to_string()];
        let meta = vec![vec!["https://a.test".to_string()]];
        assert!(media(req("https://b.test/v.mp4"), lists(&h, Destination::Media, Vec::new()), own.clone()).is_ok());
        assert!(media(req("https://b.test/v.mp4"), lists(&h, Destination::Media, meta.clone()), own.clone()).is_err());
        let ok = media(req("https://a.test/v.mp4"), lists(&[], Destination::Media, meta), own.clone()).expect("admitido");
        assert!(ok.redirect_check.is_some());
        assert!(media(req("https://b.test/v.mp4"), lists(&[], Destination::Media, Vec::new()), own).unwrap().redirect_check.is_none());
    }

    /// Un worker solo se registra con su script principal pedido en modo `same-origin` a una URL
    /// del mismo origen, y su CSP solo cuenta si la respuesta final tambien es de ese origen: un
    /// renderer no registra la CSP de otro origen pasando por una redireccion del propio.
    #[test]
    fn workers_need_a_same_origin_main_script() {
        use sillar_protocol::RequestMode::{NoCors, SameOrigin};
        let own = u("http://a.test/p");
        let doc = ["connect-src 'self'".to_string()];
        let w = Workers::default();
        let main = "http://a.test/redir?a=http://b.test/w.js";
        assert!(w.lists((1, &doc, &own), (11, main, Destination::Worker, NoCors), Vec::new()).1.is_none(), "no-cors no registra");
        let slot = w.lists((1, &doc, &own), (12, main, Destination::Worker, SameOrigin), Vec::new()).1.expect("same-origin registra");
        let mut js = sillar_net::Headers::new();
        js.append("content-type", "text/javascript");
        note_worker(&slot, &u("http://b.test/w.js"), 200, &js);
        assert!(slot.csp.lock().unwrap().is_none(), "respuesta final de otro origen");
        note_worker(&slot, &u("http://a.test/w.js"), 200, &js);
        assert_eq!(slot.csp.lock().unwrap().as_deref(), Some(&[][..]), "respuesta final del mismo origen, sin CSP");
        // Sin CSP propia, lo de otro origen pasa por ese worker; por uno sin registrar, no.
        let ask = |worker| w.lists((1, &doc, &own), (worker, "http://b.test/x", Destination::Empty, NoCors), Vec::new()).0;
        assert!(allowed(&ask(12), &u("http://b.test/x"), &own));
        assert!(!allowed(&ask(11), &u("http://b.test/x"), &own));
    }
}
