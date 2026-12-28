//! El cliente aparte: sin perfil, cookies, cache, `Referer`, `Accept-Language` ni Client Hints,
//! `User-Agent: SillarUpdate`, solo HTTPS y sin conexiones compartidas con la navegacion. La
//! direccion no lleva parametros nuestros y nada dice la version ni el sistema.

use sillar_net::{Client, Config, CredentialsMode, Event, Fetch, RedirectMode, Request, ResponseHead};
use sillar_url::Url;
use std::time::{Duration, Instant};

pub(crate) const USER_AGENT: &str = "SillarUpdate";
/// Redirecciones como mucho (las descargas de GitHub dan una o dos).
pub(crate) const MAX_HOPS: usize = 5;

/// Un cliente nuevo, solo para una consulta o una descarga. `own_tls13`: el TLS propio, que es el que
/// admite las raices de las pruebas; fuera de ellas, el del sistema como al navegar. `total`: el
/// plazo entero, si lo hay; `max_body`: el tope absoluto de lo que se admite.
pub(crate) fn client(own_tls13: bool, timeout: Duration, total: Option<Duration>, max_body: u64) -> Option<Client> {
    Client::new(Config {
        user_agent: USER_AGENT.into(),
        client_hints: None,
        accept_language: String::new(),
        incognito: true,
        profile_dir: None,
        max_workers: 4,
        max_queued: 4,
        max_connections_per_host: 2,
        max_idle_connections: 0,
        response_timeout: timeout,
        read_timeout: timeout,
        total_timeout: total,
        max_body_bytes: max_body,
        memory_cache_bytes: 0,
        disk_cache_bytes: 0,
        max_ws_held: 0,
        own_tls13,
        // Sin esto el servidor podria unir la consulta con la navegacion por la sesion TLS.
        tls_apart: true,
        ..Config::default()
    })
    .ok()
}

/// La respuesta de `url`, con su cabecera. Las redirecciones se siguen aqui, una a una: cada salto,
/// por HTTPS y a la red publica, y con las cabeceras de `headers`. `next` espera el suceso
/// siguiente; `None` es que se deja.
pub(crate) fn follow(
    client: &Client,
    url: &str,
    headers: &[(&str, &str)],
    next: &mut dyn FnMut(&mut Fetch) -> Option<Event>,
) -> Option<(Fetch, Box<ResponseHead>)> {
    let mut url = Url::parse(url).ok()?;
    for _ in 0..=MAX_HOPS {
        if url.scheme() != "https" || url.has_credentials() {
            return None;
        }
        #[cfg(not(feature = "ensayo"))]
        let sent = url.clone();
        #[cfg(feature = "ensayo")]
        let sent = crate::rehearsal::plain(&url);
        let mut request = Request::get(sent.clone());
        request.credentials = CredentialsMode::Omit;
        // El unico que va por HTTP es el servidor del ensayo, en este equipo.
        #[cfg(feature = "ensayo")]
        {
            request.allow_local_network = sent.scheme() == "http";
        }
        request.redirect = RedirectMode::Manual;
        // Con el origen del propio salto como quien pide, la red no lo deja ir a una direccion
        // de la red local o de este equipo.
        request.initiator = Some(sent.origin());
        for (name, value) in headers {
            request.headers.set(name, value);
        }
        let mut fetch = client.fetch(request);
        let Event::Head(head) = next(&mut fetch)? else { return None };
        if !matches!(head.status, 301 | 302 | 303 | 307 | 308) {
            return Some((fetch, head));
        }
        url = url.join(head.headers.get("location")?).ok()?;
    }
    None
}

/// Lo que hay en `url`: un 200 de como mucho [`sillar_update::MAX_SIGNED`] bytes, entero antes de
/// `timeout`.
pub(crate) fn get(client: &Client, url: &str, timeout: Duration) -> Option<Vec<u8>> {
    let end = Instant::now().checked_add(timeout)?;
    let mut next = |fetch: &mut Fetch| fetch.recv_timeout(end.checked_duration_since(Instant::now())?).ok()?;
    let (mut fetch, head) = follow(client, url, &[], &mut next)?;
    if head.status != 200 || head.content_length.is_some_and(|n| n > sillar_update::MAX_SIGNED as u64) {
        return None;
    }
    let mut body = Vec::new();
    loop {
        match next(&mut fetch)? {
            Event::Data(data) => {
                if body.len() + data.len() > sillar_update::MAX_SIGNED {
                    return None;
                }
                body.extend_from_slice(&data);
            }
            Event::Head(_) | Event::Progress { .. } => {}
            Event::Done { .. } => return Some(body),
            Event::Error(_) => return None,
        }
    }
}
