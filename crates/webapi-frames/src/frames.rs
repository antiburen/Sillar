//! Ventanas de otros marcos: `parent`, `top`, `contentWindow` y `postMessage` entre ellas.
//!
//! Los documentos de una pestana con el mismo origen y aislamiento forman un agente: comparten
//! `Runtime` (ver `sillar_webapi_core::agent`) y entre ellos se alcanzan de verdad, con su global,
//! su DOM y sus objetos. Quien es del agente lo dice el navegador ([`FrameTree`]).
//!
//! A los demas cada documento los ve como ve los de otro origen, con lo que la norma deja tocar
//! de una `WindowProxy` y de su `Location`: sus marcos por posicion o nombre, `postMessage`,
//! `location` (solo para navegarla), `parent`, `top`, `frames`, `closed`, `focus`, `blur` y
//! `close`; lo demas lanza `SecurityError`. El documento inicial en blanco de un marco vive en el
//! runtime de quien lo contiene (ver `blank.rs`).
//!
//! El mensaje viaja serializado con el formato de los workers (ver `message.rs`) por el
//! integrador, y es el navegador quien pone el origen del remitente y decide a quien llega:
//! este crate no puede elegir ninguna de las dos cosas. Los puertos transferidos siguen
//! hablando entre ventanas por el mismo camino.
//!
//! Los marcos de otra ventana se piden por posicion o nombre (`w.frames[x]`) con una referencia
//! que el navegador resuelve al usarla; la de la propia ventana es ella misma. Cuantos tiene y
//! como se llaman lo dice el navegador ([`FrameTree`]) para la ventana superior, la que contiene
//! a este documento y sus marcos; de las demas (hermanos, nietos de otro) no se sabe: su `length`
//! es 0 y un marco que se les pida por nombre o posicion se da por existente.
//!
//! Un nombre es el del atributo del elemento: el `window.name` que ponga despues el documento de
//! dentro no cambia como se le encuentra.
//!
//! Las ventanas que abre `window.open` y `opener` se ven igual (ver `windows.rs`).
//!
//! No soportado: no hay `WindowProxy`, asi que lo que se tomo de una ventana no sigue a su marco
//! cuando carga otro documento (tambien el objeto de otro origen que se tomara antes de saber
//! que el documento era del agente).

use crate::with;
use sillar_dom::NodeId;
use sillar_js::{CallInfo, HostResult, Rooted, Runtime, Value};
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res, UNDEF};
use sillar_webapi_core::exc::dom_err;
use sillar_webapi_core::frames::{frame_key, hosts_frame};
use sillar_webapi_host::host::{FrameSel, FrameTree, NamedBase, WindowRef};
use std::rc::Rc;

/// Nombre de marco mas largo que se busca.
const MAX_NAME: usize = 1024;

/// Los objetos de una ventana de otro origen y de su `location` (HTML, "cross-origin objects").
/// `op` es lo que sabe hacer el anfitrion con esa ventana (ver [`window_op`]). Se evalua antes de
/// los scripts de la pagina y solo usa lo que guarda aqui: lo que ella cambie no le afecta.
const PROXIES: &str = r#"(function () {
'use strict';
const P = Proxy, create = Object.create, describe = Reflect.getOwnPropertyDescriptor, apply = Reflect.apply;
const ops = new WeakMap(), made = new WeakSet();
const opOf = WeakMap.prototype.get, setOp = WeakMap.prototype.set, isMade = WeakSet.prototype.has, addMade = WeakSet.prototype.add;
const tag = Symbol.toStringTag, instance = Symbol.hasInstance, spread = Symbol.isConcatSpreadable;
const WINDOW_ACCESSORS = ['window', 'self', 'location', 'closed', 'frames', 'length', 'top', 'opener', 'parent'];
const WINDOW_NAMES = ['window', 'self', 'location', 'close', 'closed', 'focus', 'blur', 'frames', 'length', 'top', 'opener', 'parent', 'postMessage'];
const LOCATION_NAMES = ['href', 'replace'];
// Los de `location` cuando se sabe la direccion, y los que son un trozo de ella.
const OPEN_NAMES = ['valueOf', 'href', 'origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'assign', 'replace', 'toString'];
const PARTS = { __proto__: null, origin: true, protocol: true, host: true, hostname: true, port: true, pathname: true, search: true, hash: true };
const primitive = Symbol.toPrimitive;

function data(value, enumerable) { return { __proto__: null, value, writable: false, enumerable, configurable: true }; }
function accessor(of, name) {
  const d = describe(of, name);
  return { __proto__: null, get: d.get, set: d.set, enumerable: false, configurable: true };
}
function list(indices, names) {
  const out = { __proto__: null, length: 0 };
  let n = 0;
  for (let i = 0; i < indices; i++) out[n++] = '' + i;
  for (let i = 0; i < names.length; i++) out[n++] = names[i];
  out[n++] = 'then';
  out[n++] = tag;
  out[n++] = instance;
  out[n++] = spread;
  out.length = n;
  return out;
}
// Lo que una vista contesta igual que la ventana de verdad.
const QUIET = { __proto__: null, window: true, self: true, frames: true, parent: true, top: true, opener: true, closed: true, length: true, close: true, focus: true, blur: true };
const reflect = Reflect.get, assign = Reflect.set, has = Reflect.has, define = Reflect.defineProperty, remove = Reflect.deleteProperty;
const protoOf = Reflect.getPrototypeOf, adopt = Reflect.setPrototypeOf, names = Reflect.ownKeys;
// A la que va a una direccion, ademas, escribirle no le da documento: el inicial no atiende nada.
const LOADING = { __proto__: QUIET, postMessage: true };
// Una emergente aun sin documento: lo primero que no sea lo de `quiet` se lo da, y
// desde entonces `it()` es su ventana y esto no se vuelve a usar. Lo no configurable se copia al
// objetivo, que es lo que exige un `Proxy` para poder contestarlo.
function sleeping(view, wake, it, quiet) {
  return {
    __proto__: null,
    getPrototypeOf(t) { return wake(it()) ? protoOf(it()) : view.getPrototypeOf(t); },
    setPrototypeOf(t, v) { return wake(it()) ? adopt(it(), v) : view.setPrototypeOf(t, v); },
    preventExtensions(t) { return view.preventExtensions(t); },
    defineProperty(t, k, d) {
      if (!wake(it())) return view.defineProperty(t, k, d);
      const done = define(it(), k, d);
      if (done) { const now = describe(it(), k); if (!now.configurable) define(t, k, now); }
      return done;
    },
    deleteProperty(t, k) { return wake(it()) ? remove(it(), k) : view.deleteProperty(t, k); },
    getOwnPropertyDescriptor(t, k) {
      if (!wake(it())) return view.getOwnPropertyDescriptor(t, k);
      const d = describe(it(), k);
      if (d !== undefined && !d.configurable) define(t, k, d);
      return d;
    },
    has(t, k) { return wake(it()) ? has(it(), k) : view.has(t, k); },
    get(t, k, receiver) { return quiet[k] !== true && wake(it()) ? reflect(it(), k, receiver) : view.get(t, k, receiver); },
    set(t, k, v, receiver) { return k !== 'location' && wake(it()) ? assign(it(), k, v, receiver) : view.set(t, k, v, receiver); },
    ownKeys(t) { return wake(it()) ? names(it()) : view.ownKeys(t); },
  };
}
// `known`: se le reconoce por su propia identidad y no por la de otra ventana que lo recibe.
function proxy(op, own, keys, known, wake, quiet) {
  const deny = k => op(7, k);
  const lookup = k => {
    const d = own(k);
    if (d !== undefined) return d;
    if (k === 'then' || k === tag || k === instance || k === spread) return data(undefined, false);
    return deny(k);
  };
  const view = {
    __proto__: null,
    getPrototypeOf() { return null; },
    setPrototypeOf(t, v) { return v === null; },
    preventExtensions() { return false; },
    defineProperty(t, k) { deny(k); return false; },
    deleteProperty(t, k) { deny(k); return false; },
    getOwnPropertyDescriptor(t, k) { return lookup(k); },
    has(t, k) { lookup(k); return true; },
    get(t, k, receiver) {
      const d = lookup(k);
      if ('value' in d) return d.value;
      return d.get === undefined ? deny(k) : apply(d.get, receiver, []);
    },
    set(t, k, v, receiver) {
      const d = lookup(k);
      if (d.set === undefined) deny(k);
      apply(d.set, receiver, [v]);
      return true;
    },
    ownKeys() { return keys(); },
  };
  const p = new P(create(null), wake === undefined ? view : sleeping(view, wake, () => p, quiet));
  if (known) apply(addMade, made, [p]);
  return p;
}
function location(op) {
  const source = { __proto__: null, set href(url) { op(6, url, false); }, replace(url) { op(6, url, true); }, assign(url) { op(6, url, false); } };
  const props = { __proto__: null, href: accessor(source, 'href'), replace: data(source.replace, false), assign: data(source.assign, false) };
  // Una ventana abierta que muestra un documento de este origen deja leer su direccion. Se pide
  // en cada lectura, tambien desde una funcion tomada antes de que se fuera a otro.
  const now = name => {
    const v = op(13, 'href');
    return v === undefined ? op(7, name) : v;
  };
  const reads = { __proto__: null, toString() { return now('toString'); }, valueOf() { return this; } };
  const href = { __proto__: null, get: describe({ __proto__: null, get href() { return now('href'); } }, 'href').get, set: props.href.set, enumerable: true, configurable: true };
  // Como en Chrome, al mismo origen se enumeran todos menos `valueOf`.
  const text = data(reads.toString, true), assign = data(source.assign, true), replace = data(source.replace, true);
  const itself = data(reads.valueOf, false);
  const open = k => {
    if (k === 'href') return href;
    if (k === 'toString') return text;
    if (k === 'valueOf') return itself;
    if (k === 'assign') return assign;
    if (k === 'replace') return replace;
    if (k === primitive) return data(undefined, false);
    return PARTS[k] === true ? data(op(13, k), true) : undefined;
  };
  const known = () => op(13, 'href') !== undefined;
  // `assign`, sin la direccion, solo para un documento del agente que aun no es la ventana.
  return proxy(op, k => {
    const d = known() ? open(k) : undefined;
    if (d !== undefined) return d;
    return typeof k === 'string' && (k !== 'assign' || op(8)) ? props[k] : undefined;
  }, () => list(0, known() ? OPEN_NAMES : LOCATION_NAMES), true);
}
// `as`: el objeto `window` que el marco ya tiene, donde el anfitrion pondra lo que se devuelve
// (`Runtime::show_foreign_window`): la vista se da a si misma como el.
function view(op, as, deferred) {
  let self, place;
  // El anfitrion la marca como de otro origen: la comprobacion de `this` la distingue asi.
  const where = () => (place === undefined ? (place = location(op), op(14, place), place) : place);
  const source = {
    __proto__: null,
    get window() { return self; },
    get self() { return self; },
    get frames() { return self; },
    get location() { return where(); },
    set location(url) { op(6, url, false); },
    get closed() { return op(9); },
    get opener() { return op(12); },
    get length() { return op(2); },
    get top() { return op(4); },
    get parent() { return op(3); },
    close() { (apply(opOf, ops, [this]) || op)(10); },
    focus() { (apply(opOf, ops, [this]) || op)(11); },
    blur() {},
    // Sin mirar `arguments` mas alla de los que hay: lo demas saldria de `Object.prototype`.
    postMessage(message) {
      const n = arguments.length;
      (apply(opOf, ops, [this]) || op)(5, message, n > 1 ? arguments[1] : undefined, n > 2 ? arguments[2] : undefined, n);
    },
  };
  const props = { __proto__: null };
  for (let i = 0; i < WINDOW_NAMES.length; i++) {
    const name = WINDOW_NAMES[i];
    props[name] = data(undefined, false);
    if (name === 'close' || name === 'focus' || name === 'blur' || name === 'postMessage') props[name].value = source[name];
  }
  for (let i = 0; i < WINDOW_ACCESSORS.length; i++) props[WINDOW_ACCESSORS[i]] = accessor(source, WINDOW_ACCESSORS[i]);
  const made_ = proxy(op, k => {
    if (typeof k !== 'string') return undefined;
    const i = k >>> 0;
    if ('' + i === k && i !== 4294967295) {
      const child = op(0, i);
      return child === undefined ? undefined : data(child, true);
    }
    const known = props[k];
    if (known !== undefined) return known;
    const child = op(1, k);
    return child === undefined ? undefined : data(child, false);
  }, () => list(op(2), WINDOW_NAMES), as === undefined, deferred ? w => op(15, w) : undefined, deferred === 2 ? LOADING : QUIET);
  if (as !== undefined) {
    self = as;
  } else {
    self = made_;
    apply(setOp, ops, [self, op]);
  }
  return made_;
}
return { __proto__: null, view, is: x => apply(isMade, made, [x]) };
})()"#;

/// Lo que se sabe de los marcos de la ventana `r`: sus nombres en orden.
fn known<'a>(tree: Option<&'a FrameTree>, r: &WindowRef) -> Option<&'a [String]> {
    let tree = tree?;
    match r {
        WindowRef::Top => Some(&tree.top),
        WindowRef::Parent => Some(&tree.parent),
        WindowRef::Child(k) => tree.children.iter().find(|c| c.0 == *k).map(|c| c.1.as_slice()),
        _ => None,
    }
}

fn base_of(r: &WindowRef) -> Option<NamedBase> {
    match r {
        WindowRef::Top => Some(NamedBase::Top),
        WindowRef::Parent => Some(NamedBase::Parent),
        WindowRef::Child(k) => Some(NamedBase::Child(*k)),
        WindowRef::Frame(id) => Some(NamedBase::Frame(*id)),
        _ => None,
    }
}

/// Otra pestana: no esta en el arbol de marcos, es su propio `parent` y `top`.
fn is_window(r: &WindowRef) -> bool {
    matches!(r, WindowRef::Opener | WindowRef::Popup(_) | WindowRef::Window(_))
}

/// El marco del documento cuyo elemento se llama `name`.
pub(crate) fn named_child(cx: &Cx, rt: &mut Runtime, name: &str) -> Res<Option<Value>> {
    let n = {
        let d = cx.doc();
        d.descendants(d.root()).find(|n| d.element(*n).is_some_and(|e| hosts_frame(e) && e.attr("name") == Some(name)))
    };
    n.map(|n| content_window(cx, rt, n)).transpose()
}

/// El marco que `r` tiene en la posicion `i`, si lo tiene; `None` en la referencia si es esta
/// misma ventana.
fn child_at(cx: &Cx, r: &WindowRef, i: usize) -> Option<Option<WindowRef>> {
    if i >= sillar_webapi_core::limits::MAX_FRAMES {
        return None;
    }
    let base = base_of(r)?;
    let page = cx.page.borrow();
    let Some(names) = known(page.frame.tree.as_ref(), r) else {
        return Some(Some(WindowRef::Named(base, FrameSel::Index(i as u32))));
    };
    let name = names.get(i)?;
    let mine = page.frame.tree.as_ref().is_some_and(|t| t.self_index as usize == i);
    if mine && (*r == WindowRef::Parent || (*r == WindowRef::Top && page.frame.depth == 1)) {
        return Some(None);
    }
    // Con un nombre que no repite ninguno, la misma referencia que pidiendolo por el nombre.
    let unique = !name.is_empty() && names.iter().filter(|n| *n == name).count() == 1;
    let sel = if unique { FrameSel::Name(name.as_str().into()) } else { FrameSel::Index(i as u32) };
    Some(Some(WindowRef::Named(base, sel)))
}

/// El marco de `r` que se llama `name`, si lo tiene.
fn child_named(cx: &Cx, rt: &mut Runtime, r: &WindowRef, name: &str) -> Option<WindowRef> {
    if name.is_empty() || name.len() > MAX_NAME {
        return None;
    }
    let base = base_of(r)?;
    let listed = known(cx.page.borrow().frame.tree.as_ref(), r).map(|names| names.iter().any(|n| n == name));
    // Sin lista, un nombre que tambien es de la API de `Window` no se da por un marco, para que
    // nadie confunda otra ventana con una del mismo origen; ni `then`, para poder esperarla.
    let exists = listed.unwrap_or_else(|| {
        let g = rt.global_object();
        name != "then" && !rt.has_property(g, name).unwrap_or(true)
    });
    exists.then(|| WindowRef::Named(base, FrameSel::Name(name.into())))
}

/// El padre de la ventana `r`, hasta donde hay como nombrarlo.
fn parent_of(r: &WindowRef) -> Option<WindowRef> {
    match r {
        WindowRef::Child(_) => None,
        WindowRef::Named(base, _) => Some(match base {
            NamedBase::Top => WindowRef::Top,
            NamedBase::Parent => WindowRef::Parent,
            NamedBase::Child(k) => WindowRef::Child(*k),
            NamedBase::Frame(id) => WindowRef::Frame(*id),
        }),
        r if is_window(r) => Some(r.clone()),
        _ => Some(WindowRef::Top),
    }
}

/// Lo que un objeto de la ventana `r` pide: 0 marco por posicion, 1 por nombre, 2 cuantos tiene,
/// 3 `parent`, 4 `top`, 5 `postMessage`, 6 navegarla, 7 negar el acceso a una propiedad, 8 si
/// muestra un documento del mismo origen, 9 `closed`, 10 `close`, 11 `focus`, 12 `opener`, 13 un
/// trozo de su direccion, si la deja saber.
fn window_op(cx: &Cx, rt: &mut Runtime, r: &WindowRef, call: &CallInfo) -> HostResult {
    let a = call.arg(1);
    let op = call.arg(0).as_number().unwrap_or(-1.0) as i32;
    // Mandar, navegar, cerrar y enfocar.
    if matches!(op, 5 | 6 | 10 | 11)
        && let Some(done) = as_author(cx, rt, r, op == 6, call)
    {
        return done;
    }
    match op {
        0 => match child_at(cx, r, a.as_number().unwrap_or(0.0) as usize) {
            Some(Some(c)) => remote(cx, rt, c),
            Some(None) => Ok(rt.window_object()),
            None => UNDEF,
        },
        1 => {
            let name = rt.value_to_string(a).map_err(|e| cx.jerr(e))?;
            match child_named(cx, rt, r, &name) {
                Some(c) => remote(cx, rt, c),
                None => UNDEF,
            }
        }
        2 => num(known(cx.page.borrow().frame.tree.as_ref(), r).map_or(0, |n| n.len().min(sillar_webapi_core::limits::MAX_FRAMES)) as f64),
        3 => match parent_of(r) {
            Some(p) => remote(cx, rt, p),
            None => Ok(rt.window_object()),
        },
        4 => remote(cx, rt, if is_window(r) { r.clone() } else { WindowRef::Top }),
        5 => post(cx, rt, r.clone(), call),
        6 => {
            crate::popup::forget(cx, r);
            let url = rt.value_to_string(a).map_err(|e| cx.jerr(e))?;
            navigate(cx, r.clone(), &url, to_bool(rt, call.arg(2)));
            UNDEF
        }
        8 => boolean(same_origin(cx, r)),
        9 => boolean(crate::windows::is_closed(cx, r)),
        10 => {
            crate::windows::close_remote(cx, r);
            UNDEF
        }
        11 => {
            cx.host().window_op(sillar_webapi_host::host::WindowOp::Focus(r.clone()));
            UNDEF
        }
        12 => crate::windows::opener_of(cx, rt, r),
        14 => {
            rt.mark_window_view(a);
            UNDEF
        }
        15 => boolean(crate::popup::wake(cx, rt, r, a)),
        13 => match crate::windows::address(cx, r) {
            Some(u) => {
                let part = rt.value_to_string(a).map_err(|e| cx.jerr(e))?;
                sv(rt, &sillar_webapi_core::data::url_part_value(&u, &part))
            }
            None => UNDEF,
        },
        _ => {
            let name = if a.is_string() { rt.value_to_string(a).map_err(|e| cx.jerr(e))? } else { "Symbol".to_string() };
            let name: String = name.chars().take(64).collect();
            Err(dom_err(cx, rt, "SecurityError", &format!("Blocked a frame from accessing a cross-origin frame (property '{name}').")))
        }
    }
}

/// La pagina del documento del agente al que apunta `r` desde esta ventana, segun el navegador.
pub(crate) fn member_page(cx: &Cx, r: &WindowRef) -> Option<u32> {
    if let WindowRef::Member(page) = r {
        return Some(*page);
    }
    if matches!(r, WindowRef::Opener | WindowRef::Popup(_)) {
        return crate::windows::member_of(cx, r);
    }
    let page = cx.page.borrow();
    let tree = page.frame.tree.as_ref()?;
    let at = |list: &[(u32, u32)], key: u32| list.iter().find(|x| x.0 == key).map(|x| x.1);
    let index = |names: &[String], sel: &FrameSel| match sel {
        FrameSel::Index(i) => Some(*i),
        FrameSel::Name(n) => names.iter().position(|x| **x == **n).map(|i| i as u32),
    };
    match r {
        WindowRef::Top => tree.same_top,
        WindowRef::Parent => tree.same_parent.map(|x| x.0),
        WindowRef::Child(k) => at(&tree.same_children, *k),
        WindowRef::Named(NamedBase::Parent, sel) => at(&tree.same_siblings, index(&tree.parent, sel)?),
        // En un marco de primer nivel, los de la ventana superior son sus hermanos.
        WindowRef::Named(NamedBase::Top, sel) if page.frame.depth == 1 => at(&tree.same_siblings, index(&tree.top, sel)?),
        WindowRef::Named(NamedBase::Child(k), sel) => {
            let i = index(known(Some(tree), &WindowRef::Child(*k))?, sel)?;
            tree.same_grandchildren.iter().find(|g| g.0 == *k && g.1.0 == i).map(|g| g.1.1)
        }
        _ => None,
    }
}

/// El marco del elemento `n` ya muestra un documento del agente.
pub(crate) fn member_loaded(cx: &Cx, n: NodeId) -> bool {
    member_page(cx, &WindowRef::Child(frame_key(n))).is_some_and(|p| sillar_webapi_core::agent::member(cx, p).is_some())
}

/// El global del documento del agente al que apunta `r`, si lo es y sigue ahi.
pub(crate) fn member_global(cx: &Cx, rt: &Runtime, r: &WindowRef) -> Option<Value> {
    let m = sillar_webapi_core::agent::member(cx, member_page(cx, r)?)?;
    rt.realm_global(m.realm)
}

/// La ventana `r` muestra un documento del agente de este.
fn same_origin(cx: &Cx, r: &WindowRef) -> bool {
    member_page(cx, r).is_some_and(|p| sillar_webapi_core::agent::member(cx, p).is_some())
}

fn depth(cx: &Cx) -> u8 {
    cx.page.borrow().frame.depth
}

/// La misma ventana vista siempre con la misma referencia: en un marco de primer nivel el
/// padre es la ventana superior. `None` es la propia ventana.
pub(crate) fn canonical(cx: &Cx, r: WindowRef) -> Option<WindowRef> {
    match (&r, depth(cx)) {
        (WindowRef::Top | WindowRef::Parent, 0) => None,
        (WindowRef::Parent, 1) => Some(WindowRef::Top),
        // `parent.frames[mi nombre]` es esta misma ventana.
        (WindowRef::Named(NamedBase::Parent, FrameSel::Name(n)), d) if d > 0 && **n == *cx.page.borrow().window_name => None,
        (WindowRef::Named(NamedBase::Top, FrameSel::Name(n)), 1) if **n == *cx.page.borrow().window_name => None,
        (WindowRef::Named(NamedBase::Parent, s), 1) => Some(WindowRef::Named(NamedBase::Top, s.clone())),
        _ => Some(r),
    }
}

/// Objeto de otra ventana; siempre el mismo para la misma ventana.
pub(crate) fn remote(cx: &Cx, rt: &mut Runtime, r: WindowRef) -> HostResult {
    let Some(r) = canonical(cx, r) else { return Ok(rt.window_object()) };
    // Un documento del agente es su ventana de verdad.
    if let Some(global) = member_global(cx, rt, &r) {
        return Ok(global);
    }
    // Uno que ya no esta no se nombra de otra manera (`source` de un mensaje: nulo).
    if matches!(r, WindowRef::Member(_)) {
        return Ok(Value::NULL);
    }
    // La de un marco propio es la de su contexto de navegacion, muestre lo que muestre.
    if let Some(window) = context_of(cx, rt, &r) {
        // El documento que habia en ella ya no es el que muestra: se ve desde fuera.
        if !rt.is_foreign_window(window)
            && !crate::identity::shows_a_document(rt, window)
            && let Some(realm) = cx.realm.get()
        {
            crate::identity::show(cx, realm, rt, r, window);
        }
        return Ok(window);
    }
    if let Some(v) = cached(cx, rt, &r) {
        return Ok(v);
    }
    let v = make_view(cx, rt, r.clone(), None)?;
    if !v.is_null() {
        let root = rt.root(v);
        remember(cx, r, root);
    }
    Ok(v)
}

/// El objeto de `r` que este documento ya entrego.
pub(crate) fn cached(cx: &Cx, rt: &Runtime, r: &WindowRef) -> Option<Value> {
    with(cx, |s| {
        let held = s.remotes.iter().find(|x| x.0 == *r).map(|x| x.1.get(rt));
        // La de una emergente cerrada, mientras la pagina la tenga.
        held.or_else(|| s.released.iter().filter(|x| x.0 == *r).find_map(|x| rt.weak_target(x.1.get(rt))))
    })
}

/// Las vistas de las emergentes ya cerradas dejan de estar sujetas: quien las guardo sigue
/// viendo la misma, y las demas se recogen con lo que colgaba de ellas.
pub(crate) fn release_closed(cx: &Cx, rt: &mut Runtime) {
    let popups: Vec<(WindowRef, Value)> =
        with(cx, |s| s.remotes.iter().filter(|x| matches!(x.0, WindowRef::Popup(_))).map(|x| (x.0.clone(), x.1.get(rt))).collect());
    let mut gone = Vec::new();
    for (r, v) in popups {
        if crate::windows::is_closed(cx, &r) {
            let weak = rt.weak_ref(v);
            gone.push((r, rt.root(weak)));
        }
    }
    with(cx, |s| {
        s.released.retain(|x| rt.weak_target(x.1.get(rt)).is_some());
        s.remotes.retain(|x| gone.iter().all(|g| g.0 != x.0));
        s.released.extend(gone);
    });
}

/// El objeto `window` del marco propio que nombra `r`, si ya se entrego.
fn context_of(cx: &Cx, rt: &Runtime, r: &WindowRef) -> Option<Value> {
    let WindowRef::Child(key) = r else { return None };
    let n = cx.doc().node_at(*key as usize)?;
    sillar_webapi_core::blank::context(cx, rt, n)
}

/// Una vista de `r`, un documento que no se alcanza; `as_window`, el objeto `window` en el que se
/// va a poner. `null` si no se puede hacer.
pub(crate) fn make_view(cx: &Cx, rt: &mut Runtime, r: WindowRef, as_window: Option<Value>) -> HostResult {
    let Some(view) = with(cx, |s| s.maker.as_ref().map(|m| m.0.get(rt))) else {
        return Ok(Value::NULL);
    };
    let (c2, asleep) = (cx.self_rc(), crate::popup::deferred(cx, &r));
    let op = rt.new_function("", 5, move |rt, call| window_op(&c2, rt, &r, call));
    let made = match as_window {
        Some(window) => call(cx, rt, view, Value::UNDEFINED, &[op, window]),
        // Una emergente que aun no tiene documento lo toma al primer acceso (ver `popup`); 2, la
        // que va a una direccion.
        None => match asleep {
            Some(loads) => call(cx, rt, view, Value::UNDEFINED, &[op, Value::UNDEFINED, Value::number(if loads { 2.0 } else { 1.0 })]),
            None => call(cx, rt, view, Value::UNDEFINED, &[op]),
        },
    }?;
    rt.mark_window_view(made);
    Ok(made)
}

/// Suelta las vistas que este documento guarda de las ventanas `gone`.
pub(crate) fn forget(cx: &Cx, rt: &Runtime, gone: &[Value]) {
    with(cx, |s| s.remotes.retain(|x| !gone.contains(&x.1.get(rt))));
}

/// Apunta `window` como el objeto de `r` para este documento.
pub(crate) fn remember(cx: &Cx, r: WindowRef, window: Rooted) {
    if let WindowRef::Child(key) = r {
        let n = cx.doc().node_at(key as usize);
        if let Some(n) = n {
            sillar_webapi_core::blank::set_context(cx, n, window);
        }
        return;
    }
    with(cx, |s| {
        s.remotes.retain(|x| x.0 != r);
        // Las de marcos que ya no existen se olvidan cuando la tabla crece.
        if s.remotes.len() >= 4096 {
            s.remotes.clear();
        }
        s.remotes.push((r, window));
    });
}

/// `v` es el objeto de otra ventana o su `location`: no se puede clonar.
#[doc(hidden)] // para sillar-webapi
pub fn is_proxy(cx: &Cx, rt: &mut Runtime, v: Value) -> bool {
    if rt.is_foreign_window(v) {
        return true;
    }
    let Some(is) = with(cx, |s| s.maker.as_ref().map(|m| m.1.get(rt))) else {
        return false;
    };
    rt.call_raw(is, Value::UNDEFINED, &[v]).is_ok_and(|x| x == Value::TRUE)
}

/// `window.parent` y `window.top`.
#[doc(hidden)] // para sillar-webapi
pub fn parent(cx: &Cx, rt: &mut Runtime) -> HostResult {
    if sillar_webapi_core::blank::is_discarded(cx) {
        return Ok(Value::NULL);
    }
    if let Some(p) = crate::blank::parent(cx, rt) {
        return Ok(p);
    }
    seen_by_caller(cx, rt, WindowRef::Parent)
}
#[doc(hidden)] // para sillar-webapi
pub fn top(cx: &Cx, rt: &mut Runtime) -> HostResult {
    if sillar_webapi_core::blank::is_discarded(cx) {
        return Ok(Value::NULL);
    }
    if let Some(t) = crate::blank::top(cx, rt) {
        return t;
    }
    seen_by_caller(cx, rt, WindowRef::Top)
}

fn is_frame_element(cx: &Cx, n: NodeId) -> bool {
    let d = cx.doc();
    d.is_connected(n) && d.element(n).is_some_and(hosts_frame)
}

/// `iframe.contentWindow`: la ventana del marco mientras el elemento esta en el documento.
#[doc(hidden)] // para sillar-webapi
pub fn content_window(cx: &Cx, rt: &mut Runtime, n: NodeId) -> HostResult {
    if !is_frame_element(cx, n) {
        return Ok(Value::NULL);
    }
    // El documento del agente que ya cargo en el marco.
    if let Some(global) = member_global(cx, rt, &WindowRef::Child(frame_key(n))) {
        return Ok(global);
    }
    // Mientras muestra su documento inicial, la ventana de verdad.
    if let Some(c) = crate::blank::child(cx, rt, n)? {
        return Ok(rt.realm_global(c.realm).unwrap_or(Value::NULL));
    }
    // Uno en blanco al que no se le pudo dar ventana (los topes) no tiene ninguna: la de otro origen
    // daria un `SecurityError` que no es verdad.
    if crate::blank::shows_blank(cx, n) {
        return Ok(Value::NULL);
    }
    seen_by_caller(cx, rt, WindowRef::Child(frame_key(n)))
}

/// La ventana `r` de este documento, para quien la pide. A otro documento del agente, si no es
/// de los suyos, se le da su propio objeto de esa ventana: el mismo que ve por su cuenta, y lo
/// que mande por el sale en su nombre.
fn seen_by_caller(cx: &Cx, rt: &mut Runtime, r: WindowRef) -> HostResult {
    let caller = rt.caller_realm();
    if Some(caller) != cx.realm.get()
        && let Some(there) = canonical(cx, r.clone())
        && member_global(cx, rt, &there).is_none()
        && let Some((registry, mine)) = sillar_webapi_core::agent::of(cx)
        && let Some((page, theirs)) = registry.window(caller)
        && page != mine
        && let Some(named) = renamed(cx, mine, &theirs, &there)
    {
        return sillar_webapi_core::blank::in_realm(rt, caller, |rt| remote(&theirs, rt, named));
    }
    remote(cx, rt, r)
}

/// Otro documento del agente puede usar la vista que `cx` tiene de `r` (la lee de una propiedad
/// suya, o se la pasan): lo que le pida va en su nombre, con su origen y sus permisos. `None` si
/// se atiende aqui: llama `cx`, un documento en blanco suyo, o no hay como nombrar `r` desde
/// quien llama (una ventana que abrio `cx`, su `opener`, o una que solo se le presento a el).
#[inline(never)]
fn as_author(cx: &Cx, rt: &mut Runtime, r: &WindowRef, navigates: bool, call: &CallInfo) -> Option<HostResult> {
    let caller = rt.author_realm().filter(|&c| Some(c) != cx.realm.get())?;
    let (registry, mine) = sillar_webapi_core::agent::of(cx)?;
    if registry.is_retired(caller) {
        return Some(UNDEF);
    }
    let (page, author) = registry.window(caller)?;
    // De un documento en blanco el navegador solo ve la pagina: su `sandbox` se mira aqui.
    let sandbox = sillar_webapi_core::blank::sandbox(&author);
    let by_user = sandbox.top_by_user && sillar_webapi_core::page::transient_activation(cx);
    if navigates && sandbox.sandboxed && !(matches!(r, WindowRef::Top) && (sandbox.top || by_user)) {
        return Some(Err(dom_err(cx, rt, "SecurityError", "Blocked a frame from navigating a frame it may not navigate.")));
    }
    if page == mine {
        return None;
    }
    let member = registry.page(page)?;
    let named = canonical(cx, r.clone()).and_then(|r| renamed(cx, mine, &member.cx, &r));
    let Some(named) = named else {
        // Se atiende como el dueno de la vista: lo que el `sandbox` de quien llama le niega no lo
        // gana con ella.
        let sandboxed = member.cx.page.borrow().sandbox_navigation.is_some();
        return (navigates && sandboxed).then(|| Err(dom_err(cx, rt, "SecurityError", "Blocked a frame from navigating a frame it may not navigate.")));
    };
    Some(sillar_webapi_core::blank::in_realm(rt, member.realm, |rt| window_op(&member.cx, rt, &named, call)))
}

/// La referencia que en el documento `theirs` nombra la ventana `r` del documento `cx`, de la
/// pagina `mine`; `None` si desde alli no hay como nombrarla.
fn renamed(cx: &Cx, mine: u32, theirs: &Cx, r: &WindowRef) -> Option<WindowRef> {
    match r {
        WindowRef::Top => Some(WindowRef::Top),
        // La de un marco sirve desde cualquier documento de la pestana.
        WindowRef::Frame(_) => Some(r.clone()),
        // Otra ventana solo la admite el navegador de quien la recibio; `opener`, solo del
        // documento superior, que es quien tiene esta vista.
        WindowRef::Window(_) => with(theirs, |s| s.remotes.iter().any(|x| x.0 == *r)).then(|| r.clone()),
        // Entre hermanos, el padre es el mismo.
        WindowRef::Parent => {
            let page = theirs.page.borrow();
            page.frame.tree.as_ref()?.same_siblings.iter().any(|s| s.1 == mine).then_some(WindowRef::Parent)
        }
        WindowRef::Child(key) => {
            let at = {
                let d = cx.doc();
                let mut frames = d.descendants(d.root()).filter(|n| d.element(*n).is_some_and(hosts_frame));
                frames.position(|n| frame_key(n) == *key)?
            };
            let base = {
                let page = theirs.page.borrow();
                let tree = page.frame.tree.as_ref()?;
                if page.frame.depth == 1 && tree.same_top == Some(mine) {
                    WindowRef::Top
                } else if tree.same_parent.map(|p| p.0) == Some(mine) {
                    WindowRef::Parent
                } else if tree.same_top == Some(mine) {
                    WindowRef::Top
                } else {
                    WindowRef::Child(tree.same_children.iter().find(|c| c.1 == mine)?.0)
                }
            };
            child_at(theirs, &base, at).flatten()
        }
        _ => None,
    }
}

/// `postMessage` a `target`; la llamada trae mensaje, destino u opciones, transferidos y cuantos
/// argumentos dio la pagina.
fn post(cx: &Cx, rt: &mut Runtime, target: WindowRef, call: &CallInfo) -> HostResult {
    let (message, second, third) = (call.arg(1), call.arg(2), call.arg(3));
    if call.arg(4).as_number().unwrap_or(0.0) < 1.0 {
        return Err(cx.type_error(rt, "Failed to execute 'postMessage': 1 argument required, but only 0 present."));
    }
    let (origin, transfer) = if second.is_object() {
        (dict_str(cx, rt, second, "targetOrigin")?.unwrap_or_else(|| "/".into()), dict_get(cx, rt, second, "transfer")?)
    } else {
        (opt_str(cx, rt, second)?.unwrap_or_else(|| "/".into()), third)
    };
    let origin = match origin.as_str() {
        "*" => "*".to_string(),
        "/" => cx.page.borrow().origin().serialize(),
        o => match sillar_url::Url::parse(o) {
            Ok(u) => u.origin().serialize(),
            Err(_) => return Err(dom_err(cx, rt, "SyntaxError", "Invalid target origin in the call to 'postMessage'.")),
        },
    };
    let items = sillar_webapi_core::worker::serialize(cx, rt, message, transfer)?;
    let (data, ports) = match sillar_webapi_core::worker::export(cx, 0, items, sillar_webapi_core::limits::MAX_WINDOW_MESSAGE) {
        Ok(x) => x,
        Err(why) => return Err(dom_err(cx, rt, "DataCloneError", why)),
    };
    cx.host().post_message(target, &origin, data, ports);
    UNDEF
}

fn navigate(cx: &Cx, target: WindowRef, url: &str, replace: bool) {
    if let Some(u) = sillar_webapi_core::page::resolve(cx, url).filter(|u| matches!(u.scheme(), "http" | "https" | "about" | "data" | "file")) {
        let gesture = sillar_webapi_core::page::transient_activation(cx);
        cx.host().navigate_window(target, u.as_str(), replace, gesture);
    }
}

#[doc(hidden)] // para sillar-webapi
pub fn register(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let made = rt.eval_internal(PROXIES, "sillar:frames").map_err(|e| cx.jerr(e))?;
    let keep = rt.root(made);
    let view = rt.get_property(made, "view").map_err(|e| cx.jerr(e))?;
    let view = rt.root(view);
    let made = keep.get(rt);
    let is = rt.get_property(made, "is").map_err(|e| cx.jerr(e))?;
    let is = rt.root(is);
    with(cx, |s| s.maker = Some((view, is)));
    Ok(())
}

/// Entrega un mensaje de otra ventana: evento `message` con el origen que dio el navegador.
#[doc(hidden)] // para sillar-webapi
pub fn receive(cx: &Cx, rt: &mut Runtime, source: WindowRef, origin: &str, items: Option<Vec<sillar_webapi_core::worker::Item>>) -> Res<()> {
    let g = rt.global_object();
    // Un mensaje mal formado solo puede venir de un renderer hostil.
    let read = match items {
        Some(items) => sillar_webapi_core::worker::deserialize_ports(cx, rt, items),
        None => Err(Value::NULL),
    };
    let (v, ports) = match read {
        Ok(x) => x,
        Err(e) if cx.is_term(e) => return Err(e),
        Err(_) => {
            sillar_webapi_core::events::fire(cx, rt, sillar_webapi_core::events::Tgt::Window, "messageerror", false, false, true)?;
            return Ok(());
        }
    };
    // Quien escribe desde un marco propio ya muestra otra cosa que el documento inicial, aunque
    // no haya terminado de cargar: su `source` tiene que ser el `contentWindow` del marco.
    if let WindowRef::Child(key) = source {
        let shown = cx.doc().node_at(key as usize).filter(|&n| is_frame_element(cx, n));
        if let Some(n) = shown {
            crate::blank::replaced(cx, rt, n);
        }
    }
    let src = remote(cx, rt, source)?;
    sillar_webapi_core::eventloop::deliver_message_ports(cx, rt, g, v, origin, src, &ports)
}
