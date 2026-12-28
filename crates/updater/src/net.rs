//! El cliente aparte: sin perfil, cookies, cache, `Referer`, `Accept-Language` ni Client Hints,
//! `User-Agent: SillarUpdate`, solo HTTPS y sin conexiones compartidas con la navegacion. La
//! direccion no lleva parametros nuestros y nada dice la version ni el sistema.

use sillar_net::{Client, Config, CredentialsMode, Event, RedirectMode, Request};
use sillar_url::Url;
use std::time::{Duration, Instant};

pub(crate) const USER_AGENT: &str = "SillarUpdate";
/// Redirecciones como mucho (las descargas de GitHub dan una o dos).
pub(crate) const MAX_HOPS: usize = 5;

/// Un cliente nuevo, solo para una consulta. `own_tls13`: el TLS propio, que es el que admite las
/// raices de las pruebas; fuera de ellas, el del sistema como al navegar.
pub(crate) fn client(own_tls13: bool, timeout: Duration) -> Option<Client> {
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
        total_timeout: Some(timeout),
        max_body_bytes: sillar_update::MAX_SIGNED as u64,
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

/// Lo que hay en `url`: un 200 de como mucho [`sillar_update::MAX_SIGNED`] bytes, entero antes de
/// `timeout`. Las redirecciones se siguen aqui, una a una: cada salto, por HTTPS y a la red publica.
pub(crate) fn get(client: &Client, url: &str, timeout: Duration) -> Option<Vec<u8>> {
    let end = Instant::now().checked_add(timeout)?;
    let mut url = Url::parse(url).ok()?;
    for _ in 0..=MAX_HOPS {
        if url.scheme() != "https" || url.has_credentials() {
            return None;
        }
        let mut request = Request::get(url.clone());
        request.credentials = CredentialsMode::Omit;
        request.redirect = RedirectMode::Manual;
        // Con el origen del propio salto como quien pide, la red no lo deja ir a una direccion
        // de la red local o de este equipo.
        request.initiator = Some(url.origin());
        let mut fetch = client.fetch(request);
        let mut body = Vec::new();
        url = loop {
            let left = end.checked_duration_since(Instant::now())?;
            match fetch.recv_timeout(left).ok()?? {
                Event::Head(head) => match head.status {
                    200 if head.content_length.is_none_or(|n| n <= sillar_update::MAX_SIGNED as u64) => {}
                    301 | 302 | 303 | 307 | 308 => break url.join(head.headers.get("location")?).ok()?,
                    _ => return None,
                },
                Event::Data(data) => {
                    if body.len() + data.len() > sillar_update::MAX_SIGNED {
                        return None;
                    }
                    body.extend_from_slice(&data);
                }
                Event::Progress { .. } => {}
                Event::Done { .. } => return Some(body),
                Event::Error(_) => return None,
            }
        };
    }
    None
}
