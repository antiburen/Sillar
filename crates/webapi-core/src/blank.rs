//! Ventanas de un mismo runtime: el registro de los documentos iniciales `about:blank` de los
//! marcos (realms del runtime de quien los contiene) y a cual pertenece cada objeto. Lo consulta
//! cada metodo de la plataforma, por eso esta en el nucleo; crear esos documentos, ponerlos al
//! dia y darles `parent` y `top` es de `sillar-webapi-frames`.

use crate::cx::{Cx, Res};
use sillar_dom::{Document, NodeId};
use sillar_js::{CallInfo, HostResult, RealmId, Rooted, Runtime, Value};
use sillar_webapi_host::host::{BlankSandbox, ImageState, RequestId, WsId};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::{Rc, Weak};

#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Child {
    pub cx: Rc<Cx>,
    pub realm: RealmId,
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Blank {
    /// Ordenadas: sus fotogramas corren siempre en el mismo orden.
    kids: RefCell<BTreeMap<NodeId, Child>>,
    /// El objeto `window` del contexto de navegacion de cada elemento de marco, desde que se
    /// entrega por primera vez hasta que el elemento sale del documento.
    contexts: RefCell<HashMap<NodeId, Rooted>>,
    /// El nombre del contexto de cada marco cuando no es el de su atributo `name`: se le pone al
    /// insertarlo, y despues solo lo cambia `window.name` desde dentro o desde fuera.
    renamed: RefCell<HashMap<NodeId, String>>,
    /// Si esta ventana es el documento en blanco de un marco: quien la contiene y el elemento.
    up: RefCell<Option<(Weak<Cx>, NodeId)>>,
    /// Su marco salio del documento: su contexto de navegacion ya no existe.
    discarded: Cell<bool>,
    /// Peticiones que hacen las ventanas en blanco por esta, que es quien tiene red: la
    /// respuesta llega aqui y es de ellas. Lo mismo sus `WebSocket`.
    forwarded: RefCell<HashMap<RequestId, Child>>,
    sockets: RefCell<HashMap<WsId, Child>>,
    /// Lo mismo de sus archivos (`fs_call`), por su numero de peticion y hasta la respuesta,
    /// tambien si su marco ya salio.
    files: RefCell<HashMap<u32, Child>>,
    /// Los documentos en blanco que hablan con el navegador (IndexedDB, Cache Storage) por esta,
    /// por su numero de contexto.
    channels: RefCell<HashMap<u32, Child>>,
    /// En un documento en blanco: el `sandbox` de su elemento cuando se creo.
    sandbox: Cell<BlankSandbox>,
    /// Marcos cuyo `sandbox` cambio con su documento ya puesto o pedido.
    frozen: RefCell<HashMap<NodeId, Frozen>>,
    /// URL `javascript:` que ya ejecuto cada marco.
    javascript: RefCell<HashMap<NodeId, String>>,
    /// En un documento en blanco: elementos cuyo recurso hay que pedir (`true`: aunque no
    /// cambie de URL).
    pending: RefCell<(Vec<NodeId>, HashMap<NodeId, bool>)>,
    /// En un documento en blanco: lo que cada elemento pidio y como acabo.
    images: RefCell<HashMap<NodeId, ImageState>>,
    /// En la ventana de verdad: las peticiones en vuelo de sus documentos en blanco (la ultima
    /// clave dada y, por clave, el documento, el elemento y la URL).
    loads: RefCell<(u32, HashMap<u32, (RealmId, NodeId, String)>)>,
}

/// El `sandbox` de un marco cuyo atributo ya no es el que era.
struct Frozen {
    /// El que rige el documento que hay.
    governs: Option<String>,
    /// El que habia al pedirse el ultimo documento, si se pidio alguno despues del cambio.
    asked: Option<Option<String>>,
}

fn attribute(cx: &Cx, n: NodeId) -> Option<String> {
    cx.doc().element(n).and_then(|e| e.attr("sandbox")).map(str::to_string)
}

/// El `sandbox` que rige el documento del marco `n`: como en Chrome, el que tenia su elemento al
/// insertarse (o al pedirse el documento), aunque el atributo cambie despues.
#[doc(hidden)] // para sillar-webapi-frames
pub fn frame_sandbox(cx: &Cx, n: NodeId) -> Option<String> {
    match cx.blank.frozen.borrow().get(&n) {
        Some(f) => f.governs.clone(),
        None => attribute(cx, n),
    }
}

/// El `sandbox` del documento que se esta pidiendo para el marco `n`: como en Chrome, el que habia
/// al pedirlo (al insertarlo o al ponerle `src` o `srcdoc`), no el que quede cuando se atiende.
#[doc(hidden)] // para sillar-webapi
pub fn requested_sandbox(cx: &Cx, n: NodeId) -> Option<String> {
    match cx.blank.frozen.borrow().get(&n) {
        Some(f) => f.asked.as_ref().unwrap_or(&f.governs).clone(),
        None => attribute(cx, n),
    }
}

/// Ahora se pide un documento para el marco `n`.
#[doc(hidden)] // para sillar-webapi
pub fn note_frame_request(cx: &Cx, n: NodeId) {
    let now = attribute(cx, n);
    // Lo que se pide ahora puede volver a ser un documento en blanco.
    {
        let mut page = cx.page.borrow_mut();
        page.frame.replaced.remove(&n);
        page.frame.away.remove(&n);
    }
    if let Some(f) = cx.blank.frozen.borrow_mut().get_mut(&n) {
        f.asked = Some(now);
    }
}

/// Lo pedido para el marco `n` no llego a cargar (204, una descarga, `stop()`): sigue con lo que
/// tenia.
#[doc(hidden)] // para sillar-webapi
pub fn note_frame_kept(cx: &Cx, n: NodeId) {
    cx.page.borrow_mut().frame.away.remove(&n);
}

/// El atributo `name` de `n` acaba de cambiar; valia `old`.
pub(crate) fn frame_attribute_changed(cx: &Cx, n: NodeId, name: &str, old: Option<&str>) {
    let d = cx.doc();
    let Some(e) = d.element(n).filter(|e| e.is_html("iframe") && d.is_connected(n)) else { return };
    match name {
        "name" => {
            cx.blank.renamed.borrow_mut().entry(n).or_insert_with(|| old.unwrap_or_default().to_string());
        }
        "sandbox" => {
            cx.blank.frozen.borrow_mut().entry(n).or_insert_with(|| Frozen { governs: old.map(str::to_string), asked: None });
        }
        "src" | "srcdoc" if !(name == "src" && runs_in_place(e)) => note_frame_request(cx, n),
        _ => {}
    }
}

/// El `src` del elemento es una URL `javascript:`: corre en el documento que hay, no pide otro.
fn runs_in_place(e: &sillar_dom::Element) -> bool {
    e.attr("src").is_some_and(|s| s.trim_start().get(..11).is_some_and(|p| p.eq_ignore_ascii_case("javascript:")))
}

/// El marco `n` termino de cargar; `again`, no es su primera carga. Con un documento nuevo rige el
/// `sandbox` de ahora: `true` si no es el que regia.
#[doc(hidden)] // para sillar-webapi-frames
pub fn renew_sandbox(cx: &Cx, n: NodeId, again: bool) -> bool {
    let d = cx.doc();
    let Some(e) = d.element(n) else { return false };
    let mut frozen = cx.blank.frozen.borrow_mut();
    if !frozen.get(&n).is_some_and(|f| f.asked.is_some() || again && !runs_in_place(e)) {
        return false;
    }
    let then = frozen.remove(&n).and_then(|f| f.governs);
    then.as_deref() != e.attr("sandbox")
}

/// Elementos que un documento en blanco puede tener esperando a pedirse.
const MAX_PENDING: usize = 1 << 16;

/// El recurso del elemento `n` de `cx` puede haber cambiado.
#[doc(hidden)] // para sillar-webapi-frames
pub fn want_resource(cx: &Cx, n: NodeId, forced: bool) {
    let (order, forced_of) = &mut *cx.blank.pending.borrow_mut();
    if let Some(f) = forced_of.get_mut(&n) {
        *f |= forced;
    } else if order.len() < MAX_PENDING {
        order.push(n);
        forced_of.insert(n, forced);
    }
}

#[doc(hidden)] // para sillar-webapi-frames
pub fn take_resources(cx: &Cx) -> Vec<(NodeId, bool)> {
    let (order, forced_of) = std::mem::take(&mut *cx.blank.pending.borrow_mut());
    order.into_iter().map(|n| (n, forced_of.get(&n) == Some(&true))).collect()
}

/// Lo que se sabe del recurso del elemento `n` del documento en blanco `cx`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn resource(cx: &Cx, n: NodeId) -> Option<ImageState> {
    cx.blank.images.borrow().get(&n).cloned()
}

#[doc(hidden)] // para sillar-webapi-frames
pub fn set_resource(cx: &Cx, n: NodeId, state: ImageState) {
    cx.blank.images.borrow_mut().insert(n, state);
}

/// Apunta en la ventana de verdad, `cx`, una peticion del documento de `realm`; su clave.
#[doc(hidden)] // para sillar-webapi-frames
pub fn track_load(cx: &Cx, realm: RealmId, n: NodeId, url: &str) -> u32 {
    let mut l = cx.blank.loads.borrow_mut();
    l.0 = l.0.wrapping_add(1);
    let id = l.0;
    l.1.insert(id, (realm, n, url.to_string()));
    id
}

#[doc(hidden)] // para sillar-webapi-frames
pub fn take_load(cx: &Cx, id: u32) -> Option<(RealmId, NodeId, String)> {
    cx.blank.loads.borrow_mut().1.remove(&id)
}

/// Apunta que la respuesta a `id`, pedida por `cx`, es de `child`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn forward(cx: &Cx, id: RequestId, child: Child) {
    cx.blank.forwarded.borrow_mut().insert(id, child);
}

/// La ventana en blanco que pidio `id` por `cx`; con `end`, la peticion ha terminado.
#[doc(hidden)] // para sillar-webapi
pub fn forwarded(cx: &Cx, id: RequestId, end: bool) -> Option<Child> {
    let mut m = cx.blank.forwarded.borrow_mut();
    if end { m.remove(&id) } else { m.get(&id).cloned() }
}

/// Lo que llegue de `id` ya no es de ninguna ventana en blanco de `cx`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn unforward(cx: &Cx, id: RequestId) {
    cx.blank.forwarded.borrow_mut().remove(&id);
}

/// Como [`forward`], de una peticion de archivos.
#[doc(hidden)] // para sillar-webapi-frames
pub fn forward_files(cx: &Cx, request: u32, child: Child) {
    cx.blank.files.borrow_mut().insert(request, child);
}

/// Como [`forwarded`], de una peticion de archivos.
#[doc(hidden)] // para sillar-webapi-fsaccess
pub fn forwarded_files(cx: &Cx, request: u32, end: bool) -> Option<Child> {
    let mut m = cx.blank.files.borrow_mut();
    if end { m.remove(&request) } else { m.get(&request).cloned() }
}

/// Como [`forward`], de un `WebSocket`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn forward_socket(cx: &Cx, id: WsId, child: Child) {
    cx.blank.sockets.borrow_mut().insert(id, child);
}

/// Como [`forwarded`], de un `WebSocket`.
#[doc(hidden)] // para sillar-webapi
pub fn forwarded_socket(cx: &Cx, id: WsId, end: bool) -> Option<Child> {
    let mut m = cx.blank.sockets.borrow_mut();
    if end { m.remove(&id) } else { m.get(&id).cloned() }
}

/// Marca de los numeros de contexto de los documentos en blanco: aparte de los de los workers,
/// que se cuentan desde uno.
#[doc(hidden)] // para sillar-webapi-frames
pub const BLANK_CONTEXT: u32 = 1 << 30;

/// Lo que el navegador conteste al contexto `ctx` es de `child`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn open_channel(cx: &Cx, ctx: u32, child: Child) {
    cx.blank.channels.borrow_mut().insert(ctx, child);
}

/// La ventana en blanco que habla por `cx` con el contexto `ctx`.
#[doc(hidden)] // para sillar-webapi
pub fn channel(cx: &Cx, ctx: u32) -> Option<Rc<Cx>> {
    cx.blank.channels.borrow().get(&ctx).map(|c| c.cx.clone())
}

/// Apunta la URL `javascript:` que va a ejecutar el marco `n`; `false` si ya la ejecuto.
#[doc(hidden)] // para sillar-webapi-frames
pub fn note_javascript(cx: &Cx, n: NodeId, url: &str) -> bool {
    cx.blank.javascript.borrow_mut().insert(n, url.to_string()).as_deref() != Some(url)
}

/// Esta ventana es el documento inicial en blanco de un marco.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_blank_frame(cx: &Cx) -> bool {
    cx.blank.up.borrow().is_some()
}

/// Esta ventana era el documento en blanco de un marco que ya se retiro (ella o uno de los que
/// la contienen): no esta activa, aunque alguien conserve sus objetos.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_retired(cx: &Cx) -> bool {
    let Some((up, n)) = cx.blank.up.borrow().clone() else { return false };
    let Some(parent) = up.upgrade() else { return true };
    let shown = parent.blank.kids.borrow().get(&n).is_some_and(|c| std::ptr::eq(Rc::as_ptr(&c.cx), cx));
    !shown || is_retired(&parent)
}

/// La ventana ya no tiene contexto de navegacion (su marco salio del documento, o se retiro su
/// documento): `closed` es `true`, y `parent`, `top`, `frameElement` y `defaultView`, `null`,
/// aunque su codigo siga corriendo para quien conserve sus objetos.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_discarded(cx: &Cx) -> bool {
    // El de un marco de otro proceso lo sabe el anfitrion: su codigo seguia parado mientras se quitaba.
    cx.dead.get() || cx.blank.discarded.get() || cx.host.try_borrow_mut().is_ok_and(|mut h| h.navigable_gone())
}

/// El nombre del contexto del marco `n`, si no es el de su atributo.
#[doc(hidden)] // para sillar-webapi-frames
pub fn context_name(cx: &Cx, n: NodeId) -> Option<String> {
    cx.blank.renamed.borrow().get(&n).cloned()
}

/// El marco que se llama `name`: `indexed`, el primero cuyo atributo lo dice, salvo que su contexto
/// se llame ya de otra forma, o el primero de los que se llaman asi sin decirlo su atributo.
pub(crate) fn frame_named(cx: &Cx, name: &str, indexed: Option<NodeId>) -> Option<NodeId> {
    let renamed = cx.blank.renamed.borrow();
    if renamed.is_empty() {
        return indexed;
    }
    let by_attribute = indexed.filter(|n| renamed.get(n).is_none_or(|v| v == name));
    let d = cx.doc();
    renamed.iter().filter(|(n, v)| *v == name && d.is_connected(**n)).map(|(n, _)| *n).chain(by_attribute).reduce(|a, b| d.earlier(a, b))
}

/// `window.name` de `cx` acaba de cambiar: si es la ventana de un marco, su contexto se llama ya
/// asi para quien lo contiene.
#[doc(hidden)] // interno de sillar-webapi
pub fn renamed(cx: &Cx, name: &str) {
    if let Some((parent, n)) = up(cx).or_else(|| member_parent(cx)) {
        parent.blank.renamed.borrow_mut().insert(n, name.to_string());
    }
}

/// Ejecuta `f` con `realm` activo. Si el realm ya no existe, en el activo.
#[doc(hidden)] // interno de sillar-webapi
pub fn in_realm<R>(rt: &mut Runtime, realm: RealmId, f: impl FnOnce(&mut Runtime) -> R) -> R {
    let prev = rt.enter_realm(realm);
    let r = f(rt);
    if let Some(p) = prev {
        rt.enter_realm(p);
    }
    r
}

/// Retira la ventana en blanco del marco `n`, si la hay.
#[doc(hidden)] // para sillar-webapi-frames
pub fn close(cx: &Cx, rt: &mut Runtime, n: NodeId) {
    let gone = cx.blank.kids.borrow_mut().remove(&n);
    if let Some(c) = gone {
        // Si el elemento sigue en el documento, es que ya muestra otro: el contexto es el mismo.
        drop_child(rt, c, !cx.doc().is_connected(n));
    }
}

fn drop_child(rt: &mut Runtime, c: Child, discarded: bool) {
    c.cx.blank.discarded.set(discarded);
    // Primero sus propios marcos, que desaparecen con su documento.
    let kids = std::mem::take(&mut *c.cx.blank.kids.borrow_mut()).into_values();
    for k in kids {
        drop_child(rt, k, true);
    }
    if let Ok(mut h) = c.cx.host.try_borrow_mut() {
        h.retire_frame();
    }
    // Lo que pedia se corta, y lo que aun llegue ya no es de nadie.
    let top = root(&c.cx);
    top.blank.forwarded.borrow_mut().retain(|_, k| k.realm != c.realm);
    top.blank.sockets.borrow_mut().retain(|_, k| k.realm != c.realm);
    // El navegador suelta los canales y locks de quien hablo con el desde aqui.
    let spoke: Vec<u32> = top.blank.channels.borrow().iter().filter(|(_, k)| k.realm == c.realm).map(|(ctx, _)| *ctx).collect();
    top.blank.channels.borrow_mut().retain(|_, k| k.realm != c.realm);
    if let Ok(mut h) = top.host.try_borrow_mut() {
        for ctx in spoke {
            h.coord_send(ctx, crate::host::CoordOp::Gone);
        }
    }
    crate::worker::retire(&c.cx);
    in_realm(rt, c.realm, |rt| (crate::areas::areas().net_retired)(&c.cx, rt));
    // El navegador cierra lo que tuviera abierto (como al terminar un worker).
    if c.cx.idb.installed.get() {
        let mut gone = Vec::new();
        sillar_idb::tlv::frame(&sillar_idb::Item::List(vec![sillar_idb::Item::Num(f64::from(sillar_idb::engine::op::GONE))]), &mut gone);
        c.cx.host().idb_send(0, gone);
    }
    (crate::areas::areas().cache_retired)(&c.cx);
    rt.remove_realm(c.realm);
}

/// Retira las ventanas de los marcos de esta ventana que han salido del documento.
pub(crate) fn close_disconnected(cx: &Cx, rt: &mut Runtime) {
    detach_members(cx, rt);
    // Vuelto a insertar, el marco toma el `sandbox` que tenga entonces.
    cx.blank.frozen.borrow_mut().retain(|&n, _| cx.doc().is_connected(n));
    cx.blank.contexts.borrow_mut().retain(|&n, _| cx.doc().is_connected(n));
    cx.blank.renamed.borrow_mut().retain(|&n, _| cx.doc().is_connected(n));
    // Vuelto a insertar, el marco empieza por su documento inicial.
    {
        let mut page = cx.page.borrow_mut();
        page.frame.replaced.retain(|&n| cx.doc().is_connected(n));
        page.frame.away.retain(|&n| cx.doc().is_connected(n));
    }
    let gone: Vec<NodeId> = {
        let kids = cx.blank.kids.borrow();
        if kids.is_empty() {
            return;
        }
        let d = cx.doc();
        kids.keys().copied().filter(|&n| !d.is_connected(n)).collect()
    };
    for n in gone {
        close(cx, rt, n);
    }
}

/// Los marcos del agente cuyo elemento salio del documento quedan inertes en el acto, como en
/// los navegadores: el integrador los desecha despues (con sus oyentes de salida).
fn detach_members(cx: &Cx, rt: &mut Runtime) {
    let gone: Vec<(u32, u32)> = {
        let page = cx.page.borrow();
        let children = page.frame.tree.as_ref().map_or(&[][..], |t| &t.same_children);
        if children.is_empty() && page.frame.loaded.is_empty() {
            return;
        }
        let d = cx.doc();
        // Por la clave y no por la lista que habia al llegar el arbol: entonces el documento
        // puede no haber estado a mano.
        let shown = |key: u32| d.node_at(key as usize).is_some_and(|n| d.element(n).is_some_and(crate::frames::hosts_frame) && d.is_connected(n));
        children.iter().copied().filter(|&(key, _)| !shown(key)).collect()
    };
    {
        let d = cx.doc();
        cx.page.borrow_mut().frame.loaded.retain(|&n| d.is_connected(n));
    }
    let mut left = Vec::new();
    for (key, page) in gone {
        let Some(m) = crate::agent::member(cx, page) else { continue };
        // Tambien los del agente que cuelgan de el.
        let below: Vec<u32> = {
            let own = cx.page.borrow();
            own.frame.tree.as_ref().map_or_else(Vec::new, |t| t.same_grandchildren.iter().filter(|g| g.0 == key).map(|g| g.1.1).collect())
        };
        let inside: Vec<u32> = m.cx.page.borrow().frame.tree.as_ref().map_or_else(Vec::new, |t| t.same_children.iter().map(|x| x.1).collect());
        for other in below.into_iter().chain(inside).filter_map(|p| crate::agent::member(cx, p)) {
            crate::agent::detach(&other.cx);
            left.push(other);
        }
        crate::agent::detach(&m.cx);
        cx.host().frame_removed(key);
        left.push(m);
    }
    // Con todo ya desprendido: corren oyentes de la pagina.
    for m in left {
        (crate::areas::areas().navigation_detached)(cx, &m.cx, rt);
    }
}

/// La ventana del contexto de navegacion del marco `n`, si ya se entrego.
#[doc(hidden)] // para sillar-webapi-frames
pub fn context(cx: &Cx, rt: &Runtime, n: NodeId) -> Option<Value> {
    cx.blank.contexts.borrow().get(&n).map(|w| w.get(rt))
}

/// Apunta `window` como la del marco `n`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn set_context(cx: &Cx, n: NodeId, window: Rooted) {
    cx.blank.contexts.borrow_mut().insert(n, window);
}

/// Ventana en blanco ya creada para el marco `n`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn kid(cx: &Cx, n: NodeId) -> Option<Child> {
    cx.blank.kids.borrow().get(&n).cloned()
}

/// Los elementos de `cx` que tienen ventana en blanco.
#[doc(hidden)] // para sillar-webapi-frames
pub fn kid_nodes(cx: &Cx) -> Vec<NodeId> {
    cx.blank.kids.borrow().keys().copied().collect()
}

/// Apunta `ch`, recien creada, como la ventana en blanco del marco `n` de `cx`.
#[doc(hidden)] // para sillar-webapi-frames
pub fn adopt(cx: &Cx, n: NodeId, ch: Child) {
    *ch.cx.blank.up.borrow_mut() = Some((cx.me.borrow().clone(), n));
    cx.blank.kids.borrow_mut().insert(n, ch);
}

/// Ventanas en blanco de esta, sin las de sus marcos.
#[doc(hidden)] // para sillar-webapi-frames
pub fn children(cx: &Cx) -> Vec<Child> {
    cx.blank.kids.borrow().values().cloned().collect()
}

/// Todas las ventanas en blanco que cuelgan de esta, a cualquier profundidad.
#[doc(hidden)] // interno de sillar-webapi
pub fn descendants(cx: &Cx) -> Vec<Child> {
    let mut out = children(cx);
    let mut i = 0;
    while i < out.len() {
        let more = children(&out[i].cx);
        out.extend(more);
        i += 1;
    }
    out
}

/// Las ventanas en blanco que cuelgan de esta en un orden en el que HTML deja recorrer los
/// documentos al actualizar el renderizado: quien contiene antes que lo contenido, y los hermanos
/// por el orden de sus marcos en el documento.
#[doc(hidden)] // interno de sillar-webapi
pub fn render_order(cx: &Cx) -> Vec<Child> {
    let sorted = |cx: &Cx| {
        let mut kids: Vec<(NodeId, Child)> = cx.blank.kids.borrow().iter().map(|(n, c)| (*n, c.clone())).collect();
        if kids.len() > 1 {
            let d = cx.doc();
            kids.sort_by_cached_key(|k| tree_position(&d, k.0));
        }
        kids.into_iter().map(|k| k.1)
    };
    let mut out: Vec<Child> = sorted(cx).collect();
    let mut i = 0;
    while i < out.len() {
        let more = sorted(&out[i].cx);
        out.extend(more);
        i += 1;
    }
    out
}

/// El lugar de `n` en el orden de arbol que entra en las sombras, como camino desde la raiz.
fn tree_position(d: &Document, mut n: NodeId) -> Vec<usize> {
    let mut path = Vec::new();
    while let Some(parent) = d.shadow_including_parent(n) {
        // La raiz de sombra va justo tras su anfitrion, antes que los hijos de este.
        let at = if d.shadow_host(n).is_some() { 0 } else { std::iter::successors(Some(n), |&s| d.get(s).and_then(|x| x.prev_sibling())).count() };
        path.push(at);
        n = parent;
    }
    path.reverse();
    path
}

/// La ventana de verdad en la que esta `cx`: ella misma si no es un documento en blanco.
#[doc(hidden)] // para sillar-webapi-frames
pub fn root(cx: &Cx) -> Rc<Cx> {
    let mut top = cx.self_rc();
    while let Some((p, _)) = up(&top) {
        top = p;
    }
    top
}

/// La ventana y las que comparten origen con ella por ser una el documento en blanco de un marco
/// de otra: la de mas arriba y todas las que cuelgan de ella.
pub fn family(cx: &Cx) -> Vec<Rc<Cx>> {
    let top = root(cx);
    let below = descendants(&top);
    std::iter::once(top).chain(below.into_iter().map(|c| c.cx)).collect()
}

/// Las que comparten la activacion del usuario: la familia y, con una ventana flotante de
/// documento, la de ella (o la de quien la pidio).
#[doc(hidden)] // interno de sillar-webapi
pub fn activation_family(cx: &Cx) -> Vec<Rc<Cx>> {
    let mut all = family(cx);
    let peer = all.first().and_then(|top| top.page.borrow().pip_peer.as_ref().and_then(Weak::upgrade));
    all.extend(peer.iter().flat_map(|p| family(p)));
    all
}

/// Ventana del mismo runtime a la que pertenece `this` si es de otro realm (un documento en
/// blanco o quien lo contiene). Un metodo de la plataforma acepta como `this` cualquier objeto de
/// su interfaz aunque venga de otro realm, asi que se atiende con la ventana duena del objeto; la
/// comprobacion de interfaz la sigue haciendo el propio metodo. Solo realms de este runtime.
#[doc(hidden)] // interno de sillar-webapi
pub fn owner_of(cx: &Cx, rt: &Runtime, this: Value) -> Option<(Rc<Cx>, RealmId)> {
    owner_from(cx, rt, this, false)
}

/// Como [`owner_of`]; con `closed`, tambien desde una ventana cerrada (el `this` de sus metodos).
fn owner_from(cx: &Cx, rt: &Runtime, this: Value, closed: bool) -> Option<(Rc<Cx>, RealmId)> {
    let mine = cx.realm.get()?;
    let r = rt.realm_of(this)?;
    // Una ventana cerrada ya no alcanza a las demas, ni las demas a ella; salvo sus metodos sobre
    // objetos de una abierta: un nodo creado en un marco y movido a la pagina conserva el
    // prototipo del marco aunque este se quite (como en los demas navegadores).
    if r == mine || !(closed || rt.realm_is_alive(mine)) || !rt.realm_is_alive(r) {
        return None;
    }
    let mut root = cx.self_rc();
    while let Some((p, _)) = up(&root) {
        root = p;
    }
    if root.realm.get() == Some(r) {
        return Some((root, r));
    }
    if let Some(c) = descendants(&root).into_iter().find(|c| c.realm == r) {
        return Some((c.cx, r));
    }
    // Otro documento del agente, o uno en blanco suyo.
    crate::agent::of(&root)?.0.window(r).map(|x| (x.1, r))
}

/// La ventana cuyas tablas y ranuras entienden un objeto de la plataforma (ver [`holder`]).
#[doc(hidden)] // interno de sillar-webapi
pub enum Holder<'a> {
    Here(&'a Cx),
    There(Rc<Cx>, RealmId),
}

impl std::ops::Deref for Holder<'_> {
    type Target = Cx;
    fn deref(&self) -> &Cx {
        match self {
            Holder::Here(cx) => cx,
            Holder::There(cx, _) => cx,
        }
    }
}

impl Holder<'_> {
    /// Ejecuta `f` con esa ventana y su realm activo: lo que se cree es suyo.
    pub fn enter<R>(&self, rt: &mut Runtime, f: impl FnOnce(&Cx, &mut Runtime) -> R) -> R {
        match self {
            Holder::Here(cx) => f(cx, rt),
            Holder::There(cx, realm) => in_realm(rt, *realm, |rt| f(cx, rt)),
        }
    }
}

/// La marca de un objeto de la plataforma es lo que guarda de el su ventana. Pasado como argumento a
/// otra del mismo runtime (quien lo pasa ya podia tocar a la suya: un documento de otro origen no
/// llega a tenerlo) sigue siendo lo que es, y hay que mirarlo en la suya. `cx` si `v` es suyo o no
/// es de ninguna que se alcance.
#[doc(hidden)] // interno de sillar-webapi
pub fn holder<'a>(cx: &'a Cx, rt: &Runtime, v: Value) -> Holder<'a> {
    let other = rt.host_data(v).is_some().then(|| owner_of(cx, rt, v)).flatten();
    // Quien comparte runtime sin compartir origen (un marco aislado en blanco) no cuenta.
    match other.filter(|(other, _)| other.page.borrow().origin().same_origin(&cx.page.borrow().origin())) {
        Some((other, realm)) => Holder::There(other, realm),
        None => Holder::Here(cx),
    }
}

/// Ejecuta `f` con la ventana duena de `this` (ver [`owner_of`]) y su realm activo.
pub fn as_owner(cx: &Rc<Cx>, rt: &mut Runtime, this: Value, f: impl FnOnce(&Cx, &mut Runtime) -> HostResult) -> HostResult {
    // Se monta una copia de esta funcion por miembro: lo que no es del camino corriente (un objeto
    // de este documento) va fuera.
    let local = cx.realm.get().is_some_and(|mine| rt.is_plain_of(this, mine));
    let other = if local { None } else { elsewhere(cx, rt, this)? };
    match other {
        Some((other, realm)) => in_realm(rt, realm, |rt| f(&other, rt)),
        None => f(cx, rt),
    }
}

/// La ventana, si no es `cx`, con la que atender a un `this` que no es un objeto corriente suyo.
#[inline(never)]
fn elsewhere(cx: &Cx, rt: &mut Runtime, this: Value) -> Result<Option<(Rc<Cx>, RealmId)>, Value> {
    let this = if this.is_nullish() { own_window(cx, rt, this) } else { this };
    if rt.is_foreign_window(this) {
        return Err(denied(cx, rt));
    }
    Ok(owner_from(cx, rt, this, true))
}

/// `postMessage`, `focus`, `blur` y `close` guardados de un documento cuyo marco se fue a otro
/// origen: la norma los deja usar, y hacen lo que los de la ventana que hay. `None` si `this` no es
/// una ventana de otro origen.
pub(crate) fn foreign_method(cx: &Cx, rt: &mut Runtime, name: &str, call: &CallInfo) -> Option<HostResult> {
    let this = if call.this.is_nullish() { own_window(cx, rt, call.this) } else { call.this };
    if !rt.is_foreign_window(this) {
        return None;
    }
    Some(rt.get_property(this, name).and_then(|f| rt.call_function(f, this, &call.args)).map_err(|e| cx.jerr(e)))
}

/// Sin receptor vale la ventana del realm de la funcion, muestre ya lo que muestre: lo guardado de
/// un documento actua sobre el que haya, o no se alcanza.
fn own_window(cx: &Cx, rt: &Runtime, this: Value) -> Value {
    cx.realm.get().and_then(|r| rt.realm_global(r)).unwrap_or(this)
}

/// La ventana que ahora es de otro origen no presta sus miembros, aunque sean de antes.
#[cold]
fn denied(cx: &Cx, rt: &mut Runtime) -> Value {
    crate::exc::dom_err(cx, rt, "SecurityError", "Blocked a frame from accessing a cross-origin frame.")
}

/// La ventana de este agente cuyo global es `v` (esta o un documento en blanco), si lo es.
pub(crate) fn window_of(cx: &Rc<Cx>, rt: &Runtime, v: Value) -> Option<Rc<Cx>> {
    let realm = rt.realm_of(v)?;
    if rt.realm_global(realm) != Some(v) {
        return None;
    }
    if Some(realm) == cx.realm.get() {
        return Some(cx.clone());
    }
    owner_from(cx, rt, v, false).map(|x| x.0)
}

/// Quien contiene a esta ventana, si es un documento en blanco.
#[doc(hidden)] // para sillar-webapi-frames
pub fn up(cx: &Cx) -> Option<(Rc<Cx>, NodeId)> {
    let u = cx.blank.up.borrow();
    let (w, n) = u.as_ref()?;
    Some((w.upgrade()?, *n))
}

/// Apunta el `sandbox` del elemento de `cx`, un documento en blanco recien creado.
#[doc(hidden)] // para sillar-webapi-frames
pub fn set_sandbox(cx: &Cx, sandbox: BlankSandbox) {
    cx.blank.sandbox.set(sandbox);
}

/// Lo que dejan hacer a `cx` los `sandbox` de los marcos en blanco en los que esta, el suyo y los
/// de fuera, como quedaron al crearse cada documento. En una ventana de verdad, todo: lo suyo lo
/// mira quien la atiende.
#[doc(hidden)] // interno de sillar-webapi
pub fn sandbox(cx: &Cx) -> BlankSandbox {
    let mut all = cx.blank.sandbox.get();
    let mut at = up(cx);
    while let Some((c, _)) = at {
        all = all.and(c.blank.sandbox.get());
        at = up(&c);
    }
    all
}

/// El documento del agente que contiene a este, y su elemento de marco.
fn member_parent(cx: &Cx) -> Option<(Rc<Cx>, NodeId)> {
    let (page, key) = cx.page.borrow().frame.tree.as_ref()?.same_parent?;
    let p = crate::agent::member(cx, page)?.cx;
    let n = {
        let d = p.doc();
        d.shadow_including_inclusive_descendants(d.root())
            .find(|n| crate::frames::frame_key(*n) == key && d.element(*n).is_some_and(crate::frames::hosts_frame))
    };
    n.map(|n| (p, n))
}

/// Quien contiene a este documento, si es del agente, y su elemento de marco.
#[doc(hidden)] // para sillar-webapi-frames
pub fn container(cx: &Cx) -> Option<(Rc<Cx>, NodeId)> {
    up(cx).or_else(|| member_parent(cx))
}

/// `window.frameElement`: el `<iframe>` de quien lo contiene, si es del mismo origen.
#[doc(hidden)] // interno de sillar-webapi
pub fn frame_element(cx: &Cx, rt: &mut Runtime) -> Res<Value> {
    if is_discarded(cx) {
        return Ok(Value::NULL);
    }
    let Some((p, n)) = container(cx) else { return Ok(Value::NULL) };
    let Some(realm) = p.realm.get() else { return Ok(Value::NULL) };
    in_realm(rt, realm, |rt| p.wrap(rt, n))
}
