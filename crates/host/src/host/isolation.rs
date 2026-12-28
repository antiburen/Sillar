//! Claves de proceso de los documentos de nivel superior y de los de un grupo aislado. Que
//! documento esta en un grupo y por que, en [`sillar_net::isolation`] y en `docs/ARCHITECTURE.md`
//! (Aislamiento de origen cruzado).

use super::{DocContext, Processes, SiteKey};
use sillar_protocol::{PageId, sandbox};
use sillar_url::{Origin, Url};

pub use sillar_net::isolation::Isolation;

impl SiteKey {
    /// Clave de un documento de nivel superior: la de su sitio o, si abre un grupo aislado, otra;
    /// aparte si su CSP lo deja sin su origen. Lo que le imponga ademas su pestana lo pone
    /// [`crate::Processes::tab_document_key`].
    pub fn for_document(url: &Url, headers: &sillar_net::Headers, incognito: bool) -> SiteKey {
        let k = SiteKey::for_url(url, incognito);
        let mut k = if Isolation::opens_cluster(url, headers) { k.isolate(&url.origin(), None) } else { k };
        let csp = crate::csp::document_headers(headers.get_all("content-security-policy"));
        k.sandboxed = !sandbox::allows(sandbox::from_csp(csp.iter().map(String::as_str)), sandbox::SAME_ORIGIN);
        k
    }

    /// La del documento de un marco o de un hilo compartido. Bajo un documento del disco, cada
    /// archivo aparte: lo de la red no comparte proceso (ni las copias de lo guardado) con lo de otro.
    pub(crate) fn under(ctx: &DocContext, incognito: bool) -> SiteKey {
        let mut key = SiteKey::for_frame(&ctx.url, &ctx.top_site, incognito);
        if let Some(top) = ctx.top_file.as_ref().filter(|_| !key.is_local()) {
            key.within = Some(top.to_string());
        }
        key
    }

    /// Clave en un grupo aislado: por origen, con el de nivel superior si es otro (ver `isolated`).
    pub fn isolate(self, origin: &Origin, top: Option<&Origin>) -> SiteKey {
        let site = if origin.is_opaque() { self.site } else { origin.serialize() };
        let within = top.filter(|t| !t.same_origin(origin)).map(Origin::serialize);
        SiteKey { site, within, isolated: true, ..self }
    }
}

impl Processes {
    /// Pasado el tope de procesos de la pestana `top`, donde va un documento sin su origen: con
    /// otros que tampoco lo tienen, en uno de los que ella ya usa (`hosts` y el suyo), primero uno
    /// de su sitio y si no el que menos documentos lleve. Nunca con uno que lo tenga.
    pub(crate) fn overflow_key(&self, top: PageId, hosts: &std::collections::HashSet<u32>, wanted: &SiteKey) -> Option<SiteKey> {
        let own = self.pages.get(&top).map(|p| p.host);
        hosts
            .iter()
            .copied()
            .chain(own)
            .filter_map(|id| Some((id, self.hosts.get(&id)?)))
            .filter(|(id, h)| {
                let k = &h.key;
                !k.is_local()
                    && !wanted.is_local()
                    && k.sandboxed
                    && k.incognito == wanted.incognito
                    && k.isolated == wanted.isolated
                    && self.by_key.get(k) == Some(id)
            })
            .min_by_key(|(id, h)| (h.key.site != wanted.site, h.pages.len(), *id))
            .map(|(_, h)| h.key.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sillar_url::Site;

    /// Un documento de la red bajo un archivo: cada archivo, su proceso, tambien el de sus hilos
    /// compartidos; el sitio de arriba de un archivo es opaco y dos de ellos se escriben igual.
    #[test]
    fn what_the_web_runs_under_a_file_has_a_process_of_that_file() {
        let under = |top: &str, file: Option<&str>| {
            let url = Url::parse("https://a.example/hilo.js").unwrap();
            let top = Url::parse(top).unwrap();
            let ctx = DocContext {
                origin: url.origin(),
                url,
                top_site: Site::from_url(&top),
                top_origin: top.origin(),
                address_space: sillar_net::AddressSpace::Public,
                isolation: Default::default(),
                policy: Default::default(),
                sandbox: 0,
                local: None,
                top_file: file.map(Into::into),
            };
            let mut scripts = crate::network::scripts::ScriptPolicy::default();
            scripts.service_workers = true;
            let client = sillar_net::Client::new(sillar_net::Config { incognito: true, ..Default::default() }).unwrap();
            let net = crate::host::NetContext { client, storage: std::sync::Arc::new(crate::storage::LocalStorage::new()), incognito: false };
            let sillar_protocol::ToRenderer::ScriptContext { features, .. } = scripts.context(1, 1, &ctx, &net, String::new(), 1) else {
                panic!("otro mensaje")
            };
            (SiteKey::under(&ctx, false), features & sillar_protocol::frame_features::SERVICE_WORKERS != 0)
        };
        let (a, workers) = under("file:///c:/a.html", Some("file:///C:/a.html"));
        let (b, _) = under("file:///c:/b.html", Some("file:///C:/b.html"));
        assert_ne!(a, b);
        assert_eq!(a.within.as_deref(), Some("file:///C:/a.html"));
        // Bajo un archivo no se registran service workers, asi que no se ofrecen.
        assert!(!workers);
        assert!(under("https://a.example/", None).1);
    }
}
