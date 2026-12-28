//! Navegar a `about:blank` desde un documento: el nuevo hereda de quien lo pide su origen, su
//! URL base, sus politicas de contenido y su aislamiento (HTML, "initiator origin" y "policy
//! container"). Todo sale de lo que el navegador tiene apuntado de ese documento; el renderer
//! solo dice «ve a `about:blank`», y sin estos datos (lo escribe el usuario, se restaura una
//! sesion) el documento es de un origen opaco.

use std::sync::Arc;

use sillar_net::AddressSpace;
use sillar_net::isolation::{Coop, Isolation};
use sillar_protocol::sandbox;
use sillar_url::{Origin, Site, Url};

use crate::host::{Processes, SiteKey};
use sillar_protocol::PageId;

/// Lo que un `about:blank` hereda de quien lo pidio.
#[derive(Debug)]
pub struct Inherited {
    origin: Origin,
    /// La URL base de quien lo pide, como la dice su renderer (su `<base href>` cuenta). Solo
    /// resuelve direcciones: no decide nada.
    base: Url,
    /// La direccion que el navegador tiene apuntada de quien lo pide (la de quien escribio un
    /// documento sin la suya): de ella salen el contexto seguro y el `referrer`.
    source: Url,
    address_space: AddressSpace,
    /// El proceso de quien lo pide: en el va el que carga un marco que se navega a si mismo.
    process: SiteKey,
    csp: Vec<String>,
    isolation: Isolation,
    /// La politica de apertura de su pestana, si el documento es del origen de ella.
    opener_policy: Option<(Coop, bool)>,
    /// Lo que quien lo pide puede leer del disco.
    local: Option<crate::LocalDoc>,
}

impl Inherited {
    /// `about:blank`, con o sin consulta y fragmento.
    pub fn is_blank(url: &Url) -> bool {
        url.scheme() == "about" && url.path() == "blank"
    }

    pub fn origin(&self) -> &Origin {
        &self.origin
    }

    /// Lo que ocupa lo guardado.
    pub fn size(&self) -> usize {
        self.base.as_str().len() + self.source.as_str().len() + self.csp.iter().map(String::len).sum::<usize>()
    }

    /// La URL base con la que resuelve sus direcciones.
    pub fn base(&self) -> &Url {
        &self.base
    }

    pub(crate) fn local(&self) -> Option<&crate::LocalDoc> {
        self.local.as_ref()
    }

    pub(crate) fn source(&self) -> &Url {
        &self.source
    }

    pub(crate) fn address_space(&self) -> AddressSpace {
        self.address_space
    }

    pub(crate) fn process(&self) -> &SiteKey {
        &self.process
    }

    pub(crate) fn csp(&self) -> &[String] {
        &self.csp
    }

    /// La pagina de clave `key` puede cargarlo: la de su sitio (una de sitio opaco, si su origen
    /// lo es). Quien la elige es quien llama; esto no se fia de el.
    pub(crate) fn may_load_in(&self, key: &SiteKey) -> bool {
        match Url::parse(&self.origin.serialize()) {
            Ok(u) if !self.origin.is_opaque() => Site::from_url(&u).serialize() == key.site,
            _ => key.site.starts_with("opaco:"),
        }
    }

    pub(crate) fn isolation(&self) -> Isolation {
        self.isolation
    }

    pub(crate) fn opener_policy(&self) -> Option<(Coop, bool)> {
        self.opener_policy
    }

    /// Contexto seguro: el de quien lo pide.
    pub fn secure(&self) -> bool {
        self.source.origin().is_potentially_trustworthy()
    }

    /// La respuesta sin red, con las politicas heredadas como cabeceras suyas.
    pub(crate) fn response(&self, head: &sillar_net::ResponseHead) -> sillar_net::ResponseHead {
        let mut head = head.clone();
        for (name, value) in crate::csp::inherited_headers(&self.csp) {
            head.headers.append(&name, &value);
        }
        head
    }
}

impl Processes {
    /// Lo que hereda un `about:blank` que pide el documento de `page`, segun sus registros.
    pub(crate) fn inheritance(&self, page: PageId) -> Option<Arc<Inherited>> {
        let p = self.pages.get(&page)?;
        let ctx = p.ctx.as_ref()?;
        let source = match &p.inherited {
            Some(i) => i.source().clone(),
            None => self.referrer_source(page)?,
        };
        let base = p.tree.base.clone().or_else(|| p.inherited.as_ref().map(|i| i.base().clone())).unwrap_or_else(|| source.clone());
        let top = self.top_of(page);
        let beside_top = self.pages.get(&top).and_then(|t| t.ctx.as_ref()).is_some_and(|t| t.origin.same_origin(&ctx.origin));
        Some(Arc::new(Inherited {
            origin: ctx.origin.clone(),
            base,
            source,
            address_space: ctx.address_space,
            process: self.page_key(page)?.clone(),
            csp: p.tree.policies(),
            isolation: ctx.isolation,
            opener_policy: self.opener_policy(top).filter(|_| beside_top),
            local: ctx.lent_local(),
        }))
    }

    /// El proximo documento de `page`, si es un `about:blank`, hereda esto.
    pub fn set_inherited(&mut self, page: PageId, inherited: Option<Arc<Inherited>>) {
        if let Some(p) = self.pages.get_mut(&page) {
            p.next_inherited = inherited;
        }
    }

    /// El proceso de un `about:blank` de la pestana `tab`: el del origen que hereda.
    pub fn inherited_document_key(&self, tab: u64, inherited: &Inherited, incognito: bool) -> SiteKey {
        let origin = &inherited.origin;
        // Lo que escribe un documento del disco lee de el: su proceso lleva la misma marca.
        let written_by = if inherited.local.is_some() { "file:///".into() } else { origin.serialize() };
        let url = Url::parse(&written_by).or_else(|_| Url::parse("about:blank")).expect("about:blank es valida");
        let mut key = SiteKey::for_url(&url, incognito);
        if inherited.isolation.cluster {
            key = key.isolate(origin, None);
        }
        let from_csp = sandbox::from_csp(inherited.csp.iter().map(String::as_str));
        key.sandboxed = !sandbox::allows(sandbox::inherit(self.tab_flags(tab), from_csp), sandbox::SAME_ORIGIN);
        key
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La ventana `about:blank` que abre un documento del disco lee de el: su proceso lleva la marca
    /// de los del disco, y la de la red no.
    #[test]
    fn the_blank_window_of_a_file_has_the_process_mark_of_a_file() {
        let procs = Processes::new(crate::host::HostConfig::default(), Arc::new(crate::host::fonts::FontShare::system()), Arc::new(|| {}));
        let dir = std::env::temp_dir().join(format!("sillar-host-blanco-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.html"), b"x").unwrap();
        let file = Url::parse(&format!("file:///{}", dir.join("a.html").display().to_string().replace('\\', "/"))).unwrap();
        let written = |url: &Url, local: Option<crate::LocalDoc>| Inherited {
            origin: url.origin(),
            base: url.clone(),
            source: url.clone(),
            address_space: sillar_net::AddressSpace::Local,
            process: SiteKey::for_url(url, false),
            csp: Vec::new(),
            isolation: Default::default(),
            opener_policy: None,
            local,
        };
        let places = Arc::new(sillar_fsaccess::Places::from_env(|_| None, &[], &[]));
        let disk = crate::LocalDoc::loaded(places, Default::default(), &file, None).expect("la temporal es un disco");
        assert!(procs.inherited_document_key(1, &written(&file, Some(disk)), false).is_local());
        let web = Url::parse("https://a.example/").unwrap();
        assert!(!procs.inherited_document_key(1, &written(&web, None), false).is_local());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
