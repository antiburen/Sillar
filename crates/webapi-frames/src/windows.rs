//! `window.open`, `opener`, `closed`, `close` y `focus`: lo que la pagina ve en el momento. Si la
//! ventana se abre, quien alcanza a quien y cuando se cierra lo decide el navegador
//! ([`WindowOp`]), que avisa de lo que este documento tiene que saber ([`WindowState`]).
//!
//! La ventana abierta se ve como la de un marco ajeno (ver `frames.rs`) salvo que muestre un
//! documento del agente de este: entonces es su ventana de verdad.

use crate::with;
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_host::host::{ConsoleLevel, PopupFeatures, WindowOp, WindowRef, WindowState};
use std::rc::Rc;

/// Ventanas abiertas por un documento que se recuerdan por nombre, y cerradas que se anotan.
const REMEMBERED: usize = 128;

#[derive(Default)]
pub(crate) struct WindowsState {
    /// Hay quien la abrio y no se ha desligado.
    opener: bool,
    /// En un marco: lo mismo de su ventana superior.
    top_opener: bool,
    /// La abrio un script o un enlace: puede cerrarse.
    script_opened: bool,
    /// `close()` ya pedido.
    closing: bool,
    closed: Vec<WindowRef>,
    /// Direccion de las abiertas que muestran un documento de este origen, segun el navegador.
    addresses: Vec<(WindowRef, Rc<str>)>,
    /// Las que abrio este documento: clave y nombre.
    opened: Vec<(u32, String)>,
    /// `opener` y las abiertas que muestran una pagina del agente, con esa pagina.
    members: Vec<(WindowRef, u32)>,
    /// Las abiertas cuyo `opener` se llevo otro documento.
    taken: Vec<WindowRef>,
    /// Las abiertas sin `noopener` que siguen abiertas.
    live: Vec<u32>,
    next_key: u32,
    /// El `sandbox` de su marco no deja abrir ventanas.
    pub popups_blocked: bool,
    /// Abrir no pide una pulsacion (pruebas).
    unblocked: bool,
    /// Los documentos iniciales de las emergentes en blanco.
    pub popups: crate::popup::Popups,
    pub carry: crate::carry::Carry,
}

pub(crate) fn is_closed(cx: &Cx, r: &WindowRef) -> bool {
    // De las emergentes se sabe cuales siguen abiertas: la lista de las cerradas tiene tope.
    let gone = |w: &WindowsState, k: u32| k <= w.next_key && !w.live.contains(&k);
    with(cx, |s| s.windows.closed.contains(r)) || matches!(r, WindowRef::Popup(k) if with(&owner(cx), |s| s.windows.closed.contains(r) || gone(&s.windows, *k)))
}

/// La clave de una emergente sin nombre que abre este documento (superior), si caben mas; queda
/// anotada como abierta.
pub(crate) fn reserve(cx: &Cx) -> Option<u32> {
    with(cx, |s| {
        if s.windows.live.len() >= sillar_webapi_host::host::MAX_POPUPS {
            return None;
        }
        s.windows.next_key = s.windows.next_key.wrapping_add(1);
        let key = s.windows.next_key;
        opened(&mut s.windows, key, String::new());
        Some(key)
    })
}

fn opened(w: &mut WindowsState, key: u32, name: String) {
    if w.opened.len() >= REMEMBERED {
        w.opened.remove(0);
    }
    w.opened.push((key, name));
    w.live.push(key);
}

pub(crate) fn block_popups(cx: &Cx) {
    with(cx, |s| s.windows.popups_blocked = true);
}

/// La ventana por la que sale lo de `cx`: ella o, en un documento en blanco, la que contiene a
/// todos los de su familia. Sus claves de ventanas emergentes son las que conoce el navegador.
fn owner(cx: &Cx) -> Rc<Cx> {
    let mut top = cx.self_rc();
    while let Some((p, _)) = sillar_webapi_core::blank::up(&top) {
        top = p;
    }
    top
}

/// Ni ella ni ninguna de las que la contienen tiene las ventanas emergentes bloqueadas.
fn popups_allowed(cx: &Cx) -> bool {
    let mut at = Some(cx.self_rc());
    while let Some(c) = at {
        if with(&c, |s| s.windows.popups_blocked) {
            return false;
        }
        at = sillar_webapi_core::blank::up(&c).map(|p| p.0);
    }
    true
}

/// La ventana de una emergente en blanco, que abrio un script de quien la tiene por `opener`.
pub(crate) fn born_opened(cx: &Cx) {
    with(cx, |s| (s.windows.opener, s.windows.script_opened) = (true, true));
}

pub(crate) fn born_closed(cx: &Cx) {
    with(cx, |s| s.windows.closing = true);
}

fn mark_closed(cx: &Cx, r: WindowRef) {
    if let WindowRef::Popup(k) = r {
        with(&owner(cx), |s| s.windows.live.retain(|&x| x != k));
    }
    with(cx, |s| {
        let closed = &mut s.windows.closed;
        if !closed.contains(&r) {
            if closed.len() >= REMEMBERED {
                closed.remove(0);
            }
            closed.push(r);
        }
    });
}

/// Lo que dice el navegador de esta ventana o de una que conoce.
#[doc(hidden)] // para sillar-webapi
pub fn state(cx: &Cx, s: WindowState) {
    match s {
        // Ver `picture`.
        WindowState::Pictured(_) => {}
        WindowState::Context { opener, script_opened, name, popups_blocked, unblocked } => {
            with(cx, |s| {
                (s.windows.popups_blocked, s.windows.unblocked) = (popups_blocked, unblocked);
                (s.windows.opener, s.windows.script_opened) = (opener, script_opened);
                // Puede ser otro `opener`: el navegador dice despues si es del agente.
                s.windows.members.retain(|x| x.0 != WindowRef::Opener);
            });
            if !name.is_empty() {
                cx.page.borrow_mut().window_name = name;
            }
        }
        WindowState::Closed(WindowRef::Opener) => with(cx, |s| s.windows.opener = false),
        WindowState::Closed(r) => {
            crate::carry::forget(cx, &r);
            set_address(cx, r.clone(), "");
            mark_closed(cx, r)
        }
        WindowState::Location(r, url) => set_address(cx, r, &url),
        WindowState::TopOpener(opener) => with(cx, |s| s.windows.top_opener = opener),
        WindowState::Opened(r, mine) => with(cx, |s| {
            let taken = &mut s.windows.taken;
            taken.retain(|x| *x != r);
            if !mine {
                if taken.len() >= REMEMBERED {
                    taken.remove(0);
                }
                taken.push(r);
            }
        }),
        WindowState::Member(r, page) => with(cx, |s| {
            let members = &mut s.windows.members;
            members.retain(|x| x.0 != r);
            if members.len() >= REMEMBERED {
                members.remove(0);
            }
            members.push((r, page));
        }),
    }
}

/// La pagina del agente que muestra `r`, el `opener` de `cx` o una ventana que abrio.
pub(crate) fn member_of(cx: &Cx, r: &WindowRef) -> Option<u32> {
    with(&owner(cx), |s| s.windows.members.iter().find(|x| x.0 == *r).map(|x| x.1))
}

/// Como nombra `cx` la ventana que muestra la pagina `page`, si es su `opener` o la abrio.
pub(crate) fn link_to(cx: &Cx, page: u32) -> Option<WindowRef> {
    with(&owner(cx), |s| s.windows.members.iter().find(|x| x.1 == page).map(|x| x.0.clone()))
}

fn set_address(cx: &Cx, r: WindowRef, url: &str) {
    with(cx, |s| {
        let known = &mut s.windows.addresses;
        known.retain(|x| x.0 != r);
        if !url.is_empty() {
            if known.len() >= REMEMBERED {
                known.remove(0);
            }
            known.push((r, url.into()));
        }
    });
}

/// La direccion de la ventana `r` para este documento: la que dio el navegador, si ademas es
/// de su origen.
pub(crate) fn address(cx: &Cx, r: &WindowRef) -> Option<sillar_url::Url> {
    let url = with(cx, |s| s.windows.addresses.iter().find(|x| x.0 == *r).map(|x| x.1.clone()))?;
    let url = sillar_url::Url::parse(&url).ok()?;
    let mine = cx.page.borrow().origin();
    // La de un `about:blank` no dice su origen: el navegador solo la da a quien es del mismo.
    (!mine.is_opaque() && (url.scheme() == "about" || url.origin().same_origin(&mine))).then_some(url)
}

#[doc(hidden)] // para sillar-webapi
pub fn opener(cx: &Cx, rt: &mut Runtime) -> HostResult {
    if !with(cx, |s| s.windows.opener) {
        return Ok(Value::NULL);
    }
    crate::frames::remote(cx, rt, WindowRef::Opener)
}

/// `window.opener = v`: `null` la desliga de quien la abrio; otro valor solo tapa la propiedad.
#[doc(hidden)] // para sillar-webapi
pub fn set_opener(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let v = call.arg(0);
    if v == Value::NULL {
        if with(cx, |s| std::mem::take(&mut s.windows.opener)) {
            match sillar_webapi_core::page::stand_in(cx) {
                Some((key, opener)) => opener.host().window_op(WindowOp::DisownPopup(key)),
                None => cx.host().window_op(WindowOp::Disown),
            }
        }
    } else {
        let g = rt.global_object();
        rt.define_property(g, "opener", v, true).map_err(|e| cx.jerr(e))?;
    }
    UNDEF
}

/// El `opener` de otra ventana: el de una emergente, visto desde quien la abrio, o el de la
/// ventana superior, visto desde uno de sus marcos.
pub(crate) fn opener_of(cx: &Cx, rt: &mut Runtime, r: &WindowRef) -> HostResult {
    if *r == WindowRef::Top && with(cx, |s| s.windows.top_opener) {
        return crate::frames::remote(cx, rt, WindowRef::Opener);
    }
    let mine = matches!(r, WindowRef::Popup(k) if with(cx, |s| s.windows.opened.iter().any(|o| o.0 == *k) && !s.windows.taken.contains(r)));
    Ok(if mine { rt.window_object() } else { Value::NULL })
}

#[doc(hidden)] // para sillar-webapi
pub fn closing(cx: &Cx) -> bool {
    // La de un documento retirado, o de un marco quitado, tambien esta cerrada.
    sillar_webapi_core::blank::is_discarded(cx) || with(cx, |s| s.windows.closing)
}

/// `window.close()`: solo la ventana superior que abrio un script. Si lo pide otro documento
/// del agente (`foreign`: la pagina de esta ventana y quien llama), el navegador mira ademas si
/// este puede cerrarla (su `sandbox`), y `closed` no cambia hasta que la cierre.
#[doc(hidden)] // para sillar-webapi
pub fn close(cx: &Cx, foreign: Option<(u32, Rc<Cx>)>) {
    if let Some((key, opener)) = sillar_webapi_core::page::stand_in(cx) {
        with(cx, |s| s.windows.closing = true);
        close_remote(&opener, &WindowRef::Popup(key));
        return;
    }
    let allowed = cx.page.borrow().frame.depth == 0 && with(cx, |s| s.windows.script_opened && !s.windows.closing);
    if allowed {
        match foreign {
            // Quien la abrio la cierra como siempre, y `closed` cambia en el acto.
            Some((page, sender)) if matches!(link_to(&sender, page), Some(WindowRef::Popup(_))) => {
                with(cx, |s| s.windows.closing = true);
                if let Some(r) = link_to(&sender, page) {
                    close_remote(&sender, &r);
                }
            }
            Some((page, sender)) => sender.host().window_op(WindowOp::Close(Some(WindowRef::Member(page)))),
            None => {
                with(cx, |s| s.windows.closing = true);
                cx.host().window_op(WindowOp::Close(None));
            }
        }
    } else if !closing(cx) {
        cx.console(ConsoleLevel::Warn, "Scripts may close only the windows that were opened by them.");
    }
}

/// Un documento aislado no navega otra ventana que no sea la suya de arriba (las que abre no
/// comparten su agente), y lo sabe en el acto, como en Chrome: `cx` es la ventana, la de la pagina
/// `mine`, y `from`, quien lo pide desde otro documento del agente.
#[doc(hidden)] // para sillar-webapi
pub fn may_navigate(cx: &Cx, rt: &mut Runtime, from: &Cx, mine: u32) -> Res<()> {
    let refused = {
        let page = from.page.borrow();
        let own_top = page.frame.tree.as_ref().and_then(|t| t.same_top);
        page.sandbox_navigation.is_some() && cx.page.borrow().frame.depth == 0 && own_top != Some(mine)
    };
    if refused {
        return Err(dom_err(cx, rt, "SecurityError", "Blocked a frame from navigating a window it may not navigate."));
    }
    Ok(())
}

/// `window.focus()`: el teclado deja sus marcos, y la ventana pide el foco. Si lo pide quien la
/// abrio desde su agente, lo pide el, como siempre.
#[doc(hidden)] // para sillar-webapi
pub fn focus(cx: &Cx, rt: &mut Runtime, foreign: Option<(u32, Rc<Cx>)>) -> Res<()> {
    crate::focus::take(cx, rt)?;
    if let Some((key, opener)) = sillar_webapi_core::page::stand_in(cx) {
        opener.host().window_op(WindowOp::Focus(WindowRef::Popup(key)));
        return Ok(());
    }
    let opened = foreign.and_then(|(page, sender)| Some((link_to(&sender, page).filter(|r| matches!(r, WindowRef::Popup(_)))?, sender)));
    match opened {
        Some((r, sender)) => sender.host().window_op(WindowOp::Focus(r)),
        None => cx.host().focus_wanted(None),
    }
    Ok(())
}

/// `popup.close()`: la que abrio este documento.
pub(crate) fn close_remote(cx: &Cx, r: &WindowRef) {
    if matches!(r, WindowRef::Popup(_)) && !is_closed(cx, r) {
        mark_closed(cx, r.clone());
        cx.host().window_op(WindowOp::Close(Some(r.clone())));
    }
}

/// HTML, "tokenize the features argument".
fn tokens(features: &str) -> Vec<(String, String)> {
    let sep = |c: char| c.is_ascii_whitespace() || c == '=' || c == ',';
    let mut out: Vec<(String, String)> = Vec::new();
    let mut it = features.chars().peekable();
    let word = |it: &mut std::iter::Peekable<std::str::Chars>| {
        let mut w = String::new();
        while let Some(c) = it.next_if(|&c| !sep(c)) {
            w.push(c.to_ascii_lowercase());
        }
        w
    };
    while out.len() < 32 {
        while it.next_if(|&c| sep(c)).is_some() {}
        if it.peek().is_none() {
            break;
        }
        let name = word(&mut it);
        while it.next_if(|&c| c.is_ascii_whitespace()).is_some() {}
        let mut value = String::new();
        if it.peek() == Some(&'=') {
            while it.next_if(|&c| sep(c) && c != ',').is_some() {}
            value = word(&mut it);
        }
        let name = match name.as_str() {
            "screenx" => "left".into(),
            "screeny" => "top".into(),
            "innerwidth" => "width".into(),
            "innerheight" => "height".into(),
            _ => name,
        };
        out.push((name, value));
    }
    out
}

/// Los digitos del principio, con su signo; 0 si no hay.
fn integer(v: &str) -> i32 {
    let (sign, digits) = v.strip_prefix('-').map_or((1i64, v.strip_prefix('+').unwrap_or(v)), |d| (-1, d));
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    let n = digits[..end].chars().fold(0i64, |n, d| (n * 10 + i64::from(d as u8 - b'0')).min(1 << 20));
    (sign * n) as i32
}

/// De la cadena de opciones de `window.open`: `noopener`, `noreferrer` y, si pide una ventana
/// emergente (HTML, "check if a popup window is requested"), su tamano y sitio.
fn parse_features(features: &str) -> (bool, bool, Option<PopupFeatures>) {
    let mut all = tokens(features);
    let on = |v: &str| v.is_empty() || v == "yes" || v == "true" || integer(v) != 0;
    let flag = |all: &[(String, String)], name: &str| all.iter().rev().find(|t| t.0 == name).map(|t| on(&t.1));
    let (noopener, noreferrer) = (flag(&all, "noopener").unwrap_or(false), flag(&all, "noreferrer").unwrap_or(false));
    all.retain(|t| t.0 != "noopener" && t.0 != "noreferrer");
    let has = |name: &str, default: bool| flag(&all, name).unwrap_or(default);
    let popup = !all.is_empty()
        && flag(&all, "popup").unwrap_or_else(|| {
            (!has("location", false) && !has("toolbar", false))
                || !has("menubar", false)
                || !has("resizable", true)
                || !has("scrollbars", false)
                || !has("status", false)
        });
    let number = |name: &str| all.iter().rev().find(|t| t.0 == name).map(|t| integer(&t.1));
    let size = |name: &str| number(name).filter(|n| *n > 0).map(|n| n as u32);
    let popup = popup.then(|| PopupFeatures { width: size("width"), height: size("height"), left: number("left"), top: number("top"), picture: None });
    (noopener, noreferrer, popup)
}

/// `window.open`.
#[doc(hidden)] // para sillar-webapi
pub fn open(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    // Como Chrome: un documento que se esta yendo (`beforeunload`, `pagehide`, `unload`) no
    // abre nada.
    if cx.page.borrow().leaving.is_some() {
        return Ok(Value::NULL);
    }
    let url = opt_str(cx, rt, call.arg(0))?.unwrap_or_default();
    let target = opt_str(cx, rt, call.arg(1))?.filter(|s| !s.is_empty()).unwrap_or_else(|| "_blank".into());
    let features = opt_str(cx, rt, call.arg(2))?.unwrap_or_default();
    let resolved = match url.as_str() {
        "" => None,
        u => match sillar_webapi_core::page::resolve(cx, u) {
            Some(r) => Some(r),
            None => {
                return Err(dom_err(cx, rt, "SyntaxError", &format!("Unable to open a window with invalid URL '{u}'.")));
            }
        },
    };
    let lower = target.to_ascii_lowercase();
    // A esta ventana, a una que la contiene o a un marco del documento: solo se navega.
    let existing = match lower.as_str() {
        "_self" => Some(rt.window_object()),
        "_parent" => Some(crate::frames::parent(cx, rt)?),
        "_top" => Some(crate::frames::top(cx, rt)?),
        "_blank" => None,
        _ if target == cx.page.borrow().window_name => Some(rt.window_object()),
        _ => crate::frames::named_child(cx, rt, &target)?,
    };
    if let Some(w) = existing {
        if let Some(u) = resolved {
            sillar_webapi_core::window_api::navigate_to(cx, rt, u, false, &target)?;
        }
        return Ok(w);
    }
    let url = match resolved {
        // Sin direccion no se pide ninguna: a una ventana que ya esta no se la lleva a otra parte.
        None => String::new(),
        // Un `file:`, desde un documento del disco: cual, lo decide el navegador.
        Some(u)
            if matches!(u.scheme(), "http" | "https")
                || u.scheme() == "about" && u.path() == "blank"
                || u.scheme() == "file" && sillar_webapi_core::page::doc_url(cx).scheme() == "file" =>
        {
            u.as_str().to_string()
        }
        Some(_) => {
            cx.console(ConsoleLevel::Warn, "window.open supports only http, https and about:blank URLs");
            return Ok(Value::NULL);
        }
    };
    if !popups_allowed(cx) {
        cx.console(ConsoleLevel::Warn, "Blocked opening a window: the document is sandboxed without 'allow-popups'.");
        return Ok(Value::NULL);
    }
    let (noopener, noreferrer, features) = parse_features(&features);
    let noopener = noopener || noreferrer;
    let name: String = if lower == "_blank" { String::new() } else { target.chars().take(256).collect() };
    let owner = owner(cx);
    let known = with(&owner, |s| {
        let w = &s.windows;
        let same = |o: &&(u32, String)| o.1 == name && !w.closed.contains(&WindowRef::Popup(o.0));
        w.opened.iter().filter(|_| !noopener && !name.is_empty()).find(same).map(|o| o.0)
    });
    // El navegador no deja mas a la vez: se sabe en el acto, en vez de dar una ventana que nunca
    // cargaria nada.
    if known.is_none() && !noopener && with(&owner, |s| s.windows.live.len()) >= sillar_webapi_host::host::MAX_POPUPS {
        cx.console(ConsoleLevel::Warn, "window.open: too many windows opened by this one are still open");
        return Ok(Value::NULL);
    }
    let gesture = with(&owner, |s| s.windows.unblocked) || sillar_webapi_core::page::transient_activation(cx);
    let key = known.unwrap_or_else(|| {
        with(&owner, |s| {
            s.windows.next_key = s.windows.next_key.wrapping_add(1);
            s.windows.next_key
        })
    });
    let unnamed = name.is_empty();
    // Una que ya estaba y va a otra direccion deja de tener el inicial pendiente.
    if known.is_some() && !url.is_empty() {
        crate::popup::forget(&owner, &WindowRef::Popup(key));
    }
    cx.host().window_op(WindowOp::Open { key, url: url.clone(), name: name.clone(), features, noopener, noreferrer, user_gesture: gesture });
    if known.is_none() {
        // Sin gesto el navegador la bloquea (y avisa). Abrir gasta la activacion (Chrome).
        if !gesture {
            return Ok(Value::NULL);
        }
        sillar_webapi_core::page::consume_activation(cx);
    }
    if noopener {
        return Ok(Value::NULL);
    }
    if known.is_none() {
        with(&owner, |s| opened(&mut s.windows, key, name));
        // Con nombre puede ser una que ya existe, que solo el navegador conoce: esa no.
        if unnamed && Rc::ptr_eq(&owner, &cx.self_rc()) {
            crate::popup::defer(cx, key, &url);
        }
    }
    crate::frames::release_closed(cx, rt);
    crate::frames::remote(cx, rt, WindowRef::Popup(key))
}
