//! `navigator.registerProtocolHandler` y `unregisterProtocolHandler` (HTML, «Custom scheme
//! handlers»): las comprobaciones y sus errores. El registro pide preguntar al usuario y aun no se
//! hace: la norma deja cancelar la peticion, y la pagina no lo distingue.

use sillar_js::{CallInfo, HostResult, Runtime};
use sillar_webapi_core::bind::{need, to_str};
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::exc::dom_err;

/// Los esquemas que se pueden pedir sin el prefijo `web+`.
const SAFELISTED: &[&str] = &[
    "bitcoin",
    "ftp",
    "ftps",
    "geo",
    "im",
    "irc",
    "ircs",
    "magnet",
    "mailto",
    "matrix",
    "mms",
    "news",
    "nntp",
    "openpgp4fpr",
    "sftp",
    "sip",
    "sms",
    "smsto",
    "ssh",
    "tel",
    "urn",
    "webcal",
    "wtai",
    "xmpp",
];

/// `registerProtocolHandler(scheme, url)`.
pub(crate) fn register(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    normalize(cx, rt, call)?;
    UNDEF
}

/// `unregisterProtocolHandler(scheme, url)`: no hay nada registrado que quitar.
pub(crate) fn unregister(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    normalize(cx, rt, call)?;
    UNDEF
}

/// «Normalize protocol handler parameters».
fn normalize(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<()> {
    need(cx, rt, call, 2, "protocol handler")?;
    let scheme = to_str(cx, rt, call.arg(0))?.to_ascii_lowercase();
    let url = to_str(cx, rt, call.arg(1))?;
    let custom = scheme.strip_prefix("web+").is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase()));
    if !custom && !SAFELISTED.contains(&scheme.as_str()) {
        return Err(dom_err(cx, rt, "SecurityError", "The scheme is not allowed."));
    }
    if !url.contains("%s") {
        return Err(dom_err(cx, rt, "SyntaxError", "The URL does not contain \"%s\"."));
    }
    let Ok(record) = sillar_webapi_core::page::base_url(cx).join(&url) else {
        return Err(dom_err(cx, rt, "SyntaxError", "The URL is not valid."));
    };
    let origin = cx.page.borrow().origin();
    if !matches!(record.scheme(), "http" | "https") || !record.origin().same_origin(&origin) {
        return Err(dom_err(cx, rt, "SecurityError", "The URL must be an HTTP(S) URL of the same origin."));
    }
    Ok(())
}
