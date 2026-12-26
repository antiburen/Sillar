//! Navegar a `about:blank` desde un documento: el nuevo hereda de quien lo pide su origen, su
//! URL base, sus politicas de contenido y su aislamiento (HTML, "initiator origin" y "policy
//! container"). Todo sale de lo que el navegador tiene apuntado de ese documento; el renderer
//! solo dice «ve a `about:blank`», y sin estos datos (lo escribe el usuario, se restaura una
//! sesion) el documento es de un origen opaco.

use std::sync::Arc;

use rsm_net::isolation::{Coop, Isolation};
use rsm_protocol::sandbox;
use rsm_url::{Origin, Url};

use crate::host::{Processes, SiteKey};
use rsm_protocol::PageId;

/// Lo que un `about:blank` hereda de quien lo pidio.
#[derive(Debug)]
pub struct Inherited {
    origin: Origin,
    base: Url,
    csp: Vec<String>,
    isolation: Isolation,
    /// La politica de apertura de su pestana, si el documento es del origen de ella.
    opener_policy: Option<(Coop, bool)>,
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
        self.base.as_str().len() + self.csp.iter().map(String::len).sum::<usize>()
    }

    pub(crate) fn base(&self) -> &Url {
        &self.base
    }

    pub(crate) fn isolation(&self) -> Isolation {
        self.isolation
    }

    pub(crate) fn opener_policy(&self) -> Option<(Coop, bool)> {
        self.opener_policy
    }

    pub(crate) fn secure(&self) -> bool {
        self.base.origin().is_potentially_trustworthy()
    }

    /// La respuesta sin red, con las politicas heredadas como cabeceras suyas.
    pub(crate) fn response(&self, head: &rsm_net::ResponseHead) -> rsm_net::ResponseHead {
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
        let base = match &p.inherited {
            Some(i) => i.base().clone(),
            None => self.referrer_source(page)?,
        };
        let top = self.top_of(page);
        let beside_top = self.pages.get(&top).and_then(|t| t.ctx.as_ref()).is_some_and(|t| t.origin.same_origin(&ctx.origin));
        Some(Arc::new(Inherited {
            origin: ctx.origin.clone(),
            base,
            csp: p.tree.policies(),
            isolation: ctx.isolation,
            opener_policy: self.opener_policy(top).filter(|_| beside_top),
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
        let url = Url::parse(&origin.serialize()).or_else(|_| Url::parse("about:blank")).expect("about:blank es valida");
        let mut key = SiteKey::for_url(&url, incognito);
        if inherited.isolation.cluster {
            key = key.isolate(origin, None);
        }
        let from_csp = sandbox::from_csp(inherited.csp.iter().map(String::as_str));
        key.sandboxed = !sandbox::allows(sandbox::inherit(self.tab_flags(tab), from_csp), sandbox::SAME_ORIGIN);
        key
    }
}
