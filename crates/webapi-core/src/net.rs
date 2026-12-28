//! Red: lo que el nucleo guarda de `fetch`, `Request`, `Response`, `Headers` y `XMLHttpRequest`
//! (los datos de sus objetos y las peticiones en curso) y la lectura de `data:` y `blob:`. El
//! comportamiento es de `sillar-webapi-net`, al que el nucleo llama por sus enganches (`areas`).

use crate::cx::{Cx, Res};
use crate::host::{Priority, RequestId};
use sillar_js::{Rooted, Runtime};
use sillar_url::Url;
use std::collections::HashMap;

// ---- cabeceras ----

#[derive(Clone, Copy, PartialEq, Eq)]
#[doc(hidden)] // interno de sillar-webapi
pub enum Guard {
    None,
    Request,
    NoCors,
    Response,
    Immutable,
}

#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub struct HeadersData {
    pub list: Vec<(String, String)>,
    pub guard: Guard,
}

const FORBIDDEN_REQUEST: &[&str] = &[
    "accept-charset",
    "accept-encoding",
    "access-control-request-headers",
    "access-control-request-method",
    "connection",
    "content-length",
    "cookie",
    "cookie2",
    "date",
    "dnt",
    "expect",
    "host",
    "keep-alive",
    "origin",
    "referer",
    "set-cookie",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "via",
];
#[doc(hidden)] // interno de sillar-webapi
pub fn forbidden_request_header(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    FORBIDDEN_REQUEST.contains(&n.as_str()) || n.starts_with("proxy-") || n.starts_with("sec-")
}
/// Las cabeceras que cambian el metodo estan prohibidas solo si piden uno prohibido (Fetch,
/// «forbidden request-header»).
fn forbidden_override(name: &str, value: &str) -> bool {
    if !["x-http-method", "x-http-method-override", "x-method-override"].iter().any(|n| name.eq_ignore_ascii_case(n)) {
        return false;
    }
    let mut quoted = false;
    let mut methods = value.split(|c| {
        quoted ^= c == '"';
        c == ',' && !quoted
    });
    methods.any(|m| ["connect", "trace", "track"].iter().any(|f| m.trim_matches([' ', '\t']).eq_ignore_ascii_case(f)))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}
fn normalize_value(v: &str) -> String {
    v.trim_matches(|c| c == ' ' || c == '\t' || c == '\n' || c == '\r').to_string()
}
fn valid_value(v: &str) -> bool {
    !v.contains(['\0', '\n', '\r'])
}
/// "No-CORS-safelisted request-header" (Fetch): el nombre, el valor (128 bytes como mucho) y sus
/// bytes.
fn no_cors_safe(name: &str, value: &str) -> bool {
    let unsafe_byte = |b: u8| b < 0x20 && b != b'\t' || b"\"():<>?@[\\]{}\x7f".contains(&b);
    value.len() <= 128
        && match name.to_ascii_lowercase().as_str() {
            "accept" => !value.bytes().any(unsafe_byte),
            "accept-language" | "content-language" => value.bytes().all(|b| b.is_ascii_alphanumeric() || b" *,-.;=".contains(&b)),
            "content-type" => {
                let essence = value.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                !value.bytes().any(unsafe_byte) && matches!(essence.as_str(), "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain")
            }
            _ => false,
        }
}

impl HeadersData {
    fn check(&self, name: &str, value: &str) -> Result<bool, &'static str> {
        if !valid_name(name) {
            return Err("Invalid name");
        }
        // Son `ByteString` (Web IDL): nada por encima de U+00FF.
        if !valid_value(value) || value.chars().any(|c| c > '\u{ff}') {
            return Err("Invalid value");
        }
        match self.guard {
            Guard::Immutable => Err("Headers are immutable"),
            Guard::Request if forbidden_request_header(name) || forbidden_override(name, value) => Ok(false),
            Guard::Response if name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2") => Ok(false),
            _ => Ok(true),
        }
    }
    pub fn append(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        let value = normalize_value(value);
        if self.check(name, &value)? && self.list.len() < 1 << 12 {
            // Con `no-cors` cuenta lo que quedaria: lo que ya habia y lo nuevo.
            if self.guard == Guard::NoCors && !no_cors_safe(name, &self.get(name).map_or_else(|| value.clone(), |old| format!("{old}, {value}"))) {
                return Ok(());
            }
            self.list.push((name.to_ascii_lowercase(), value));
            self.drop_privileged();
        }
        Ok(())
    }
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), &'static str> {
        let value = normalize_value(value);
        if !self.check(name, &value)? || self.guard == Guard::NoCors && !no_cors_safe(name, &value) {
            return Ok(());
        }
        let n = name.to_ascii_lowercase();
        match self.list.iter().position(|x| x.0 == n) {
            Some(i) => {
                self.list[i].1 = value;
                let mut j = i + 1;
                while j < self.list.len() {
                    if self.list[j].0 == n {
                        self.list.remove(j);
                    } else {
                        j += 1;
                    }
                }
            }
            None => self.list.push((n, value)),
        }
        self.drop_privileged();
        Ok(())
    }
    /// `delete()`: con `no-cors` solo se quitan las que la pagina podria poner, y `Range`.
    pub fn delete(&mut self, name: &str) -> Result<(), &'static str> {
        let n = name.to_ascii_lowercase();
        match self.guard {
            Guard::Immutable => return Err("Headers are immutable"),
            Guard::Request if forbidden_request_header(&n) => return Ok(()),
            Guard::NoCors if !matches!(n.as_str(), "accept" | "accept-language" | "content-language" | "content-type" | "range") => return Ok(()),
            _ => {}
        }
        self.list.retain(|x| x.0 != n);
        self.drop_privileged();
        Ok(())
    }
    /// "Remove privileged no-CORS request-headers": `Range` no sobrevive a un cambio con `no-cors`.
    fn drop_privileged(&mut self) {
        if self.guard == Guard::NoCors {
            self.list.retain(|x| x.0 != "range");
        }
    }
    pub fn get(&self, name: &str) -> Option<String> {
        let n = name.to_ascii_lowercase();
        let v: Vec<&str> = self.list.iter().filter(|x| x.0 == n).map(|x| x.1.as_str()).collect();
        if v.is_empty() { None } else { Some(v.join(", ")) }
    }
    /// Lista ordenada y combinada (la que ve la iteracion).
    pub fn sorted(&self) -> Vec<(String, String)> {
        let mut names: Vec<&String> = self.list.iter().map(|x| &x.0).collect();
        names.sort();
        names.dedup();
        let mut out = Vec::new();
        for n in names {
            if n == "set-cookie" {
                for x in self.list.iter().filter(|x| x.0 == *n) {
                    out.push((n.clone(), x.1.clone()));
                }
            } else if let Some(v) = self.get(n) {
                out.push((n.clone(), v));
            }
        }
        out
    }
}

// ---- cuerpos ----

#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub enum Body {
    None,
    Bytes(sillar_webapi_host::files::BlobBytes),
    /// Llega por la red con este id.
    Pending,
    Failed,
}

#[doc(hidden)] // interno de sillar-webapi
pub struct RequestData {
    pub url: String,
    pub method: String,
    pub mode: String,
    pub credentials: String,
    pub cache: String,
    pub redirect: String,
    pub referrer: String,
    pub referrer_policy: String,
    pub integrity: String,
    /// Solo lo tiene el que llega en un evento `fetch`.
    pub destination: String,
    pub keepalive: bool,
    pub priority: Priority,
    pub body: Body,
    pub used: bool,
}
#[doc(hidden)] // interno de sillar-webapi
pub struct ResponseData {
    pub status: u16,
    pub status_text: String,
    pub ty: String,
    pub url: String,
    pub redirected: bool,
    pub body: Body,
    pub used: bool,
    /// Bytes recibidos mientras el cuerpo llega, en bloques.
    pub partial: Vec<Vec<u8>>,
}

/// Ranura oculta de una `Response` opaca: los nombres, separados por comas, de las marcas que le
/// puso el navegador (`sillar_cache_wire::MARK_EMBEDDABLE`). Cache Storage las guarda con ella.
#[doc(hidden)] // interno de sillar-webapi
pub const SLOT_MARKS: &str = "marks";
/// Ranura oculta de una `Response` CORS: las cabeceras que sus scripts no pueden leer y que aun
/// hacen falta, una por linea (`nombre:valor`, con el nombre aun con [`HIDDEN_PREFIX`]).
#[doc(hidden)] // interno de sillar-webapi
pub const SLOT_HIDDEN: &str = "hiddenHeaders";

/// El de `sillar_cache_wire::HIDDEN_PREFIX`: con ese nombre aparta el navegador las cabeceras de una
/// respuesta CORS que no pueden verse.
#[doc(hidden)] // interno de sillar-webapi
pub const HIDDEN_PREFIX: &str = "sillar-hidden-";

/// Las cabeceras de una respuesta de tipo `ty`, con los nombres en minusculas: las que ven sus
/// scripts y, si es CORS, las apartadas.
#[doc(hidden)] // interno de sillar-webapi
#[allow(clippy::type_complexity)]
pub fn split_hidden<'a>(ty: &str, headers: impl IntoIterator<Item = &'a (String, String)>) -> (Vec<(String, String)>, Vec<(String, String)>) {
    let lower = headers.into_iter().map(|(n, v)| (n.to_ascii_lowercase(), v.clone()));
    lower.partition(|(n, _)| ty != "cors" || !n.starts_with(HIDDEN_PREFIX))
}

/// Las apartadas, como van en [`SLOT_HIDDEN`].
#[doc(hidden)] // interno de sillar-webapi
pub fn join_hidden(hidden: &[(String, String)]) -> String {
    hidden.iter().map(|(n, v)| format!("{n}:{v}")).collect::<Vec<_>>().join("\n")
}

/// Peticion de red en curso.
#[doc(hidden)] // interno de sillar-webapi
pub struct Inflight {
    pub promise: Option<Rooted>,
    pub response: Option<Rooted>,
    pub xhr: Option<Rooted>,
    pub signal: Option<Rooted>,
    /// Copias de `response` hechas con `clone()` mientras llegaba el cuerpo: reciben lo mismo.
    pub clones: Vec<Rooted>,
    /// URL pedida (para el aviso de una redireccion negada por la CSP).
    pub url: String,
    /// La promesa se cumple con la respuesta en una caja ([`fetch_boxed`]).
    pub boxed: bool,
    /// Pedida con `keepalive`: los bytes de su cuerpo (ver [`NetState::keepalive_fits`]).
    pub keepalive: usize,
    /// Pedida con `keepalive` (tambien sin cuerpo): sigue aunque su documento se vaya.
    pub kept: bool,
    /// Del cuerpo de un `fetch()`: lo que ha llegado y lo que ya se dio por consumido
    /// ([`Host::net_read`]).
    pub received: usize,
    pub acked: usize,
    /// Se pidio con `HEAD` o `CONNECT`: su respuesta no tiene cuerpo.
    pub head: bool,
    /// Pedida con `integrity`: sin cuerpo que comprobar es un error de red.
    pub integrity: bool,
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct NetState {
    pub inflight: HashMap<RequestId, Inflight>,
    /// Lectores de cuerpos pendientes: (respuesta, promesa, forma).
    pub waiters: Vec<(Rooted, Rooted, u8)>,
    /// Ultimas balizas (`sendBeacon`) enviadas: nadie espera su respuesta, pero una redireccion
    /// negada por la CSP se avisa igual.
    pub beacons: std::collections::VecDeque<(RequestId, usize)>,
    /// Peticiones abandonadas con `window.stop()`: un `EventSource` que cae por eso no reintenta.
    pub stops: u32,
    /// Opacas cuyo cuerpo aun esta llegando al navegador.
    pub parking: Vec<Parking>,
}

/// Una opaca que el navegador aun no tiene entera (ver [`NetState::parking`]).
#[doc(hidden)] // interno de sillar-webapi
pub struct Parking {
    pub id: RequestId,
    /// La marca de la respuesta que la numera.
    pub mark: String,
    /// Promesas de quien la quiere guardar: se cumplen con si esta entera.
    pub waiters: Vec<Rooted>,
}

/// Balizas que se recuerdan para avisar de sus redirecciones negadas.
#[doc(hidden)] // interno de sillar-webapi
pub const MAX_BEACONS: usize = 64;
/// Bytes de cuerpo que un documento tiene en vuelo con `keepalive` (Fetch y Chrome).
pub(crate) const MAX_KEEPALIVE_BYTES: usize = 64 << 10;

impl NetState {
    /// Caben `n` bytes mas de cuerpo con `keepalive`, entre `fetch` y `sendBeacon`.
    pub fn keepalive_fits(&self, n: usize) -> bool {
        let fetches: usize = self.inflight.values().map(|i| i.keepalive).sum();
        let beacons: usize = self.beacons.iter().map(|b| b.1).sum();
        fetches + beacons + n <= MAX_KEEPALIVE_BYTES
    }
}

/// Error de red por CSP. El mensaje lo distingue `EventSource`, que entonces cierra en vez de
/// reintentar (como los navegadores).
#[doc(hidden)] // para sillar-webapi-ws
pub const CSP_FETCH_ERROR: &str = "Failed to fetch: refused by the Content Security Policy (connect-src).";
/// La respuesta de una URL `blob:` o `data:` a una peticion (Fetch, "scheme fetch"): estado,
/// cabeceras y cuerpo. A `blob:` se le puede pedir un tramo con `Range`; uno que no se entienda o
/// que empiece pasado el final es un error de red (`None`).
#[doc(hidden)] // interno de sillar-webapi
pub fn scheme_response(cx: &Cx, rt: &mut Runtime, url: &Url, range: Option<&str>) -> Res<Option<SchemeResponse>> {
    let Some((mut bytes, mime)) = local_response(cx, rt, url)? else { return Ok(None) };
    let mut made = SchemeResponse { status: 200, status_text: "OK", headers: vec![("content-type".into(), mime)], bytes: Vec::new() };
    if url.scheme() == "blob" {
        if let Some(range) = range {
            let total = bytes.len() as u64;
            let Some((start, end)) = single_range(range, total) else { return Ok(None) };
            bytes.truncate(end as usize + 1);
            bytes.drain(..start as usize);
            made.headers.push(("content-range".into(), format!("bytes {start}-{end}/{total}")));
            (made.status, made.status_text) = (206, "Partial Content");
        }
        made.headers.insert(0, ("content-length".into(), bytes.len().to_string()));
    }
    made.bytes = bytes;
    Ok(Some(made))
}

#[doc(hidden)] // interno de sillar-webapi
pub struct SchemeResponse {
    pub status: u16,
    pub status_text: &'static str,
    pub headers: Vec<(String, String)>,
    pub bytes: Vec<u8>,
}

/// "Parse a single range header value" (Fetch) y los limites que pone `blob:` sobre `total`
/// bytes: el primero y el ultimo que se entregan.
fn single_range(value: &str, total: u64) -> Option<(u64, u64)> {
    let space = |c: char| c == ' ' || c == '\t';
    let rest = value.strip_prefix("bytes")?.trim_start_matches(space).strip_prefix('=')?.trim_start_matches(space);
    let number = |s: &str| (!s.is_empty()).then(|| s.parse::<u64>().unwrap_or(u64::MAX));
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (first, rest) = rest.split_at(digits);
    let last = rest.trim_start_matches(space).strip_prefix('-')?.trim_start_matches(space);
    if !last.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (start, end) = match (number(first), number(last)) {
        // Los ultimos `n` bytes.
        (None, Some(n)) if n > 0 => (total.saturating_sub(n), total.saturating_sub(1)),
        (Some(a), b) if a < total && b.is_none_or(|b| a <= b) => (a, b.map_or(total - 1, |b| b.min(total - 1))),
        _ => return None,
    };
    (total > 0).then_some((start, end))
}

#[doc(hidden)] // interno de sillar-webapi
pub fn local_response(cx: &Cx, rt: &mut Runtime, url: &Url) -> Res<Option<(Vec<u8>, String)>> {
    match url.scheme() {
        "data" => {
            // El fragmento no es parte de los datos.
            let s = url.as_str()[5..].split('#').next().unwrap_or_default().to_string();
            let Some((meta, data)) = s.split_once(',') else { return Ok(None) };
            let (mime, b64) = sillar_url::mime::data_type(meta);
            let raw = sillar_url::percent::percent_decode(data.as_bytes());
            let bytes = if b64 {
                match crate::window_api::base64_decode(&String::from_utf8_lossy(&raw)) {
                    Some(b) => b,
                    None => return Ok(None),
                }
            } else {
                raw
            };
            Ok(Some((bytes, mime)))
        }
        "blob" => Ok(crate::data::resolve_blob_url(cx, url.as_str()).map(|(t, b)| (b.to_vec(), t))),
        _ => {
            let _ = rt;
            Ok(None)
        }
    }
}

// ---- XMLHttpRequest ----

#[doc(hidden)] // interno de sillar-webapi
pub struct XhrData {
    pub state: u8,
    pub method: String,
    pub url: String,
    pub headers: HeadersData,
    pub send_flag: bool,
    pub status: u16,
    pub status_text: String,
    pub response_url: String,
    pub response_headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub response_type: String,
    pub with_credentials: bool,
    pub timeout: u32,
    pub request: Option<RequestId>,
    pub error: bool,
    pub mime_override: Option<String>,
    /// `open(..., false)`: solo en workers, que esperan bloqueando su propio hilo.
    pub sync: bool,
    /// Subida que alguien escucha y aun no termino: bytes en total y enviados.
    pub upload: Option<(u64, u64)>,
}
