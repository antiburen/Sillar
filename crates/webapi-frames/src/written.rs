//! `document.open()`, `write()` y `close()` sobre el documento ya analizado de una ventana, sea la
//! de la pagina o el documento en blanco de un marco (HTML, "document open steps"): se borran los
//! oyentes, se vacia y un parser creado por script escribe en el. Los scripts escritos corren en la
//! ventana; los externos se piden como los demas (ver `blank.rs` para los marcos). `close()` da en
//! el acto `DOMContentLoaded`, `load` y `pageshow`, como Chrome.
//!
//! No soportado: con el analisis de red en marcha y fuera de sus scripts, `open` no hace nada
//! (Chrome lo aborta); si quien contiene al marco es de otro origen, su elemento no vuelve a dar
//! `load`; el documento en blanco de un marco no se pinta.

use sillar_dom::{Document, NodeId};
use sillar_html::Notification;
use sillar_js::{Runtime, Value};
use sillar_webapi_core::blank::{container, in_realm, is_blank_frame, is_retired, up};
use sillar_webapi_core::cx::{Cx, DocSlot, Res};
use sillar_webapi_core::events::{self, Tgt};
use sillar_webapi_core::frames::hosts_frame;
use sillar_webapi_core::{agent, eventloop, scripts};
use std::cell::Cell;
use std::rc::Rc;

/// Abre el documento para escribir en el. `false` si este documento no lo admite: su ventana ya no
/// esta activa o se esta yendo (`beforeunload`, `pagehide`, `unload`).
#[doc(hidden)] // para sillar-webapi
pub fn open(cx: &Cx, rt: &mut Runtime) -> Res<bool> {
    if is_retired(cx) || cx.page.borrow().leaving.is_some() {
        return Ok(false);
    }
    if matches!(&*cx.doc.borrow(), DocSlot::Parsing(p) if !p.is_done()) {
        // El analisis de red, o un script de lo escrito en marcha: no hace nada. Fuera de ellos,
        // abrir lo ya abierto vuelve a empezar.
        let s = &cx.page.borrow().scripts;
        if !s.reopened || s.write_depth > 0 {
            return Ok(true);
        }
    }
    crate::carry::opened(cx);
    events::erase_listeners(cx, rt)?;
    sillar_webapi_core::domcore::clear_document(cx, rt)?;
    cx.page.borrow_mut().frame.loaded.clear();
    // La URL pasa a ser la del documento que lo abre, sin fragmento si es otro. La CSP y el
    // `sandbox` siguen siendo los de este.
    let url = caller(cx, rt).map(|p| {
        let mut u = p.page.borrow().url.clone();
        u.set_fragment(None);
        u
    });
    let srcdoc = {
        let mut page = cx.page.borrow_mut();
        let srcdoc = page.url.as_str() == "about:srcdoc";
        if let Some(u) = url {
            page.url = u;
        }
        page.ready_state = "loading";
        page.scripts.parsing = true;
        page.scripts.reopened = true;
        page.scripts.dcl_fired = false;
        page.scripts.no_frame_load = false;
        page.scripts.blocking = None;
        srcdoc
    };
    let mut slot = cx.doc.borrow_mut();
    let mut doc = match std::mem::replace(&mut *slot, DocSlot::Owned(Box::new(Document::new()))) {
        DocSlot::Owned(d) => *d,
        DocSlot::Parsing(p) => p.into_document(),
    };
    // El modo lo decide de nuevo lo que se escriba.
    doc.quirks_mode = sillar_dom::QuirksMode::NoQuirks;
    let options = sillar_html::ParserOptions { scripting: true, iframe_srcdoc: srcdoc, ..Default::default() };
    *slot = DocSlot::Parsing(Box::new(sillar_html::Parser::script_created(doc, options)));
    Ok(true)
}

/// El documento de quien llama, si es otro: uno que contiene a este o cualquiera del agente.
fn caller(cx: &Cx, rt: &Runtime) -> Option<Rc<Cx>> {
    let r = rt.caller_realm();
    if Some(r) == cx.realm.get() {
        return None;
    }
    let mut root = cx.self_rc();
    while let Some((p, _)) = up(&root) {
        if p.realm.get() == Some(r) {
            return Some(p);
        }
        root = p;
    }
    agent::of(&root)?.0.window(r).map(|x| x.1)
}

/// `document.close()`: solo cierra lo que abrio [`open`].
#[doc(hidden)] // para sillar-webapi
pub fn close(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    if !cx.page.borrow().scripts.reopened {
        return Ok(());
    }
    match &mut *cx.doc.borrow_mut() {
        DocSlot::Parsing(p) if !p.is_done() => p.close_written(),
        _ => return Ok(()),
    }
    pump(cx, rt)?;
    if done(cx) {
        // Desde un script de lo escrito el fin espera a que el parser vuelva; si no, es en el acto.
        if cx.page.borrow().scripts.write_depth > 0 {
            eventloop::queue_task(cx, Box::new(finish));
        } else {
            finish(cx, rt)?;
        }
    }
    Ok(())
}

/// Cuenta al anfitrion lo que escribio un documento abierto por script (lo del analisis de red lo
/// recoge el motor).
#[doc(hidden)] // para sillar-webapi
pub fn nodes(cx: &Cx, notes: Vec<Notification>) {
    let mut metas = Vec::new();
    cx.with_host(|h, d| {
        for note in notes {
            match note {
                Notification::ElementInserted(n) => {
                    if d.element(n).is_some_and(|e| e.is_html("meta")) {
                        metas.push(n);
                    }
                    h.node_inserted(d, n);
                }
                Notification::ElementClosed(n) => h.text_changed(d, n),
            }
        }
        // El texto anadido a lo que sigue abierto no avisa: esta todo en la rama del final.
        let mut n = d.root();
        while let Some(c) = d.get(n).and_then(|x| x.last_child()) {
            if d.element(n).is_some() {
                h.text_changed(d, n);
            }
            n = c;
        }
    });
    // Antes de que corra el script que siga.
    for n in metas {
        sillar_webapi_core::insertion::meta_policy(cx, n);
    }
}

/// [`scripts::pump_written`] contando que hay un script de lo escrito en marcha.
fn pump(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    cx.page.borrow_mut().scripts.write_depth += 1;
    let r = scripts::pump_written(cx, rt);
    cx.page.borrow_mut().scripts.write_depth -= 1;
    r
}

/// Llego un script externo de un documento escrito (o de uno en blanco): ejecuta lo que ya este
/// listo y sigue con lo escrito detras.
#[doc(hidden)] // para sillar-webapi
pub fn resume(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    // El bloqueante de un analisis de red lo ejecuta el motor.
    if cx.page.borrow().scripts.reopened && scripts::blocking_ready(cx) {
        scripts::run_blocking(cx, rt)?;
        if scripts::has_blocking(cx) {
            return Ok(());
        }
        if let DocSlot::Parsing(p) = &mut *cx.doc.borrow_mut() {
            while p.insertion_depth() > 1 {
                p.script_finished();
            }
        }
        pump(cx, rt)?;
        if done(cx) {
            finish(cx, rt)?;
        }
    }
    Ok(())
}

fn done(cx: &Cx) -> bool {
    matches!(&*cx.doc.borrow(), DocSlot::Parsing(p) if p.is_done()) && !scripts::has_blocking(cx)
}

fn finish(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    // Si entretanto se volvio a abrir, este fin ya no es el suyo.
    if !done(cx) || is_retired(cx) {
        return Ok(());
    }
    {
        let mut slot = cx.doc.borrow_mut();
        if let DocSlot::Parsing(_) = &*slot
            && let DocSlot::Parsing(p) = std::mem::replace(&mut *slot, DocSlot::Owned(Box::new(Document::new())))
        {
            *slot = DocSlot::Owned(Box::new(p.into_document()));
        }
    }
    let element_load = {
        let mut page = cx.page.borrow_mut();
        page.scripts.parsing = false;
        page.scripts.reopened = false;
        !std::mem::take(&mut page.scripts.no_frame_load)
    };
    ready_state(cx, rt, "interactive")?;
    scripts::try_finish_defer(cx, rt)?;
    // Un manejador puede haberlo abierto otra vez: el resto ya no es de este documento.
    if cx.page.borrow().scripts.reopened {
        return Ok(());
    }
    ready_state(cx, rt, "complete")?;
    cx.page.borrow_mut().load_events = true;
    // `load` se despacha en la ventana con el documento como objetivo.
    let g = rt.global_object();
    let root = cx.doc().root();
    let document: Value = cx.wrap(rt, root)?;
    let (ev, d) = events::new_trusted_event(cx, rt, "Event", "load", false, false)?;
    events::set_event_target(cx, rt, ev, document);
    sillar_webapi_core::extras::mark(cx, &cx.ex.load_start);
    events::dispatch(cx, rt, Tgt::Window, g, ev, d)?;
    sillar_webapi_core::extras::mark(cx, &cx.ex.load_end);
    if element_load
        && let Some((parent, n)) = container(cx)
        && let Some(realm) = parent.realm.get()
    {
        in_realm(rt, realm, |rt| events::fire(&parent, rt, Tgt::Node(n), "load", false, false, true))?;
    }
    if cx.page.borrow().scripts.reopened {
        return Ok(());
    }
    let (ev, d) = events::new_trusted_event(cx, rt, "PageTransitionEvent", "pageshow", false, false)?;
    events::dispatch(cx, rt, Tgt::Window, g, ev, d)?;
    sillar_webapi_core::window_api::print_after_load(cx, rt)
}

fn ready_state(cx: &Cx, rt: &mut Runtime, s: &'static str) -> Res<()> {
    cx.page.borrow_mut().ready_state = s;
    let at = if s == "interactive" { &cx.ex.interactive } else { &cx.ex.complete };
    sillar_webapi_core::extras::mark(cx, at);
    let root = cx.doc().root();
    events::fire(cx, rt, Tgt::Node(root), "readystatechange", false, false, true)?;
    Ok(())
}

/// Los `load` que caben unos dentro de otros: un oyente que vuelve a insertar su marco pide otro en
/// el acto, sin fin.
const MAX_NESTED_LOADS: u8 = 8;

thread_local!(static NESTED_LOADS: Cell<u8> = const { Cell::new(0) });

/// Quien carga los marcos termino con el documento en blanco de `n`. `true` si su `load` ya se dio
/// al insertarlo: no se repite.
#[doc(hidden)] // para sillar-webapi
pub fn blank_loaded(cx: &Cx, rt: &mut Runtime, n: NodeId) -> bool {
    if !crate::with(cx, |s| s.early.remove(&n)) {
        return false;
    }
    cx.page.borrow_mut().frame.loaded.insert(n);
    crate::blank::loaded(cx, rt, n, false);
    true
}

/// Sin `srcdoc` y sin `src`, con el vacio o con un `about:blank`.
fn starts_blank(e: &sillar_dom::Element) -> bool {
    let blank = |s: &str| {
        s.is_empty() || s.get(..11).is_some_and(|a| a.eq_ignore_ascii_case("about:blank")) && matches!(s.as_bytes().get(11), None | Some(b'?' | b'#'))
    };
    !(e.is_html("iframe") && e.attr("srcdoc").is_some()) && e.attr("src").is_none_or(|s| blank(s.trim()))
}

/// Pasos de un marco que entra en el documento. El que muestra su documento en blanco da su `load` ya,
/// sin salir de la insercion (HTML, "process the iframe attributes"): quien pone el oyente despues
/// no lo oye, y el de una navegacion posterior no se confunde con el. Los demas los avisa quien los
/// carga; los de un documento en blanco no tienen quien (no hay motor detras) y les llega en una tarea,
/// para que quien lo espera no se quede parado. `None`: los que escribio `document.write`, que no
/// pasan por los pasos de insercion.
#[doc(hidden)] // para sillar-webapi
pub fn inner_frame(cx: &Cx, rt: &mut Runtime, el: Option<NodeId>) -> Res<()> {
    if is_retired(cx) {
        return Ok(());
    }
    let inert = is_blank_frame(cx);
    let frames: Vec<NodeId> = {
        let d = cx.doc();
        let page = cx.page.borrow();
        let frame = |n: &NodeId| d.element(*n).is_some_and(hosts_frame);
        match el {
            Some(n) => Some(n).filter(frame).into_iter().collect(),
            None if inert => d.descendants(d.root()).filter(|n| frame(n) && !page.frame.loaded.contains(n)).collect(),
            None => Vec::new(),
        }
    };
    for n in frames {
        // Solo al entrar: en un documento en blanco tambien se llega aqui al cambiar su `src`, y con
        // un `load` ya dado eso es navegar.
        let now = el.is_some() && !(inert && cx.page.borrow().frame.loaded.contains(&n)) && {
            let d = cx.doc();
            d.is_connected(n) && d.element(n).is_some_and(starts_blank)
        };
        if inert {
            cx.page.borrow_mut().frame.loaded.insert(n);
        } else {
            // Lo que se sabe de cargado no cambia hasta que quien lo carga lo diga (`blank_loaded`):
            // hasta entonces, un `src` nuevo sigue mostrando el documento inicial.
            crate::with(cx, |s| if now { s.early.insert(n) } else { s.early.remove(&n) });
            if !now {
                continue;
            }
        }
        let depth = NESTED_LOADS.get();
        if now && depth < MAX_NESTED_LOADS {
            crate::blank::loaded(cx, rt, n, false);
            NESTED_LOADS.set(depth + 1);
            let fired = events::fire(cx, rt, Tgt::Node(n), "load", false, false, true);
            NESTED_LOADS.set(depth);
            fired?;
            continue;
        }
        let w = cx.wrap(rt, n)?;
        let element = rt.root(w);
        eventloop::queue_task(
            cx,
            Box::new(move |cx, rt| {
                let w = element.get(rt);
                if let Some(n) = cx.node_of(rt, w).filter(|&n| cx.doc().is_connected(n)) {
                    events::fire(cx, rt, Tgt::Node(n), "load", false, false, true)?;
                }
                Ok(())
            }),
        );
    }
    Ok(())
}
