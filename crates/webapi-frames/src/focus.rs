//! El foco entre una ventana y los documentos en blanco de sus marcos.
//!
//! Cada documento recuerda su elemento con foco, y el de quien contiene al que tiene el teclado es
//! el elemento de marco, que no recibe avisos: siguiendo esa cadena se llega a quien lo tiene. Al
//! moverse, como en Chrome, pierde el foco el elemento y despues su ventana, y lo ganan la ventana
//! y despues el elemento.

use sillar_dom::NodeId;
use sillar_js::Runtime;
use sillar_webapi_core::blank::{Child, in_realm, is_retired, kid, up};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::focus::{set_focus, window_focus_event, window_switched};

/// El documento en blanco del marco que es el elemento con foco de `cx`.
fn held(cx: &Cx) -> Option<Child> {
    let n = cx.page.borrow().focused?;
    kid(cx, n)
}

/// El elemento activo de `cx` pasa a ser `n`, sin avisos.
fn point(cx: &Cx, n: Option<NodeId>) {
    cx.page.borrow_mut().focused = n;
    cx.with_host(|h, d| h.focus_changed(d, n));
}

/// Ejecuta `f` en el realm de la ventana `cx`.
fn at<R>(rt: &mut Runtime, cx: &Cx, f: impl FnOnce(&mut Runtime) -> R) -> R {
    match cx.realm.get() {
        Some(realm) => in_realm(rt, realm, f),
        None => f(rt),
    }
}

/// El documento `c`, o el de dentro que lo tenga, suelta el teclado.
fn release(rt: &mut Runtime, c: &Cx) -> Res<()> {
    if let Some(inner) = held(c) {
        release(rt, &inner.cx)?;
        point(c, None);
        return Ok(());
    }
    at(rt, c, |rt| {
        set_focus(c, rt, None, true)?;
        window_focus_event(c, rt, false)
    })
}

/// Lleva el teclado hasta la ventana de `cx` desde quien lo tenga por encima o al lado. `false` si
/// un oyente de entonces enfoco otra cosa o quito el documento.
fn reach(cx: &Cx, rt: &mut Runtime) -> Res<bool> {
    let Some((parent, n)) = up(cx) else { return Ok(true) };
    if is_retired(cx) || !reach(&parent, rt)? {
        return Ok(false);
    }
    if parent.page.borrow().focused == Some(n) {
        return Ok(true);
    }
    if let Some(sibling) = held(&parent) {
        release(rt, &sibling.cx)?;
        point(&parent, None);
    } else {
        release(rt, &parent)?;
    }
    if is_retired(cx) || parent.page.borrow().focused.is_some() {
        return Ok(false);
    }
    point(&parent, Some(n));
    at(rt, cx, |rt| window_focus_event(cx, rt, true))?;
    Ok(!is_retired(cx))
}

/// El teclado que esta en un marco de `cx` vuelve a su ventana.
fn regain(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let Some(c) = held(cx) else { return Ok(()) };
    release(rt, &c.cx)?;
    point(cx, None);
    at(rt, cx, |rt| window_focus_event(cx, rt, true))
}

/// El teclado pasa a la ventana de `cx`: por `focus()` en ella o una pulsacion sobre su marco.
#[doc(hidden)] // para sillar-webapi
pub fn take(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if reach(cx, rt)? {
        regain(cx, rt)?;
    }
    Ok(())
}

/// Antes de que el elemento con foco de `cx` pase a ser `new`: mueve el teclado si hace falta.
/// `true` si con eso ya esta todo (el elemento es un marco, o el cambio se abandona).
#[doc(hidden)] // para sillar-webapi
pub fn moves(cx: &Cx, rt: &mut Runtime, new: Option<NodeId>) -> Res<bool> {
    if new.is_some() && !reach(cx, rt)? {
        return Ok(true);
    }
    let old = cx.page.borrow().focused;
    if old == new {
        return Ok(false);
    }
    regain(cx, rt)?;
    let Some((n, c)) = new.and_then(|n| Some((n, kid(cx, n)?))) else { return Ok(false) };
    release(rt, cx)?;
    if cx.page.borrow().focused.is_none() && !is_retired(&c.cx) {
        point(cx, Some(n));
        at(rt, &c.cx, |rt| window_focus_event(&c.cx, rt, true))?;
    }
    Ok(true)
}

/// La ventana del sistema se va o vuelve: avisa el documento que tiene el teclado.
#[doc(hidden)] // para sillar-webapi
pub fn switched(cx: &Cx, rt: &mut Runtime, on: bool) -> Res<()> {
    match held(cx) {
        Some(c) => switched(&c.cx, rt, on),
        None => at(rt, cx, |rt| window_switched(cx, rt, on)),
    }
}
