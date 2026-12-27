//! Lo que pasa de la ventana inicial de una emergente que va a una direccion a la del primer
//! documento que llega, si es del mismo origen. HTML, "create and initialize a Document object":
//! si el documento activo es el `about:blank` inicial y del mismo origen que el que llega, la
//! `Window` es la suya, con cuanto tiene. Aqui cada documento tiene su realm, asi que se le pasan
//! los oyentes de la ventana, sus `on*` y las propiedades que se le anadieron. Atras quedan lo
//! cambiado en los intrinsecos, los `let`/`const` y lo puesto sobre un nombre que ya tenia.
//!
//! En las que nacen en blanco no se conserva, a proposito (whatwg/html#3267; ver
//! `docs/estado/marcos.md`).

use crate::with;
use sillar_js::{RealmId, Rooted, Runtime, Value};
use sillar_url::Origin;
use sillar_webapi_core::agent::Registry;
use sillar_webapi_core::blank::in_realm;
use sillar_webapi_core::cx::{Cx, Listener};
use sillar_webapi_core::events;
use sillar_webapi_host::host::{MAX_POPUPS, WindowRef};

#[derive(Default)]
pub(crate) struct Carry {
    /// En el documento inicial de una emergente: los nombres que su ventana tenia al nacer.
    born: Option<Vec<String>>,
    /// En quien tiene la ventana: lo que se quito a la de su documento inicial.
    held: Vec<Held>,
}

struct Held {
    window: WindowRef,
    origin: Origin,
    listeners: Vec<(Listener, Rooted)>,
    /// Objeto sin prototipo con las propiedades anadidas, tal como estaban.
    added: Rooted,
    names: Vec<String>,
}

/// Apunta lo que la ventana inicial `c` trae de fabrica. Se llama en su realm.
pub(crate) fn born(c: &Cx, rt: &mut Runtime) {
    let g = rt.global_object();
    let mut names = rt.own_string_keys(g).unwrap_or_default();
    names.sort_unstable();
    with(c, |s| s.windows.carry.born = Some(names));
}

/// Su documento ya no es el inicial (`document.open`): su ventana no pasa a otro.
pub(crate) fn opened(cx: &Cx) {
    with(cx, |s| s.windows.carry.born = None);
}

/// La ventana `r` se cerro.
pub(crate) fn forget(cx: &Cx, r: &WindowRef) {
    with(cx, |s| s.windows.carry.held.retain(|h| h.window != *r));
}

/// Pasa `name` de `from` a `to` sin leerla; una que no se puede borrar (`var`), por su valor.
fn pass(rt: &mut Runtime, from: Value, to: Value, name: &str) {
    if rt.move_property(from, to, name, false).is_ok()
        && !rt.has_property(to, name).unwrap_or(true)
        && let Ok(v) = rt.get_property(from, name)
    {
        let _ = rt.define_property(to, name, v, true);
    }
}

/// `holder`, que ve la ventana como `r`, se queda con lo que tenga la del documento inicial
/// `from`, que se va. Sin efecto si `from` no lo es.
pub(crate) fn take_from(from: &Cx, rt: &mut Runtime, holder: &Cx, realm: RealmId, r: &WindowRef) {
    let Some(born) = with(from, |s| s.windows.carry.born.take()) else { return };
    let Some(own) = from.realm.get() else { return };
    let listeners = in_realm(rt, own, |rt| events::window_listeners(from, rt)).unwrap_or_default();
    let Some(window) = rt.realm_global(own) else { return };
    let mut names = rt.own_string_keys(window).unwrap_or_default();
    names.retain(|n| born.binary_search(n).is_err());
    let added = in_realm(rt, realm, |rt| {
        let o = rt.null_object(realm);
        rt.root(o)
    });
    for n in &names {
        let to = added.get(rt);
        pass(rt, window, to, n);
    }
    let origin = from.page.borrow().origin();
    forget(holder, r);
    with(holder, |s| {
        let held = &mut s.windows.carry.held;
        if held.len() >= MAX_POPUPS {
            held.remove(0);
        }
        held.push(Held { window: r.clone(), origin, listeners, added, names });
    });
}

/// El documento `cx`, el de la pagina `page`, es el primero despues del inicial (lo dice el
/// navegador): si va en la ventana de aquel y es de su origen, recibe lo que tenia. De otro
/// origen no recibe nada.
pub fn give_to(registry: &Registry, rt: &mut Runtime, page: u32, cx: &Cx) {
    let Some(realm) = cx.realm.get() else { return };
    let Some(window) = rt.realm_global(realm) else { return };
    let origin = cx.page.borrow().origin();
    for m in registry.live().into_iter().filter(|m| m.page != page) {
        let Some(r) = crate::windows::link_to(&m.cx, page) else { continue };
        let Some(h) = with(&m.cx, |s| {
            let held = &mut s.windows.carry.held;
            held.iter().position(|h| h.window == r).map(|i| held.remove(i))
        }) else {
            continue;
        };
        if !h.origin.same_origin(&origin) || crate::frames::cached(&m.cx, rt, &r) != Some(window) {
            continue;
        }
        for n in &h.names {
            let from = h.added.get(rt);
            pass(rt, from, window, n);
        }
        let _ = in_realm(rt, realm, |rt| events::add_window_listeners(cx, rt, h.listeners));
    }
}
