//! La pila de "close watchers" de una ventana (HTML): lo que cierra Escape. La comparten los
//! dialogos y los popovers `auto`.
//!
//! Contra el abuso, como la norma: los que se abren sin un gesto nuevo del usuario se juntan con
//! el anterior y un solo Escape los cierra, y `cancel` solo se puede impedir con un gesto reciente.

use crate::popover;
use rsm_dom::NodeId;
use rsm_js::Runtime;
use rsm_webapi_core::cx::{Cx, Res};
use rsm_webapi_core::events::{self, Tgt};
use rsm_webapi_core::obj::ObjData;
use rsm_webapi_core::popover::is_open;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Watch {
    Popover(NodeId),
    Dialog(NodeId),
}

#[derive(Default)]
struct Manager {
    groups: Vec<Vec<Watch>>,
    /// Grupos permitidos aparte del primero: uno mas por cada gesto seguido de un watcher.
    extra: usize,
    /// El proximo gesto no suma grupo: no se ha creado ningun watcher desde el anterior.
    spent: bool,
    /// El gesto mas reciente ya contado.
    seen: Option<Instant>,
    /// Hay un gesto que aun no se ha usado para impedir un cierre.
    history: bool,
    /// Los dialogos cuyo `cancel` se esta despachando.
    cancelling: Vec<NodeId>,
}

type Shared = Rc<RefCell<Manager>>;

/// La pila de esta ventana; con `create`, se hace si no la hay.
fn manager(cx: &Cx, rt: &mut Runtime, create: bool) -> Res<Option<Shared>> {
    let v = cx.misc(rt, "closeWatchers");
    if let Some(d) = cx.obj_data(rt, v) {
        return Ok(cx.s.borrow().objs.get(d).and_then(|o| o.area::<Shared>()).cloned());
    }
    if !create {
        return Ok(None);
    }
    let m = Shared::default();
    // Objeto interno, de la clase que no se ofrece a nadie.
    let o = cx.new_obj(rt, cx.c().get("keeper"), ObjData::area_new(m.clone()))?;
    cx.set_misc(rt, "closeWatchers", o);
    Ok(Some(m))
}

/// Cuenta el gesto nuevo, si lo hubo, y olvida los watchers de lo que ya no esta abierto.
fn sync(cx: &Cx, m: &Shared) {
    let last = cx.page.borrow().last_activation;
    let mut m = m.borrow_mut();
    if last.is_some() && last != m.seen {
        m.seen = last;
        m.history = true;
        if !m.spent {
            m.spent = true;
            m.extra += 1;
        }
    }
    let d = cx.doc();
    let alive = |w: &Watch| match *w {
        Watch::Popover(n) => d.is_connected(n) && is_open(cx, n),
        Watch::Dialog(n) => d.is_connected(n) && d.attr(n, "open").is_some(),
    };
    for g in &mut m.groups {
        g.retain(alive);
    }
    m.groups.retain(|g| !g.is_empty());
}

/// Algo que Escape puede cerrar acaba de abrirse.
pub(crate) fn add(cx: &Cx, rt: &mut Runtime, w: Watch) -> Res<()> {
    let Some(m) = manager(cx, rt, true)? else { return Ok(()) };
    sync(cx, &m);
    remove_from(&m, w);
    let mut m = m.borrow_mut();
    let full = m.groups.len() > m.extra;
    match m.groups.last_mut() {
        Some(last) if full => last.push(w),
        _ => m.groups.push(vec![w]),
    }
    m.spent = false;
    Ok(())
}

fn remove_from(m: &Shared, w: Watch) {
    let mut m = m.borrow_mut();
    for g in &mut m.groups {
        g.retain(|&x| x != w);
    }
    m.groups.retain(|g| !g.is_empty());
}

/// Lo cerro otra cosa (un script, un boton).
pub(crate) fn remove(cx: &Cx, rt: &mut Runtime, w: Watch) -> Res<()> {
    if let Some(m) = manager(cx, rt, false)? {
        remove_from(&m, w);
    }
    Ok(())
}

/// El dialogo abierto mas reciente de la pila.
pub(crate) fn top_dialog(cx: &Cx, rt: &mut Runtime) -> Res<Option<NodeId>> {
    let Some(m) = manager(cx, rt, false)? else { return Ok(None) };
    sync(cx, &m);
    let m = m.borrow();
    Ok(m.groups.iter().rev().flat_map(|g| g.iter().rev()).find_map(|w| match *w {
        Watch::Dialog(n) => Some(n),
        Watch::Popover(_) => None,
    }))
}

/// `cancel` en el dialogo `n`. Falso si un oyente lo impidio y podia hacerlo. `by_user`: lo pide
/// Escape o un clic fuera, y entonces impedirlo exige un gesto aun sin usar.
pub(crate) fn cancel_dialog(cx: &Cx, rt: &mut Runtime, n: NodeId, by_user: bool) -> Res<bool> {
    let Some(m) = manager(cx, rt, true)? else { return Ok(true) };
    sync(cx, &m);
    let can = {
        let mut m = m.borrow_mut();
        // Pedido otra vez desde su propio `cancel`: no hace nada.
        if m.cancelling.contains(&n) {
            return Ok(false);
        }
        m.cancelling.push(n);
        !by_user || m.groups.len() <= m.extra && m.history
    };
    let ok = events::fire(cx, rt, Tgt::Node(n), "cancel", false, can, by_user);
    let mut m = m.borrow_mut();
    m.cancelling.retain(|&x| x != n);
    let go = ok? || !can;
    if !go {
        m.history = false;
    }
    Ok(go)
}

/// Escape (o el gesto de volver): cierra el grupo de encima. Falso si no habia nada que cerrar.
pub(crate) fn close_request(cx: &Cx, rt: &mut Runtime) -> Res<bool> {
    let Some(m) = manager(cx, rt, false)? else { return Ok(false) };
    sync(cx, &m);
    let Some(group) = m.borrow().groups.last().cloned() else { return Ok(false) };
    let mut handled = false;
    for &w in group.iter().rev() {
        match w {
            Watch::Popover(n) => {
                handled = true;
                popover::hide(cx, rt, n, true, false)?;
            }
            // Con `closedby=none` Escape no hace nada, ni cierra lo de debajo.
            Watch::Dialog(n) if crate::dialog::closed_by(cx, n) == "none" => {}
            Watch::Dialog(n) => {
                handled = true;
                if !crate::dialog::dialog_request_close(cx, rt, n, None, true, None)? {
                    break;
                }
            }
        }
    }
    let mut m = m.borrow_mut();
    m.extra = m.extra.saturating_sub(1);
    Ok(handled)
}
