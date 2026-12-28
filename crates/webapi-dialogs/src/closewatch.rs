//! La pila de "close watchers" de una ventana (HTML): lo que cierra Escape. La comparten los
//! dialogos, los popovers `auto` y los `CloseWatcher` de los scripts.
//!
//! Contra el abuso, como la norma: los que se abren sin un gesto nuevo del usuario se juntan con
//! el anterior y un solo Escape los cierra, y `cancel` solo se puede impedir con un gesto reciente.

use crate::popover;
use sillar_dom::NodeId;
use sillar_js::{Rooted, Runtime, Value};
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::eventloop;
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_core::popover::is_open;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

/// `CloseWatcher` activos a la vez por ventana: cada uno sujeta su objeto.
const MAX_SCRIPTS: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Watch {
    Popover(NodeId),
    Dialog(NodeId),
    /// Un `CloseWatcher`, por su numero.
    Script(u32),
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
    /// Aquellos cuyo `cancel` se esta despachando.
    cancelling: Vec<Watch>,
    /// Los `CloseWatcher` activos, sujetos mientras lo estan.
    scripts: HashMap<u32, Rooted>,
    /// Lo apuntado en la senal de los que la tienen, para quitarlo cuando se acaban.
    signals: HashMap<u32, (Rooted, u64)>,
    /// El numero del ultimo `CloseWatcher` creado.
    last_script: u32,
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
        // Salen al cerrarlos o destruirlos.
        Watch::Script(_) => true,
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
    if let Watch::Script(id) = w {
        m.scripts.remove(&id);
    }
    for g in &mut m.groups {
        g.retain(|&x| x != w);
    }
    m.groups.retain(|g| !g.is_empty());
}

/// Lo cerro otra cosa (un script, un boton).
pub(crate) fn remove(cx: &Cx, rt: &mut Runtime, w: Watch) -> Res<()> {
    if let Some(m) = manager(cx, rt, false)? {
        remove_from(&m, w);
        if let Watch::Script(id) = w {
            let followed = m.borrow_mut().signals.remove(&id);
            if let Some((signal, key)) = followed {
                eventloop::remove_algo(cx, rt, signal.get(rt), key);
            }
        }
    }
    Ok(())
}

/// Abortar `signal` destruye el `CloseWatcher` `id`.
pub(crate) fn follow_signal(cx: &Cx, rt: &mut Runtime, id: u32, signal: Value) -> Res<()> {
    let Some(m) = manager(cx, rt, false)? else { return Ok(()) };
    let root = rt.root(signal);
    let key = eventloop::add_removable_algo(cx, rt, signal, Box::new(move |cx, rt| remove(cx, rt, Watch::Script(id))));
    m.borrow_mut().signals.insert(id, (root, key));
    Ok(())
}

/// El numero de un `CloseWatcher` nuevo, si cabe otro.
pub(crate) fn new_script(cx: &Cx, rt: &mut Runtime) -> Res<u32> {
    let Some(m) = manager(cx, rt, true)? else { return Ok(0) };
    let next = {
        let mut m = m.borrow_mut();
        (m.scripts.len() < MAX_SCRIPTS).then(|| {
            m.last_script = m.last_script.wrapping_add(1);
            m.last_script
        })
    };
    next.ok_or_else(|| dom_err(cx, rt, "QuotaExceededError", "Failed to construct 'CloseWatcher': Too many active CloseWatchers."))
}

/// Apila el `CloseWatcher` `id`, que es el objeto `watcher`.
pub(crate) fn add_script(cx: &Cx, rt: &mut Runtime, id: u32, watcher: Value) -> Res<()> {
    let root = rt.root(watcher);
    add(cx, rt, Watch::Script(id))?;
    if let Some(m) = manager(cx, rt, false)? {
        m.borrow_mut().scripts.insert(id, root);
    }
    Ok(())
}

/// El objeto del `CloseWatcher` `id`, si sigue activo.
pub(crate) fn script(cx: &Cx, rt: &mut Runtime, id: u32) -> Res<Option<Value>> {
    let Some(m) = manager(cx, rt, false)? else { return Ok(None) };
    let v = m.borrow().scripts.get(&id).map(|r| r.get(rt));
    Ok(v)
}

/// Los `<dialog open closedby>` que llegaron sin que cambiara su atributo (puestos en el HTML, o
/// insertados ya abiertos) establecen su watcher al pedirse un cierre (HTML «dialog setup steps»).
fn adopt(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let open: Vec<NodeId> = {
        let d = cx.doc();
        let has = |n| d.element(n).is_some_and(|e| e.is_html("dialog") && e.attr("open").is_some() && e.attr("closedby").is_some());
        d.descendants(d.root()).filter(|&n| has(n)).collect()
    };
    for n in open {
        let w = Watch::Dialog(n);
        let watched = manager(cx, rt, false)?.is_some_and(|m| m.borrow().groups.iter().any(|g| g.contains(&w)));
        if !watched && crate::dialog::closed_by(cx, n) != "none" {
            add(cx, rt, w)?;
        }
    }
    Ok(())
}

/// El dialogo abierto mas reciente de la pila.
pub(crate) fn top_dialog(cx: &Cx, rt: &mut Runtime) -> Res<Option<NodeId>> {
    adopt(cx, rt)?;
    let Some(m) = manager(cx, rt, false)? else { return Ok(None) };
    sync(cx, &m);
    let m = m.borrow();
    Ok(m.groups.iter().rev().flat_map(|g| g.iter().rev()).find_map(|w| match *w {
        Watch::Dialog(n) => Some(n),
        Watch::Popover(_) | Watch::Script(_) => None,
    }))
}

/// `cancel` en el dialogo `n`. Falso si un oyente lo impidio y podia hacerlo. `by_user`: lo pide
/// Escape o un clic fuera, y entonces impedirlo exige un gesto aun sin usar.
pub(crate) fn cancel_dialog(cx: &Cx, rt: &mut Runtime, n: NodeId, by_user: bool) -> Res<bool> {
    cancel(cx, rt, Watch::Dialog(n), by_user, |rt, can| events::fire(cx, rt, Tgt::Node(n), "cancel", false, can, by_user))
}

/// El `cancel` de `w`, que lanza `send` diciendole si se puede impedir. Falso si se impidio.
pub(crate) fn cancel(cx: &Cx, rt: &mut Runtime, w: Watch, by_user: bool, send: impl FnOnce(&mut Runtime, bool) -> Res<bool>) -> Res<bool> {
    let Some(m) = manager(cx, rt, true)? else { return Ok(true) };
    sync(cx, &m);
    let can = {
        let mut m = m.borrow_mut();
        // Pedido otra vez desde su propio `cancel`: no hace nada.
        if m.cancelling.contains(&w) {
            return Ok(false);
        }
        m.cancelling.push(w);
        !by_user || m.groups.len() <= m.extra && m.history
    };
    let ok = send(rt, can);
    let mut m = m.borrow_mut();
    m.cancelling.retain(|&x| x != w);
    let go = ok? || !can;
    if !go {
        m.history = false;
    }
    Ok(go)
}

/// Escape (o el gesto de volver): cierra el grupo de encima. Falso si no habia nada que cerrar.
pub(crate) fn close_request(cx: &Cx, rt: &mut Runtime) -> Res<bool> {
    adopt(cx, rt)?;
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
            Watch::Script(id) => {
                handled = true;
                if !crate::watcher::request_close(cx, rt, id, true)? {
                    break;
                }
            }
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
