//! `preconnect` y `dns-prefetch` que pide un documento, con `<link>` o con la cabecera `Link`: se
//! prepara la conexion con las reglas de una peticion suya (particion, red local, HSTS, contenido
//! mixto) y con tope por documento. El navegador no se adelanta a ningun origen por su cuenta.
//!
//! Como en Chrome, la `Content-Security-Policy` no los limita: no piden nada.

use super::{DocContext, broker};
use sillar_net::{Client, Preconnect, ResponseHead};
use sillar_protocol as p;
use sillar_url::Url;
use std::collections::HashSet;

/// Origenes distintos a los que un documento puede abrir conexion, y resolver.
const MAX_PRECONNECTS: usize = 8;
const MAX_DNS_PREFETCHES: usize = 16;

/// Lo ya preparado para el documento actual de una pagina. Al soltarlo (otro documento, o la pagina
/// se cierra) se corta lo que siga en curso.
#[derive(Default)]
pub(crate) struct Hints {
    connect: HashSet<(String, bool)>,
    resolve: HashSet<(String, bool)>,
    running: Vec<Preconnect>,
}

impl Hints {
    /// Prepara la conexion con el origen de `url` para el documento de `ctx`, si es nuevo y cabe.
    /// `anonymous` (`crossorigin`): la de las peticiones CORS sin credenciales a otro origen.
    pub(crate) fn prepare(&mut self, client: &Client, ctx: &DocContext, url: &str, dns_only: bool, anonymous: bool) {
        let Ok(url) = Url::parse(url) else { return };
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        let origin = url.origin().serialize();
        let (set, max) = if dns_only { (&mut self.resolve, MAX_DNS_PREFETCHES) } else { (&mut self.connect, MAX_PRECONNECTS) };
        if set.len() >= max || !set.insert((origin.clone(), anonymous)) {
            return;
        }
        // Las reglas de credenciales son las de la peticion que usaria la conexion.
        let (mode, credentials) =
            if anonymous { (p::RequestMode::Cors, p::Credentials::SameOrigin) } else { (p::RequestMode::NoCors, p::Credentials::Include) };
        let Ok(request) = broker::build_request(
            ctx,
            &format!("{origin}/"),
            "GET",
            &[],
            None,
            p::Destination::Empty,
            mode,
            credentials,
            p::CacheMode::Default,
            p::RedirectMode::Follow,
            p::ReferrerPolicy::Default,
        ) else {
            return;
        };
        // No se espera: la peticion de verdad usara la conexion si ya esta.
        self.running.retain(|p| !p.is_done());
        self.running.push(client.preconnect(request, dns_only));
    }

    /// Lo que piden las cabeceras `Link` de la respuesta del documento, sin esperar a que el
    /// renderer lo lea.
    pub(crate) fn prepare_from_headers(&mut self, client: &Client, ctx: &DocContext, head: &ResponseHead) {
        for value in head.headers.get_all("link") {
            for link in sillar_html::link_header::links(value) {
                let Some(rel) = link.param("rel") else { continue };
                let (target, crossorigin) = (link.target, link.param("crossorigin"));
                let has = |w: &str| rel.split_ascii_whitespace().any(|r| r.eq_ignore_ascii_case(w));
                let dns_only = !has("preconnect");
                if (!dns_only || has("dns-prefetch"))
                    && let Ok(url) = ctx.url.join(target)
                {
                    let anonymous = !dns_only && crossorigin.is_some_and(|v| !v.eq_ignore_ascii_case("use-credentials"));
                    self.prepare(client, ctx, url.as_str(), dns_only, anonymous);
                }
            }
        }
    }
}
