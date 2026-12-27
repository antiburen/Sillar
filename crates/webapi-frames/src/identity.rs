//! La ventana de un marco es el mismo objeto mientras dure su contexto de navegacion, aunque
//! cambie de documento (ver `sillar_js::Runtime::create_realm_in`). Aqui se decide cuando pasa a un
//! documento nuevo del agente y cuando deja de ser suya porque lo que muestra es de otro origen.
//!
//! Quien la guarda es quien contiene el marco (`sillar_webapi_core::blank::context`), que la olvida
//! al quitarse el elemento; si no esta en el agente, el registro de este. La de una ventana la
//! guardan quien la abrio y las que ella abrio, entre los objetos de otras ventanas.

use crate::frames::{canonical, make_view, remember};
use sillar_dom::NodeId;
use sillar_js::{RealmId, Runtime, Value};
use sillar_url::Origin;
use sillar_webapi_core::agent::{self, Registry};
use sillar_webapi_core::blank;
use sillar_webapi_core::cx::Cx;
use sillar_webapi_core::frames::frame_key;
use sillar_webapi_host::host::{FrameLink, FrameSel, NamedBase, WindowRef};

/// Un realm para el documento de `origin` que va a entrar en `registry` como el de la pagina
/// `page` (la del marco `link`, si es de uno), en la ventana que aqui ya se tiene de ella, si se
/// tiene. `None` si no caben mas realms.
pub fn create_realm(registry: &Registry, rt: &mut Runtime, page: u32, link: Option<FrameLink>, origin: &Origin) -> Option<RealmId> {
    // Un heap solo tiene documentos del mismo origen exacto: de ello depende que una ventana
    // pueda pasar de un documento a otro, y que baste una vista de otro origen para todos. Si no
    // casa, ventana nueva.
    let same = registry.live().iter().all(|m| m.cx.page.borrow().origin().same_origin(origin));
    let held = same.then_some(link).and_then(|link| match link {
        Some(link) => match registry.page(link.parent) {
            Some(parent) => blank::context(&parent.cx, rt, node(&parent.cx, link.key)?),
            None => registry.context(link.frame, rt),
        },
        None => window_held(registry, rt, page),
    });
    match held {
        Some(window) => rt.create_realm_in(window),
        None => rt.create_realm(),
    }
}

/// La ventana que ya tienen de la pagina `page` quien la abrio o las que ella abrio.
fn window_held(registry: &Registry, rt: &Runtime, page: u32) -> Option<Value> {
    registry.live().iter().filter(|m| !m.cx.dead.get()).find_map(|m| {
        let window = crate::frames::cached(&m.cx, rt, &crate::windows::link_to(&m.cx, page)?)?;
        // Si en ella sigue un documento, no se le quita.
        (rt.realm_of(window).and_then(|r| rt.realm_global(r)) != Some(window)).then_some(window)
    })
}

/// Un realm para el documento en blanco del marco `n`, sobre la ventana que el marco ya tiene.
/// Si en ella sigue un documento (una URL `javascript:` corre en uno en blanco aparte), la sigue
/// teniendo el y este va en otra: `true`.
#[inline(never)]
pub(crate) fn blank_realm(cx: &Cx, rt: &mut Runtime, n: NodeId) -> (Option<RealmId>, bool) {
    let held = blank::context(cx, rt, n);
    let taken = held.is_some_and(|w| shows_a_document(rt, w));
    let made = match held {
        Some(window) if !taken => rt.create_realm_in(window),
        _ => rt.create_realm(),
    };
    (made, taken)
}

/// La ventana de `realm` es desde ahora la del marco `n`.
#[inline(never)]
pub(crate) fn keep(cx: &Cx, rt: &mut Runtime, n: NodeId, realm: RealmId) {
    if let Some(window) = rt.realm_global(realm) {
        let root = rt.root(window);
        blank::set_context(cx, n, root);
    }
}

fn node(cx: &Cx, key: u32) -> Option<NodeId> {
    cx.doc().node_at(key as usize)
}

/// El documento `cx`, ya apuntado en su agente, es el de su marco: quien lo contiene da por suya
/// esta ventana.
pub fn installed(rt: &mut Runtime, cx: &Cx) {
    let Some((registry, _)) = agent::of(cx) else { return };
    let link = cx.page.borrow().frame.link;
    let (Some(link), Some(window)) = (link, cx.realm.get().and_then(|r| rt.realm_global(r))) else { return };
    let Some(parent) = registry.page(link.parent) else { return };
    let Some(n) = node(&parent.cx, link.key) else { return };
    let root = blank::in_realm(rt, parent.realm, |rt| rt.root(window));
    blank::set_context(&parent.cx, n, root);
}

/// El documento de `cx` se va porque su marco navega: antes de que corra nada, su ventana pasa a
/// verse como de otro origen. Si el que llega es del agente, la toma ([`create_realm`]). Un marco
/// quitado del documento la conserva con lo ultimo que tuvo.
pub fn leave(cx: &Cx, rt: &mut Runtime) {
    let Some((registry, page)) = agent::of(cx) else { return };
    let (link, index) = {
        let p = cx.page.borrow();
        (p.frame.link, p.frame.tree.as_ref().map(|t| t.self_index))
    };
    let Some(own) = cx.realm.get() else { return };
    // Si la ventana ya no muestra lo de este documento, no es suyo quitarsela a nadie.
    let Some(window) = rt.realm_global(own).filter(|w| rt.realm_of(*w) == Some(own)) else { return };
    let Some(link) = link else {
        // Una ventana: quien la abrio, o una que ella abrio, la ve desde fuera.
        let holder = registry.live().into_iter().filter(|m| m.page != page && !m.cx.dead.get()).find_map(|m| Some((crate::windows::link_to(&m.cx, page)?, m)));
        if let Some((r, m)) = holder {
            show(&m.cx, m.realm, rt, r, window);
        }
        return;
    };
    match registry.page(link.parent) {
        Some(parent) => {
            // Quitado del documento, quien lo contiene ya la olvido.
            if node(&parent.cx, link.key).and_then(|n| blank::context(&parent.cx, rt, n)) == Some(window) {
                show(&parent.cx, parent.realm, rt, WindowRef::Child(link.key), window);
            }
        }
        // Quien lo contiene es de otro origen: la guardan sus hermanos, si tiene.
        None => {
            let sibling = registry.live().into_iter().find(|m| m.page != page && !m.cx.dead.get());
            let (Some(sibling), Some(index)) = (sibling, index) else { return };
            // Como la nombra ese documento al pedir `parent.frames[i]`.
            let Some(r) = canonical(&sibling.cx, WindowRef::Named(NamedBase::Parent, FrameSel::Index(index))) else { return };
            show(&sibling.cx, sibling.realm, rt, r, window);
            let root = blank::in_realm(rt, sibling.realm, |rt| rt.root(window));
            registry.set_context(link.frame, Some(root));
        }
    }
}

/// Olvida las ventanas guardadas de marcos que ya no estan en la pestana (`alive`, lo dice el
/// navegador): quedan para quien las tenga, y nada mas las sostiene.
pub fn forget_gone(cx: &Cx, rt: &mut Runtime, alive: &[u32], next: u32) {
    let Some((registry, _)) = agent::of(cx) else { return };
    let gone = registry.forget_contexts(alive, next, rt);
    if gone.is_empty() {
        return;
    }
    for m in registry.live() {
        crate::frames::forget(&m.cx, rt, &gone);
    }
}

/// El marco `n` cargo algo: si quien guardo su ventana seguia viendo en ella un documento
/// inicial que ya no esta, desde ahora ve el que haya: otro inicial, o desde fuera.
pub(crate) fn refresh(cx: &Cx, rt: &mut Runtime, n: NodeId) {
    if let Some(window) = blank::context(cx, rt, n)
        && !rt.is_foreign_window(window)
        && !shows_a_document(rt, window)
        && blank::kid(cx, n).is_none()
        && !matches!(crate::blank::child(cx, rt, n), Ok(Some(_)))
        && let Some(realm) = cx.realm.get()
    {
        show(cx, realm, rt, WindowRef::Child(frame_key(n)), window);
    }
}

/// Pone en `window` la vista que el documento `holder` tiene de `r`, de otro origen.
pub(crate) fn show(holder: &Cx, realm: RealmId, rt: &mut Runtime, r: WindowRef, window: Value) {
    blank::in_realm(rt, realm, |rt| {
        let shown = make_view(holder, rt, r.clone(), Some(window)).is_ok_and(|view| rt.show_foreign_window(window, view));
        // Sin vista (sin memoria): aun asi no queda a la vista el documento que se fue.
        if !shown {
            rt.close_off_window(window);
        }
        let root = rt.root(window);
        remember(holder, r, root);
    });
}

/// `window` es la de un documento que sigue ahi.
pub(crate) fn shows_a_document(rt: &Runtime, window: Value) -> bool {
    !rt.is_foreign_window(window) && rt.realm_of(window).is_some_and(|realm| rt.realm_is_alive(realm))
}
