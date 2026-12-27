//! Lo de `window` que usan el nucleo y varias areas: el reloj, la identidad (`navigator.userAgent` y
//! compania), la navegacion de `location`, `btoa`/`atob` y la impresion pendiente. Las interfaces
//! (`Window`, `Location`, `Navigator`, `Screen`, `matchMedia`, `console`, dialogos) estan en
//! `sillar-webapi-window`.

use crate::bind::*;
use crate::cx::{Cx, Res, UNDEF};
use crate::exc::dom_err;
use crate::host::{ConsoleLevel, NavigationRequest};
use crate::limits::{ISOLATED_TIMER_RESOLUTION_MS, TIMER_RESOLUTION_MS};
use crate::obj::ObjData;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_url::Url;
use std::rc::Rc;

/// Agente de usuario generico: no identifica al usuario ni a la maquina. Es el mismo que manda la
/// red en `User-Agent` (una sola fuente: [`sillar_url::ua`]).
pub const USER_AGENT: &str = sillar_url::ua::USER_AGENT;
/// Nucleos que se declaran, sea cual sea la maquina.
pub const HARDWARE_CONCURRENCY: u32 = 4;
/// Si `window.chrome` existe (un objeto vacio) cuando el proceso no dice otra cosa.
pub const WINDOW_CHROME_DEFAULT: bool = true;

/// Identidad que anuncia este proceso: la fija una vez al arrancar quien lo lanza (el
/// navegador, con lo mismo que manda en la cabecera `User-Agent`), y vale para la ventana y
/// para sus workers.
static UA_OVERRIDE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
/// 0: lo que diga [`WINDOW_CHROME_DEFAULT`]; 1: no; 2: si.
static WINDOW_CHROME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// Longitud maxima del agente de usuario que se acepta.
const MAX_USER_AGENT: usize = 256;

/// Fija el agente de usuario de `navigator` y si existe `window.chrome` en este proceso. El
/// agente solo se fija una vez y solo si es ASCII imprimible y corto; si no, sigue el generico.
pub fn set_identity(user_agent: Option<&str>, window_chrome: Option<bool>) {
    if let Some(ua) = user_agent.filter(|u| !u.is_empty() && u.len() <= MAX_USER_AGENT && u.bytes().all(|b| (0x20..0x7f).contains(&b))) {
        let _ = UA_OVERRIDE.set(ua.to_string());
    }
    if let Some(on) = window_chrome {
        WINDOW_CHROME.store(if on { 2 } else { 1 }, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Memoria fisica del equipo en MiB; la fija el proceso al arrancar (0: no se sabe).
#[doc(hidden)] // interno de sillar-webapi
pub static PHYSICAL_MEMORY_MB: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn set_physical_memory_mb(mb: u64) {
    PHYSICAL_MEMORY_MB.store(mb, std::sync::atomic::Ordering::Relaxed);
}

/// `navigator.deviceMemory` como Chrome (`ApproximatedDeviceMemory`): la potencia de dos de MiB
/// mas cercana a la memoria real, en GiB y entre 0,25 y 8. Con 16 GiB o mas, 8.
pub fn approximated_device_memory(physical_mb: u64) -> f64 {
    let mb = physical_mb.clamp(1, 1 << 40);
    let power = 63 - mb.leading_zeros();
    let (lower, upper) = (1u64 << power, 2u64 << power);
    let near = if mb - lower <= upper - mb { lower } else { upper };
    (near as f64 / 1024.0).clamp(0.25, 8.0)
}

/// Agente de usuario que ven las paginas de este proceso.
pub fn user_agent() -> &'static str {
    UA_OVERRIDE.get().map_or(USER_AGENT, String::as_str)
}

#[doc(hidden)] // interno de sillar-webapi
pub fn window_chrome() -> bool {
    match WINDOW_CHROME.load(std::sync::atomic::Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => WINDOW_CHROME_DEFAULT,
    }
}

/// Reduce la resolucion de un instante (ms) a [`TIMER_RESOLUTION_MS`], con salto aleatorio
/// ([`clamp_time`]).
pub fn coarse(ms: f64) -> f64 {
    clamp_time(ms, TIMER_RESOLUTION_MS)
}

/// La resolucion de los relojes del documento (ms): la de un contexto aislado si lo es.
pub fn timer_resolution(cx: &Cx) -> f64 {
    if cx.page.borrow().cross_origin_isolated { ISOLATED_TIMER_RESOLUTION_MS } else { TIMER_RESOLUTION_MS }
}

/// El instante actual con la resolucion del documento.
pub fn coarse_now(cx: &Cx) -> f64 {
    clamp_time(cx.now() - cx.ex.started.get(), timer_resolution(cx))
}

/// Resolucion `res` con salto aleatorio, como Chrome: dentro de cada intervalo de `res` el valor
/// pasa al siguiente multiplo en un punto secreto, distinto en cada intervalo y fijo en todo el
/// proceso. Sin el, un script que espera al cambio de valor sabe que esta justo en el borde y mide
/// con mas precision que `res`; con el, no sabe donde esta el borde. El valor sigue siendo
/// monotono: dentro de un intervalo solo sube y nunca pasa del inicio del siguiente.
pub fn clamp_time(ms: f64, res: f64) -> f64 {
    if !ms.is_finite() {
        return ms;
    }
    let k = (ms / res).floor();
    let at = ms / res - k;
    if at >= threshold(k, res) { (k + 1.0) * res } else { k * res }
}

/// Punto de salto (fraccion en [0, 1)) del intervalo `k`.
fn threshold(k: f64, res: f64) -> f64 {
    use std::hash::BuildHasher;
    static KEY: std::sync::OnceLock<std::collections::hash_map::RandomState> = std::sync::OnceLock::new();
    let h = KEY.get_or_init(std::collections::hash_map::RandomState::new).hash_one((k.to_bits(), res.to_bits()));
    (h >> 11) as f64 / (1u64 << 53) as f64
}
/// Numero como lo escribe JS (`ToString`) para los casos habituales.
#[doc(hidden)] // interno de sillar-webapi
pub fn fmt_num(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "Infinity".into() } else { "-Infinity".into() };
    }
    if v == v.trunc() && v.abs() < 1e21 {
        return format!("{}", v as i64);
    }
    let s = format!("{v}");
    if s.contains('e') { s } else { s.trim_end_matches('0').trim_end_matches('.').to_string() }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn plain(cx: &Cx, rt: &mut Runtime, class: &str, key: &'static str) -> HostResult {
    let g = rt.global_object();
    let v = cx.slot_get(rt, g, key)?;
    if v.is_object() {
        return Ok(v);
    }
    let c = cx.c().get(class);
    let o = cx.new_obj(rt, c, ObjData::Plain)?;
    // Como el de la ventana: el prototipo de `location` no cambia y no se puede sellar (HTML).
    if class == "Location" {
        rt.pin_window(o);
    }
    cx.slot_set(rt, g, key, o)?;
    Ok(o)
}

// ---- navegacion ----

/// Navega (o cambia solo el fragmento en el mismo documento).
#[doc(hidden)] // interno de sillar-webapi
pub fn navigate_to(cx: &Cx, rt: &mut Runtime, url: Url, replace: bool, target: &str) -> Res<()> {
    navigate_from(cx, rt, url, replace, target, None, false)
}

/// [`navigate_to`] pedida por `source`, un enlace; `aside`, con un clic que lo abre aparte.
#[doc(hidden)] // para sillar-webapi
pub fn navigate_from(cx: &Cx, rt: &mut Runtime, url: Url, replace: bool, target: &str, source: Option<sillar_dom::NodeId>, aside: bool) -> Res<()> {
    // No navega: el codigo corre en la ventana de destino, sin evento `navigate` ni historial.
    if url.scheme() == "javascript" {
        // Un enlace navega desde su documento; lo demas lo pide quien llama.
        let from = if source.is_some() { Some(cx.self_rc()) } else { script_initiator(cx, rt) };
        return javascript_navigate(cx, rt, &url, target, from);
    }
    let own = target.is_empty() || target.eq_ignore_ascii_case("_self");
    // En esta ventana decide antes el historial (fragmentos y `navigate`).
    if own && !(crate::areas::areas().navigation_to)(cx, rt, &url, replace, source)? {
        return Ok(());
    }
    // El inicial de una emergente que va a una direccion no tiene pestana: la navega quien la abrio.
    if own && let Some((key, opener)) = crate::page::stand_in(cx) {
        let gesture = crate::page::transient_activation(&opener);
        opener.host().navigate_window(crate::host::WindowRef::Popup(key), url.as_str(), replace, gesture);
        return Ok(());
    }
    let user_gesture = crate::page::transient_activation(cx);
    cx.host().navigate(NavigationRequest {
        url: url.as_str().to_string(),
        method: "GET".into(),
        body: None,
        files: Vec::new(),
        content_type: None,
        target: target.to_string(),
        user_gesture,
        replace,
        form: false,
        source,
        aside,
    });
    Ok(())
}

/// Los metodos de este `Location` aplicados al de otra ventana (`location.toString.call(...)`)
/// no responden con la direccion propia: se niegan como cualquier acceso entre origenes.
#[doc(hidden)] // interno de sillar-webapi
pub fn own_location(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<()> {
    if call.this.is_object() && (crate::areas::areas().is_window_proxy)(cx, rt, call.this) {
        return Err(dom_err(cx, rt, "SecurityError", "Blocked a frame from accessing a cross-origin frame."));
    }
    Ok(())
}

/// El documento de otra pagina del agente que esta llamando a algo de `cx`, con la pagina de
/// `cx`.
#[doc(hidden)] // interno de sillar-webapi
pub fn foreign_caller(cx: &Cx, rt: &Runtime) -> Option<(u32, Rc<Cx>)> {
    let caller = rt.caller_realm();
    if Some(caller) == cx.realm.get() {
        return None;
    }
    let (registry, mine) = crate::agent::of(cx)?;
    registry.window(caller).filter(|s| s.0 != mine).map(|s| (mine, s.1))
}

/// El documento cuyo script llama a algo de `cx`, este donde este: el mismo, un marco en blanco,
/// uno que lo contiene, un hermano u otro del agente. `None` si no se puede saber: no es ninguno
/// de los vivos, o no hay script en la pila (una funcion del anfitrion atada, que llama el bucle
/// de eventos) habiendo mas ventanas que `cx`.
fn script_initiator(cx: &Cx, rt: &Runtime) -> Option<Rc<Cx>> {
    let mut root = cx.self_rc();
    while let Some((p, _)) = crate::blank::up(&root) {
        root = p;
    }
    let registry = crate::agent::of(&root).map(|a| a.0);
    let blank = crate::blank::descendants(&root);
    if rt.caller_location().is_none() {
        let alone = blank.is_empty() && registry.is_none_or(|r| r.live().len() < 2);
        return alone.then(|| cx.self_rc());
    }
    let caller = rt.caller_realm();
    if root.realm.get() == Some(caller) {
        return Some(root);
    }
    blank.into_iter().find(|c| c.realm == caller).map(|c| c.cx).or_else(|| registry?.window(caller).map(|w| w.1))
}

/// Navega `cx` (o `target`) a una URL `javascript:` a peticion de `from`; sin saber quien lo
/// pide no corre.
fn javascript_navigate(cx: &Cx, rt: &mut Runtime, url: &Url, target: &str, from: Option<Rc<Cx>>) -> Res<()> {
    let Some(from) = from else {
        cx.console(ConsoleLevel::Warn, "javascript: URL not run: the calling script is unknown");
        return Ok(());
    };
    (crate::areas::areas().javascript_navigation)(cx, rt, url.as_str(), target, Some(&from))
}

/// La direccion `v` puesta en `location`: relativa a la base de quien la pone.
#[doc(hidden)] // interno de sillar-webapi
pub fn location_url(cx: &Cx, rt: &Runtime, v: &str) -> Option<Url> {
    match foreign_caller(cx, rt) {
        Some((_, sender)) => crate::page::resolve(&sender, v),
        None => crate::page::resolve(cx, v),
    }
}

/// Navega este documento desde su `location`. Si lo pide otro documento del agente es una
/// navegacion de aquel, con su activacion y su `sandbox`, como cuando es de otro origen: el
/// navegador decide si puede. Cambiar solo el fragmento sigue siendo cosa de este.
#[doc(hidden)] // interno de sillar-webapi
pub fn location_navigate(cx: &Cx, rt: &mut Runtime, url: Url, replace: bool) -> Res<()> {
    if url.scheme() == "javascript" {
        // Decide la politica de quien lo pide.
        let from = script_initiator(cx, rt);
        return javascript_navigate(cx, rt, &url, "", from);
    }
    let other = foreign_caller(cx, rt);
    // Antes de terminar de cargar este documento, sin un gesto de quien lo pide, se sustituye.
    let pressed = crate::page::transient_activation(other.as_ref().map_or(cx, |o| &*o.1));
    let replace = replace || !pressed && !cx.page.borrow().completely_loaded;
    if let Some((mine, sender)) = other {
        // Lo que el `sandbox` de quien lo pide le niega se sabe en el acto.
        (crate::areas::areas().may_navigate)(cx, rt, &sender, mine)?;
        let fragment = url.fragment().is_some() && url.without_fragment().as_str() == crate::page::doc_url(cx).without_fragment().as_str();
        if !fragment && matches!(url.scheme(), "http" | "https" | "about" | "data") {
            let gesture = crate::page::transient_activation(&sender);
            sender.host().navigate_window(crate::host::WindowRef::Member(mine), url.as_str(), replace, gesture);
            return Ok(());
        }
    }
    navigate_to(cx, rt, url, replace, "")
}

#[doc(hidden)] // interno de sillar-webapi
pub fn loc_part(which: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        own_location(cx, rt, call)?;
        let u = crate::page::doc_url(cx);
        let v = match which {
            "href" => u.as_str().to_string(),
            "origin" => u.origin().serialize(),
            "protocol" => u.protocol().to_string(),
            "host" => u.host_port(),
            "hostname" => u.hostname().to_string(),
            "port" => u.port_str(),
            "pathname" => u.pathname().to_string(),
            "search" => u.search().to_string(),
            _ => u.hash().to_string(),
        };
        sv(rt, &v)
    }
}
#[doc(hidden)] // interno de sillar-webapi
pub fn loc_set(which: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, call| {
        own_location(cx, rt, call)?;
        let v = arg_str(cx, rt, call, 0)?;
        let mut u = crate::page::doc_url(cx);
        if which == "href" {
            let Some(n) = location_url(cx, rt, &v) else {
                return Err(dom_err(cx, rt, "SyntaxError", &format!("Failed to set the 'href' property on 'Location': '{v}' is not a valid URL.")));
            };
            location_navigate(cx, rt, n, false)?;
            return UNDEF;
        }
        match which {
            "protocol" => {
                // Un esquema mal escrito es un error; uno que no es de http(s), nada.
                if !is_scheme_setter_value(&v) {
                    return Err(dom_err(cx, rt, "SyntaxError", &format!("'{v}' is an invalid protocol.")));
                }
                u.set_protocol(&v);
                if !matches!(u.scheme(), "http" | "https") {
                    return UNDEF;
                }
            }
            "host" => u.set_host(&v),
            "hostname" => u.set_hostname(&v),
            "port" => u.set_port_str(&v),
            "pathname" => u.set_pathname(&v),
            "search" => u.set_search(&v),
            "hash" => {
                let h = if v.is_empty() || v.starts_with('#') { v.into_string() } else { format!("#{v}") };
                u.set_hash(&h);
                if u.fragment().is_none() {
                    u.set_fragment(Some(""));
                }
                // El mismo fragmento (sin el es como vacio) no navega ni desplaza.
                if u.fragment().unwrap_or_default() == crate::page::doc_url(cx).fragment().unwrap_or_default() {
                    return UNDEF;
                }
            }
            _ => {}
        }
        location_navigate(cx, rt, u, false)?;
        UNDEF
    }
}

/// Si el analizador de URL acepta `v` como esquema nuevo: hasta el primer `:`, una letra ASCII
/// y luego letras, cifras, `+`, `-` o `.`, sin contar tabuladores ni saltos de linea.
fn is_scheme_setter_value(v: &str) -> bool {
    let mut s = v.chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).take_while(|c| *c != ':');
    s.next().is_some_and(|c| c.is_ascii_alphabetic()) && s.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

impl crate::page::PageState {
    #[doc(hidden)] // interno de sillar-webapi
    pub fn ev_group_depth(&self) -> u32 {
        self.console_group.min(32)
    }
}

// ---- base64 ----

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
#[doc(hidden)] // interno de sillar-webapi
pub fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for ch in bytes.chunks(3) {
        let b = [ch[0], *ch.get(1).unwrap_or(&0), *ch.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}
/// "forgiving-base64 decode".
pub(crate) fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut data: Vec<u8> = s.bytes().filter(|b| !matches!(b, b'\t' | b'\n' | b'\x0c' | b'\r' | b' ')).collect();
    if data.len().is_multiple_of(4) {
        if data.ends_with(b"==") {
            data.truncate(data.len() - 2);
        } else if data.ends_with(b"=") {
            data.truncate(data.len() - 1);
        }
    }
    if data.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0;
    for b in data {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        buf = buf << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
        }
    }
    Some(out)
}
// ---- matchMedia ----

#[doc(hidden)] // interno de sillar-webapi
pub struct MqlData {
    pub media: String,
    /// Lo que valia la ultima vez que se aviso con `change`, o al crearla.
    pub matches: bool,
}

/// Lo que `Navigator` y `WorkerNavigator` tienen en comun: los mismos valores genericos.
#[doc(hidden)] // interno de sillar-webapi
pub fn navigator_common(c: Cls) -> Cls {
    c.getter("mediaCapabilities", win_obj("MediaCapabilities", "mediaCapabilities"))
        .getter("userAgent", |_, rt, _| sv(rt, user_agent()))
        .getter("appVersion", |_, rt, _| {
            let ua = user_agent();
            sv(rt, ua.strip_prefix("Mozilla/").unwrap_or(ua))
        })
        .getter("appName", |_, rt, _| sv(rt, "Netscape"))
        .getter("appCodeName", |_, rt, _| sv(rt, "Mozilla"))
        .getter("product", |_, rt, _| sv(rt, "Gecko"))
        .getter("productSub", |_, rt, _| sv(rt, "20030107"))
        // Vacio a proposito, tambien con el agente de Chrome: Sillar no dice ser de Google.
        .getter("vendor", |_, rt, _| sv(rt, ""))
        .getter("vendorSub", |_, rt, _| sv(rt, ""))
        .getter("platform", |_, rt, _| sv(rt, "Win32"))
        .getter("language", move |cx, rt, _| {
            let l = cx.page.borrow().languages.clone();
            sv(rt, l.first().map_or("en-US", |s| s.as_str()))
        })
        .getter("languages", |cx, rt, _| {
            let l = cx.page.borrow().languages.clone();
            let v: Vec<Value> = l.iter().map(|s| rt.string(s)).collect::<Result<_, _>>()?;
            let a = array(rt, &v)?;
            let f = cx.misc(rt, "freeze");
            crate::bind::call(cx, rt, f, Value::UNDEFINED, &[a])
        })
        .getter("onLine", |_, _, _| boolean(true))
        .getter("hardwareConcurrency", |_, _, _| num(HARDWARE_CONCURRENCY as f64))
        .getter("deviceMemory", |_, _, _| num(approximated_device_memory(PHYSICAL_MEMORY_MB.load(std::sync::atomic::Ordering::Relaxed))))
        .getter("userAgentData", win_obj("NavigatorUAData", "userAgentData"))
        .getter("connection", win_obj("NetworkInformation", "connection"))
}

/// Un UUID v4 a partir de 16 bytes al azar.
#[doc(hidden)] // interno de sillar-webapi
pub fn uuid(mut b: [u8; 16]) -> String {
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", h[0..4].concat(), h[4..6].concat(), h[6..8].concat(), h[8..10].concat(), h[10..16].concat())
}

#[doc(hidden)] // interno de sillar-webapi
pub fn win_obj(class: &'static str, key: &'static str) -> impl Fn(&Cx, &mut Runtime, &CallInfo) -> HostResult {
    move |cx, rt, _| plain(cx, rt, class, key)
}

#[doc(hidden)] // interno de sillar-webapi
pub fn btoa(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    need(cx, rt, call, 1, "btoa")?;
    let s = rt.value_to_utf16(call.arg(0)).map_err(|e| cx.jerr(e))?;
    if s.iter().any(|&c| c > 0xFF) {
        return Err(dom_err(cx, rt, "InvalidCharacterError", "The string to be encoded contains characters outside of the Latin1 range."));
    }
    let bytes: Vec<u8> = s.iter().map(|&c| c as u8).collect();
    sv(rt, &base64_encode(&bytes))
}
#[doc(hidden)] // interno de sillar-webapi
pub fn atob(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    need(cx, rt, call, 1, "atob")?;
    let s = arg_str(cx, rt, call, 0)?;
    match base64_decode(&s) {
        Some(b) => {
            let u: Vec<u16> = b.iter().map(|&x| x as u16).collect();
            Ok(rt.string_utf16(&u)?)
        }
        None => Err(dom_err(cx, rt, "InvalidCharacterError", "The string to be decoded is not correctly encoded.")),
    }
}

#[doc(hidden)] // para sillar-webapi-frames
pub fn print_after_load(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    (crate::areas::areas().window_api.print_after_load)(cx, rt)
}
pub(crate) fn release_mqls(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    (crate::areas::areas().window_api.release_mqls)(cx, rt)
}
pub(crate) fn hold_mql(cx: &Cx, rt: &mut Runtime, target: Value, key: u64) -> Res<()> {
    (crate::areas::areas().window_api.hold_mql)(cx, rt, target, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los instantes son multiplos de la resolucion, monotonos, nunca mas de una resolucion por
    /// delante, y el punto de salto cambia de un intervalo a otro.
    #[test]
    fn clamped_time_is_jittered_and_monotonic() {
        for res in [TIMER_RESOLUTION_MS, ISOLATED_TIMER_RESOLUTION_MS] {
            let mut last = 0.0;
            let mut jumps = Vec::new();
            let step = res / 64.0;
            for i in 0..64 * 200 {
                let t = i as f64 * step;
                let c = clamp_time(t, res);
                assert!(c >= last, "monotono");
                assert!(c >= t - res && c <= t + res + 1e-9);
                let k = (c / res).round();
                assert!((c - k * res).abs() < 1e-9, "multiplo de la resolucion");
                if c > last && i > 0 {
                    jumps.push(((t / res) - (t / res).floor() * 1.0).min(1.0));
                }
                last = c;
            }
            // Saltos repartidos dentro del intervalo, no siempre en el mismo punto.
            let (lo, hi) = jumps.iter().fold((1.0f64, 0.0f64), |(a, b), &x| (a.min(x), b.max(x)));
            assert!(jumps.len() > 150 && hi - lo > 0.5, "{} saltos entre {lo} y {hi}", jumps.len());
        }
        assert!(clamp_time(f64::NAN, 0.1).is_nan());
    }
}
