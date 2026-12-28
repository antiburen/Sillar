//! Documento inicial de una ventana emergente: en blanco (`window.open()` o a `about:blank`) o el
//! que tiene mientras llega el de su direccion.
//!
//! La norma lo crea dentro de `window.open`. Aqui se crea la primera vez que quien la abrio pide
//! de ella algo que una vista de otro origen no contesta igual, pero lo que hereda (origen, URL
//! base, CSP, `referrer`) se apunta al abrirla. Es otra ventana en un realm del mismo runtime,
//! como el documento en blanco de un marco, cuya `window` es el objeto que la pagina ya tenia.
//! El de una en blanco: nada suyo corre ni pide nada hasta que el navegador le da una pagina, que
//! se queda con ella (ver [`take`]); si no llega a darsela, se retira (ver [`discard`]). El de una
//! que va a una direccion no la tiene nunca: dura hasta que llega esta (ver [`abandon`]), y lo que
//! pida de su ventana (navegarla, cerrarla, enfocarla, soltar su `opener`) lo pide quien la abrio
//! (`PageState::stand_in`).

use crate::with;
use sillar_js::{Runtime, Value};
use sillar_url::{Origin, Url};
use sillar_webapi_core::CspPolicy;
use sillar_webapi_core::blank::in_realm;
use sillar_webapi_core::cx::{Cx, DocSlot};
use sillar_webapi_core::global::{Install, WindowOptions};
use sillar_webapi_host::host::{ConsoleLevel, WindowOp, WindowRef};
use std::rc::Rc;

#[derive(Default)]
pub(crate) struct Popups {
    /// Abiertas que aun no tienen documento.
    deferred: Vec<Deferred>,
    /// Con documento y sin pagina todavia.
    woken: Vec<(u32, Rc<Cx>)>,
}

struct Deferred {
    key: u32,
    options: WindowOptions,
    origin: Origin,
    base: Url,
    policies: Vec<CspPolicy>,
    /// Va a una direccion.
    loads: bool,
    /// Es la de una ventana flotante de documento.
    picture: bool,
}

/// Apunta, al abrirla sin nombre, lo que hereda la ventana `key` de direccion `url` (vacia,
/// `about:blank` o una a la que va). Solo la de un documento superior, sin `sandbox` y con origen:
/// las demas se quedan sin acceso hasta que carguen.
pub(crate) fn defer(cx: &Cx, key: u32, url: &str) {
    let loads = !(url.is_empty() || Url::parse(url).is_ok_and(|u| u.scheme() == "about" && u.path() == "blank"));
    // Antes de tomar la pagina: la apunta en ella.
    let base = sillar_webapi_core::page::base_url(cx);
    if !may_defer(cx) {
        return;
    }
    let p = cx.page.borrow();
    let origin = p.origin();
    let options = WindowOptions {
        url: if url.is_empty() || loads { "about:blank".into() } else { url.into() },
        referrer: p.url.as_str().to_string(),
        languages: p.languages.clone(),
        cookies_allowed: p.cookies_allowed,
        data_blocked: p.data_blocked,
        time_origin: p.time_origin,
        cross_origin_isolated: p.cross_origin_isolated,
        origin: Some(origin.serialize()),
        budget: cx.wk.budget.borrow().clone(),
        canvas_noise: !cx.cv.no_noise.get(),
        pdf_viewer: p.pdf_viewer,
        ..Default::default()
    };
    let policies = p.scripts.policies.clone();
    drop(p);
    with(cx, |s| s.windows.popups.deferred.push(Deferred { key, options, origin, base, policies, loads, picture: false }));
}

/// Si las emergentes en blanco de este documento pueden tener su documento inicial aqui.
pub(crate) fn may_defer(cx: &Cx) -> bool {
    let p = cx.page.borrow();
    p.frame.depth == 0 && !p.sandboxed_origin && p.sandbox_navigation.is_none() && !p.origin().is_opaque()
}

/// Como [`defer`] para la de la ventana flotante de documento (`key`, que abrio este).
pub(crate) fn defer_picture(cx: &Cx, key: u32) {
    defer(cx, key, "");
    with(cx, |s| s.windows.popups.deferred.iter_mut().filter(|d| d.key == key).for_each(|d| d.picture = true));
}

/// Si `r` aun no tiene el documento que se le puede dar, y entonces si va a una direccion.
pub(crate) fn deferred(cx: &Cx, r: &WindowRef) -> Option<bool> {
    let WindowRef::Popup(k) = *r else { return None };
    with(cx, |s| s.windows.popups.deferred.iter().find(|d| d.key == k).map(|d| d.loads))
}

/// La ventana `r` va a otra parte: no tendra documento inicial.
pub(crate) fn forget(cx: &Cx, r: &WindowRef) {
    if let WindowRef::Popup(key) = *r {
        with(cx, |s| s.windows.popups.deferred.retain(|d| d.key != key));
    }
}

/// Da su documento a la ventana `r`, cuyo objeto es `window`. `false` si no se puede: sigue como
/// una ventana de otro origen.
pub(crate) fn wake(cx: &Cx, rt: &mut Runtime, r: &WindowRef, window: Value) -> bool {
    let WindowRef::Popup(key) = *r else { return false };
    let Some(d) = with(cx, |s| {
        let all = &mut s.windows.popups.deferred;
        all.iter().position(|d| d.key == key).map(|i| all.remove(i))
    }) else {
        return false;
    };
    if crate::windows::is_closed(cx, r) || cx.realm.get().is_none() {
        return false;
    }
    let Some(host) = cx.host().popup_host(key) else { return false };
    let mine = rt.window_object();
    let Some(realm) = rt.create_realm_in(window) else { return false };
    let doc = DocSlot::Owned(Box::new(sillar_html::parse_document("", sillar_html::ParserOptions { scripting: true, ..Default::default() })));
    let terminate = cx.hp().terminate;
    let made = in_realm(rt, realm, |rt| sillar_webapi_core::global::install(rt, host, &d.options, doc, false, Install::Member(terminate)));
    let c = match made {
        Ok(c) => c,
        Err(e) => {
            // La ventana ya no es la vista: queda cerrada a todo.
            rt.remove_realm(realm);
            rt.close_off_window(window);
            cx.console(ConsoleLevel::Warn, &format!("The initial document of a window could not be created: {e}"));
            return false;
        }
    };
    {
        let mut p = c.page.borrow_mut();
        p.frame.origin = Some(d.origin);
        p.frame.base = Some(d.base);
        p.ready_state = "complete";
        p.scripts.policies = d.policies;
        p.stand_in = d.loads.then(|| (key, Rc::downgrade(&cx.self_rc())));
        p.pip_window = d.picture;
        p.pip_peer = d.picture.then(|| Rc::downgrade(&cx.self_rc()));
    }
    if d.picture {
        // Con el modo del documento que la pide, y con el mismo gesto en las dos.
        cx.page.borrow_mut().pip_peer = Some(Rc::downgrade(&c));
        let mode = cx.doc().quirks_mode;
        c.doc_mut().quirks_mode = mode;
    }
    if let Err(e) = in_realm(rt, realm, |rt| (sillar_webapi_core::areas::areas().hide_unsupported)(&c, rt).map_err(|v| rt.to_js_error(v).to_string())) {
        cx.console(ConsoleLevel::Warn, &format!("The initial document of a window could not be set up: {e}"));
    }
    sillar_webapi_core::extras::born_loaded(&c);
    // La zona horaria, para los hilos que cree; la del runtime ya es la de quien la abrio.
    c.wk.time_zone.borrow_mut().clone_from(&cx.wk.time_zone.borrow());
    c.wk.zone.borrow_mut().clone_from(&cx.wk.zone.borrow());
    crate::windows::born_opened(&c);
    // Su `opener` es la ventana de verdad de quien la abrio, no una vista.
    let opener = in_realm(rt, realm, |rt| rt.root(mine));
    crate::frames::remember(&c, WindowRef::Opener, opener);
    // Lo que tenga de mas desde ahora pasa a la del documento que llegue (ver `carry`).
    if d.loads {
        in_realm(rt, realm, |rt| crate::carry::born(&c, rt));
    }
    with(cx, |s| s.windows.popups.woken.push((key, c)));
    if !d.loads {
        cx.host().window_op(WindowOp::Materialize(key));
    }
    true
}

/// La pagina de la ventana `key` se queda con su documento.
pub fn take(cx: &Cx, key: u32) -> Option<Rc<Cx>> {
    with(cx, |s| {
        let all = &mut s.windows.popups.woken;
        all.iter().position(|w| w.0 == key).map(|i| all.remove(i).1)
    })
}

/// La ventana `key` se cerro, o no llegara a tener pagina: su documento, si lo tiene, se retira.
/// Lo que se tomo de el sigue funcionando mientras se alcance.
pub fn discard(cx: &Cx, rt: &mut Runtime, key: u32) {
    with(cx, |s| s.windows.popups.deferred.retain(|d| d.key != key));
    if let Some(c) = take(cx, key) {
        crate::windows::born_closed(&c);
        if let Some(realm) = c.realm.get() {
            rt.remove_realm(realm);
        }
    }
}

/// La pestana de la ventana `key` carga otra cosa: el documento inicial se descarga (lo que pidio
/// no sale) y su `window` pasa a verse desde fuera, sin cerrar, hasta que el documento que llegue
/// la tome si es de este origen.
pub fn abandon(cx: &Cx, rt: &mut Runtime, key: u32) {
    with(cx, |s| s.windows.popups.deferred.retain(|d| d.key != key));
    let Some(c) = take(cx, key) else { return };
    // Lo que se guardo de el ya no alcanza a la ventana, que puede pasar a ser de otro origen.
    c.page.borrow_mut().stand_in = None;
    let Some(realm) = c.realm.get() else { return };
    let r = WindowRef::Popup(key);
    if let Some(mine) = cx.realm.get() {
        crate::carry::take_from(&c, rt, cx, mine, &r);
        if let Some(window) = rt.realm_global(realm) {
            crate::identity::show(cx, mine, rt, r, window);
        }
    }
    rt.remove_realm(realm);
}
