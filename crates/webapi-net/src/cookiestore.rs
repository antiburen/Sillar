//! `cookieStore` (Cookie Store Standard) en las ventanas: lo mismo que `document.cookie`, en
//! promesas, y el aviso `change`.
//!
//! No tiene reglas propias sobre que se ve ni que se admite: lee la misma cadena y escribe por el
//! mismo camino, asi que valen las del navegador (sin `HttpOnly`, terceros, reglas por sitio,
//! `SameSite`, prefijos) y el mismo tope de consultas. Aqui solo estan las formas que la norma
//! rechaza con `TypeError` antes de escribir.
//!
//! `change` compara lo que se lee con lo ultimo que se leyo: nunca cuenta mas que `getAll`. Por eso
//! un cambio que no toca ni nombres ni valores (solo la caducidad o los atributos) no se avisa.

use crate::bind::{Cls, Reg, dict_get, dict_str, list_from, need, to_num, to_str};
use crate::cx::{Cx, Res};
use crate::exc::dom_err;
use crate::obj::ObjData;
use crate::page::CookieAccess;
use crate::{data, eventloop, events, page};
use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_url::Url;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Nombre y valor, como salen de `document.cookie`.
type Pair = (String, String);

/// Lo ultimo que se leyo, para saber que cambio.
struct Seen(RefCell<Vec<Pair>>);

/// Los limites de la norma: del nombre y el valor juntos, y de cada atributo, en bytes.
const MAX_NAME_VALUE: usize = 4096;
const MAX_ATTRIBUTE: usize = 1024;
/// Entradas de `changed` y `deleted` en el constructor de `CookieChangeEvent`.
const MAX_EVENT_ITEMS: usize = 4096;

/// Las interfaces, solo en contextos seguros. Al registrarlas aun no se sabe si sera un worker: de
/// ellos se quitan despues, como todo lo de las ventanas, y el de un service worker las recupera
/// ([`cookie_store_scope`]).
pub(crate) fn register(cx: &Rc<Cx>, rt: &mut Runtime, reg: &mut Reg) {
    if !page::secure_context(cx) {
        return;
    }
    let store = Cls::new(cx, "CookieStore")
        .parent(reg.get("EventTarget"))
        .method("get", 0, |cx, rt, call| {
            let r = read(cx, rt, call, "get", true);
            data::resolved(cx, rt, r)
        })
        .method("getAll", 0, |cx, rt, call| {
            let r = read(cx, rt, call, "getAll", false);
            data::resolved(cx, rt, r)
        })
        .method("set", 1, |cx, rt, call| {
            let r = set(cx, rt, call).map(|()| Value::UNDEFINED);
            data::resolved(cx, rt, r)
        })
        .method("delete", 1, |cx, rt, call| {
            let r = delete(cx, rt, call).map(|()| Value::UNDEFINED);
            data::resolved(cx, rt, r)
        });
    events::handler_props(store, &["change"]).obj(rt, reg);
    Cls::new(cx, "CookieChangeEvent")
        .parent(reg.get("Event"))
        .ctor(construct_event)
        .getter("changed", |cx, rt, call| event_list(cx, rt, call, "cookiesChanged"))
        .getter("deleted", |cx, rt, call| event_list(cx, rt, call, "cookiesDeleted"))
        .obj(rt, reg);
}

/// `window.cookieStore`, donde se registro su interfaz.
pub(crate) fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    if !page::secure_context(cx) {
        return Ok(());
    }
    define(cx, rt)
}

/// El hilo de un service worker, ya con su global: `CookieStore` y `cookieStore`, sin `change`, que
/// es solo de las ventanas (alli se avisa con `cookiechange`, que no esta hecho).
pub fn cookie_store_scope(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    if !page::secure_context(cx) {
        return Ok(());
    }
    let proto = rt.class_prototype(cx.c().get("CookieStore"));
    rt.delete_property(proto, "onchange").map_err(|e| cx.jerr(e))?;
    let class = rt.get_property(proto, "constructor").map_err(|e| cx.jerr(e))?;
    let global = rt.global_object();
    rt.define_property(global, "CookieStore", class, false).map_err(|e| cx.jerr(e))?;
    define(cx, rt)
}

fn define(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    let c = cx.clone();
    rt.define_getter(global, "cookieStore", move |rt, call| {
        let window = rt.global_object();
        if !call.this.is_nullish() && !rt.strict_equals(call.this, window) {
            return Err(c.type_error(rt, "Illegal invocation"));
        }
        store(&c, rt)
    })
    .map_err(|e| cx.jerr(e))
}

/// El `cookieStore` de la ventana. Al crearlo se lee lo que hay, que es contra lo que se compara y
/// lo que apunta a este proceso para que el navegador le avise.
fn store(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let held = cx.misc(rt, "cookieStore");
    if held.is_object() {
        return Ok(held);
    }
    let class = cx.c().get("CookieStore");
    let made = cx.new_obj(rt, class, ObjData::area_new(Rc::new(Seen(RefCell::new(visible(cx))))))?;
    cx.set_misc(rt, "cookieStore", made);
    Ok(made)
}

fn seen(cx: &Cx, rt: &mut Runtime, v: Value) -> Option<Rc<Seen>> {
    cx.obj_data(rt, v).and_then(|d| cx.s.borrow().objs.get(d).and_then(|o| o.area::<Rc<Seen>>().cloned()))
}

/// Lo que `document.cookie` deja leer, en pares.
fn visible(cx: &Cx) -> Vec<Pair> {
    match page::cookie_access(cx) {
        CookieAccess::Open => pairs(&cx.host().cookie_get()),
        CookieAccess::Blocked | CookieAccess::Denied => Vec::new(),
    }
}

/// Los pares de una cadena de `document.cookie`; sin `=`, es un valor sin nombre.
fn pairs(line: &str) -> Vec<Pair> {
    line.split("; ")
        .filter(|c| !c.is_empty())
        .map(|c| c.split_once('=').map_or_else(|| (String::new(), c.to_string()), |(n, v)| (n.to_string(), v.to_string())))
        .collect()
}

/// Comprueba el receptor y el permiso: lo primero de cada operacion. `true`: se puede tocar el
/// frasco; `false`: estan bloqueadas y, como en `document.cookie`, se lee vacio y no se escribe.
fn access(cx: &Cx, rt: &mut Runtime, this: Value, method: &str) -> Res<bool> {
    if seen(cx, rt, this).is_none() {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    match page::cookie_access(cx) {
        CookieAccess::Open => Ok(true),
        CookieAccess::Blocked => Ok(false),
        CookieAccess::Denied => {
            let m = format!("Failed to execute '{method}' on 'CookieStore': Access is denied for this document.");
            Err(dom_err(cx, rt, "SecurityError", &m))
        }
    }
}

fn trim(s: &str) -> &str {
    s.trim_matches([' ', '\t'])
}

fn refused(cx: &Cx, rt: &mut Runtime, method: &str, why: &str) -> Value {
    cx.type_error(rt, &format!("Failed to execute '{method}' on 'CookieStore': {why}"))
}

/// Un objeto corriente con `name` y, si lo tiene, `value` (un `CookieListItem`).
fn item(cx: &Cx, rt: &mut Runtime, name: Option<&str>, value: Option<&str>) -> HostResult {
    let o = rt.object();
    let keep = rt.root(o);
    for (key, text) in [("name", name), ("value", value)] {
        if let Some(t) = text {
            let v = rt.string(t)?;
            rt.define_property(o, key, v, true).map_err(|e| cx.jerr(e))?;
        }
    }
    drop(keep);
    Ok(o)
}

fn array(cx: &Cx, rt: &mut Runtime, items: &[(Option<&str>, Option<&str>)]) -> HostResult {
    let a = rt.array(&[]).map_err(|e| cx.jerr(e))?;
    let keep = rt.root(a);
    for (i, &(name, value)) in items.iter().enumerate() {
        let v = item(cx, rt, name, value)?;
        rt.define_property(a, &i.to_string(), v, true).map_err(|e| cx.jerr(e))?;
    }
    drop(keep);
    Ok(a)
}

/// `get` y `getAll`, con un nombre o con `{ name, url }`.
fn read(cx: &Cx, rt: &mut Runtime, call: &CallInfo, method: &str, first: bool) -> Res<Value> {
    let open = access(cx, rt, call.this, method)?;
    let arg = call.arg(0);
    let (name, url) = if arg.is_nullish() || arg.is_object() {
        let name = dict_str(cx, rt, arg, "name")?;
        (name, dict_str(cx, rt, arg, "url")?)
    } else {
        (Some(to_str(cx, rt, arg)?.into()), None)
    };
    if first && name.is_none() && url.is_none() {
        return Err(refused(cx, rt, method, "CookieStoreGetOptions must not be empty."));
    }
    // En una ventana solo se puede preguntar por la URL del propio documento.
    if let Some(u) = url {
        let same = Url::parse_with_base(&u, Some(&page::base_url(cx))).is_ok_and(|mut u| {
            let mut own = cx.page.borrow().url.clone();
            u.set_fragment(None);
            own.set_fragment(None);
            u == own
        });
        if !same {
            return Err(refused(cx, rt, method, "URL must match the document URL"));
        }
    }
    let all = if open { pairs(&cx.host().cookie_get()) } else { Vec::new() };
    let wanted = name.as_deref().map(trim);
    let mut found = all.iter().filter(|c| wanted.is_none_or(|w| c.0 == w)).map(|c| (Some(c.0.as_str()), Some(c.1.as_str())));
    if first {
        return match found.next() {
            Some((n, v)) => item(cx, rt, n, v),
            None => Ok(Value::NULL),
        };
    }
    let found: Vec<_> = found.collect();
    array(cx, rt, &found)
}

/// Lo que se escribe: un `Set-Cookie`, que siempre es `Secure` y nunca `HttpOnly`.
struct Write {
    name: String,
    value: String,
    domain: Option<String>,
    path: String,
    same_site: &'static str,
    max_age: Option<i64>,
    partitioned: bool,
}

/// Lo que no puede ir en un nombre, un valor o una ruta: partiria la linea o sus atributos.
fn unsafe_text(s: &str) -> bool {
    s.chars().any(|c| c == ';' || c == '\u{7f}' || (c < ' ' && c != '\t'))
}

/// El dominio `domain` vale para el documento de `host`: el mismo o uno del que cuelga, que no sea
/// un sufijo publico.
fn domain_of(domain: &str, host: &str) -> Option<String> {
    if domain.starts_with('.') || domain.len() > MAX_ATTRIBUTE {
        return None;
    }
    let domain = sillar_url::idna::domain_to_ascii(domain, false).ok()?;
    if domain == host {
        return Some(domain);
    }
    let parent = host.strip_suffix(domain.as_str()).is_some_and(|rest| rest.ends_with('.'));
    let ip = host.parse::<std::net::Ipv4Addr>().is_ok();
    (parent && !ip && !sillar_url::psl::is_public_suffix(&domain)).then_some(domain)
}

/// La linea de `w`, o por que la norma no la admite.
fn line(w: &Write, host: &str) -> Result<String, &'static str> {
    let (name, value) = (trim(&w.name), trim(&w.value));
    if unsafe_text(name) || unsafe_text(value) {
        return Err("Cookie name or value contains a forbidden character.");
    }
    if name.contains('=') {
        return Err("Cookie name cannot contain '='.");
    }
    let prefixed = |s: &str, p: &str| s.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p));
    if name.is_empty() {
        if value.is_empty() || value.contains('=') {
            return Err("A nameless cookie needs a value without '='.");
        }
        if ["__Host-", "__Secure-", "__Http-"].iter().any(|p| prefixed(value, p)) {
            return Err("A nameless cookie cannot look like a prefixed one.");
        }
    }
    // Las de estos prefijos son `HttpOnly`: solo las pone el servidor.
    if prefixed(name, "__Http-") || prefixed(name, "__Host-Http-") {
        return Err("Cookies with that prefix cannot be set from script.");
    }
    if name.len() + value.len() > MAX_NAME_VALUE {
        return Err("Cookie name and value are too long.");
    }
    let host_only = prefixed(name, "__Host-");
    let mut out = if name.is_empty() { value.to_string() } else { format!("{name}={value}") };
    if let Some(d) = &w.domain {
        if host_only {
            return Err("A __Host- cookie cannot have a domain.");
        }
        let d = domain_of(d, host).ok_or("Cookie domain must domain-match the current host.")?;
        out.push_str("; Domain=");
        out.push_str(&d);
    }
    if (!w.path.is_empty() && !w.path.starts_with('/')) || unsafe_text(&w.path) || w.path.len() > MAX_ATTRIBUTE {
        return Err("Cookie path must start with '/' and be shorter.");
    }
    if host_only && w.path != "/" {
        return Err("A __Host- cookie needs the path '/'.");
    }
    if !w.path.is_empty() {
        out.push_str("; Path=");
        out.push_str(&w.path);
    }
    if let Some(s) = w.max_age {
        out.push_str(&format!("; Max-Age={s}"));
    }
    out.push_str("; SameSite=");
    out.push_str(w.same_site);
    out.push_str("; Secure");
    if w.partitioned {
        out.push_str("; Partitioned");
    }
    Ok(out)
}

/// Escribe `w` por el camino de `document.cookie`.
fn write(cx: &Cx, rt: &mut Runtime, method: &str, open: bool, w: &Write) -> Res<()> {
    let host = cx.page.borrow().url.host().map(|h| h.to_string()).unwrap_or_default();
    let line = line(w, &host).map_err(|why| refused(cx, rt, method, why))?;
    if open {
        cx.host().cookie_set(&line);
        // Cada escritura suya con su aviso: dos seguidas no se anulan antes de que hable el
        // navegador, que junta lo que pasa entre una lectura y otra.
        let store = cx.misc(rt, "cookieStore");
        if events::has_listeners(cx, rt, store) {
            cookies_changed(cx, rt);
        }
    }
    Ok(())
}

/// Un miembro `USVString? = null`.
fn optional(cx: &Cx, rt: &mut Runtime, dict: Value, name: &str) -> Res<Option<String>> {
    let v = dict_get(cx, rt, dict, name)?;
    if v.is_nullish() { Ok(None) } else { to_str(cx, rt, v).map(|s| Some(s.into())) }
}

fn required(cx: &Cx, rt: &mut Runtime, dict: Value, name: &str, method: &str) -> Res<String> {
    match dict_str(cx, rt, dict, name)? {
        Some(v) => Ok(v),
        None => Err(refused(cx, rt, method, &format!("Required member '{name}' is undefined."))),
    }
}

/// `set(name, value)` o `set(options)`.
fn set(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<()> {
    let open = access(cx, rt, call.this, "set")?;
    let mut w = Write { name: String::new(), value: String::new(), domain: None, path: "/".into(), same_site: "Strict", max_age: None, partitioned: false };
    if call.args.len() >= 2 {
        w.name = to_str(cx, rt, call.arg(0))?.into();
        w.value = to_str(cx, rt, call.arg(1))?.into();
    } else {
        let o = call.arg(0);
        if !o.is_nullish() && !o.is_object() {
            return Err(refused(cx, rt, "set", "The provided value is not of type 'CookieInit'."));
        }
        // En el orden en que WebIDL lee los miembros.
        w.domain = optional(cx, rt, o, "domain")?;
        let v = dict_get(cx, rt, o, "expires")?;
        let expires = if v.is_nullish() { None } else { Some(to_num(cx, rt, v)?) };
        let v = dict_get(cx, rt, o, "maxAge")?;
        // `long long`: se trunca, y lo que no es un numero es cero.
        let max_age = if v.is_nullish() { None } else { Some(to_num(cx, rt, v)? as i64) };
        w.name = required(cx, rt, o, "name", "set")?;
        let v = dict_get(cx, rt, o, "partitioned")?;
        w.partitioned = rt.to_boolean(v);
        if let Some(path) = dict_str(cx, rt, o, "path")? {
            w.path = path;
        }
        if let Some(s) = dict_str(cx, rt, o, "sameSite")? {
            w.same_site = match s.as_str() {
                "strict" => "Strict",
                "lax" => "Lax",
                "none" => "None",
                _ => return Err(refused(cx, rt, "set", "The provided sameSite value is not a valid enum value of type CookieSameSite.")),
            };
        }
        w.value = required(cx, rt, o, "value", "set")?;
        w.max_age = match (expires, max_age) {
            (Some(_), Some(_)) => return Err(refused(cx, rt, "set", "Cannot specify both expires and maxAge.")),
            (Some(at), None) => {
                if !at.is_finite() {
                    return Err(refused(cx, rt, "set", "expires is not a finite number."));
                }
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0);
                Some(((at - now) / 1000.0).ceil().max(0.0) as i64)
            }
            (None, age) => age.map(|a| a.max(0)),
        };
    }
    write(cx, rt, "set", open, &w)
}

/// `delete(name)` o `delete(options)`: la misma escritura, ya caducada.
fn delete(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> Res<()> {
    let open = access(cx, rt, call.this, "delete")?;
    let mut w = Write { name: String::new(), value: String::new(), domain: None, path: "/".into(), same_site: "Strict", max_age: Some(0), partitioned: false };
    let o = call.arg(0);
    need(cx, rt, call, 1, "delete")?;
    if o.is_nullish() || o.is_object() {
        w.domain = optional(cx, rt, o, "domain")?;
        w.name = required(cx, rt, o, "name", "delete")?;
        let v = dict_get(cx, rt, o, "partitioned")?;
        w.partitioned = rt.to_boolean(v);
        if let Some(path) = dict_str(cx, rt, o, "path")? {
            w.path = path;
        }
    } else {
        w.name = to_str(cx, rt, o)?.into();
    }
    // Sin nombre hace falta un valor para que la linea diga algo.
    if trim(&w.name).is_empty() {
        w.value = "deleted".into();
    }
    write(cx, rt, "delete", open, &w)
}

/// Lo nuevo de `now` respecto a `before`, y los nombres que pierden una entrada sin ganar otra.
fn diff(before: &[Pair], now: &[Pair]) -> (Vec<Pair>, Vec<String>) {
    let mut left: HashMap<&Pair, usize> = HashMap::new();
    for p in before {
        *left.entry(p).or_default() += 1;
    }
    let changed: Vec<Pair> = now
        .iter()
        .filter(|p| match left.get_mut(*p) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .cloned()
        .collect();
    let mut gained: HashMap<&str, usize> = HashMap::new();
    for p in &changed {
        *gained.entry(p.0.as_str()).or_default() += 1;
    }
    let mut deleted = Vec::new();
    for p in before {
        let Some(n) = left.get_mut(p).filter(|n| **n > 0) else { continue };
        *n -= 1;
        match gained.get_mut(p.0.as_str()).filter(|g| **g > 0) {
            Some(g) => *g -= 1,
            None => deleted.push(p.0.clone()),
        }
    }
    (changed, deleted)
}

/// El navegador dice que las cookies del documento pudieron cambiar: con un `cookieStore` creado se
/// vuelven a leer (lo que pide el siguiente aviso) y, si algo cambio y alguien escucha, se avisa en
/// una tarea. `true` si quedo una.
pub fn cookies_changed(cx: &Cx, rt: &mut Runtime) -> bool {
    let target = cx.misc(rt, "cookieStore");
    let Some(seen) = seen(cx, rt, target) else { return false };
    let now = visible(cx);
    let (changed, deleted) = diff(&seen.0.borrow(), &now);
    *seen.0.borrow_mut() = now;
    if (changed.is_empty() && deleted.is_empty()) || !events::has_listeners(cx, rt, target) {
        return false;
    }
    eventloop::queue_task(
        cx,
        Box::new(move |cx, rt| {
            let target = cx.misc(rt, "cookieStore");
            let (ev, _) = events::new_trusted_event(cx, rt, "CookieChangeEvent", "change", false, false)?;
            let keep = rt.root(ev);
            let changed: Vec<_> = changed.iter().map(|c| (Some(c.0.as_str()), Some(c.1.as_str()))).collect();
            // De las borradas solo se dice el nombre.
            let deleted: Vec<_> = deleted.iter().map(|n| (Some(n.as_str()), None)).collect();
            for (slot, items) in [("cookiesChanged", changed), ("cookiesDeleted", deleted)] {
                let list = array(cx, rt, &items)?;
                let list = freeze(cx, rt, list)?;
                cx.slot_set(rt, ev, slot, list)?;
            }
            events::dispatch_trusted(cx, rt, target, ev)?;
            drop(keep);
            Ok(())
        }),
    );
    true
}

fn freeze(cx: &Cx, rt: &mut Runtime, v: Value) -> HostResult {
    let f = cx.misc(rt, "freeze");
    crate::bind::call(cx, rt, f, Value::UNDEFINED, &[v])
}

fn event_list(cx: &Cx, rt: &mut Runtime, call: &CallInfo, slot: &str) -> HostResult {
    let v = cx.slot_get(rt, call.this, slot)?;
    if !v.is_object() {
        return Err(cx.type_error(rt, "Illegal invocation"));
    }
    Ok(v)
}

/// Un miembro `CookieList` de `CookieChangeEventInit`, ya convertido y congelado.
fn init_list(cx: &Cx, rt: &mut Runtime, dict: Value, name: &str) -> HostResult {
    let given = dict_get(cx, rt, dict, name)?;
    let items = if given.is_undefined() { Vec::new() } else { list_from(cx, rt, given, MAX_EVENT_ITEMS)? };
    let keep: Vec<_> = items.iter().map(|&v| rt.root(v)).collect();
    let mut read = Vec::with_capacity(items.len());
    for &v in &items {
        read.push((dict_str(cx, rt, v, "name")?, dict_str(cx, rt, v, "value")?));
    }
    drop(keep);
    let read: Vec<_> = read.iter().map(|(n, v)| (n.as_deref(), v.as_deref())).collect();
    let list = array(cx, rt, &read)?;
    freeze(cx, rt, list)
}

/// `new CookieChangeEvent(tipo, { changed, deleted })`: lo de `Event` lo lee su constructor.
fn construct_event(cx: &Cx, rt: &mut Runtime, call: &CallInfo) -> HostResult {
    let ev = events::event_ctor("CookieChangeEvent", "CookieChangeEvent")(cx, rt, call)?;
    let keep = rt.root(ev);
    let dict = call.arg(1);
    for (slot, name) in [("cookiesChanged", "changed"), ("cookiesDeleted", "deleted")] {
        let list = init_list(cx, rt, dict, name)?;
        cx.slot_set(rt, ev, slot, list)?;
    }
    drop(keep);
    Ok(ev)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(line: &str) -> Vec<Pair> {
        pairs(line)
    }

    #[test]
    fn the_string_splits_at_the_first_equals_and_keeps_nameless_values() {
        assert_eq!(p("a=1; b=x=y; suelta; c="), [("a", "1"), ("b", "x=y"), ("", "suelta"), ("c", "")].map(|(n, v)| (n.to_string(), v.to_string())));
        assert!(p("").is_empty());
    }

    #[test]
    fn a_change_is_what_is_new_and_a_deletion_is_a_name_that_loses_an_entry() {
        let run = |a: &str, b: &str| diff(&p(a), &p(b));
        let pair = |n: &str, v: &str| (n.to_string(), v.to_string());
        assert_eq!(run("a=1; b=2", "b=2; a=1"), (vec![], vec![]), "el orden no cuenta");
        assert_eq!(run("a=1", "a=2"), (vec![pair("a", "2")], vec![]), "un valor nuevo no borra");
        assert_eq!(run("a=1; b=2", "b=2"), (vec![], vec!["a".to_string()]));
        assert_eq!(run("a=1; a=2", "a=2"), (vec![], vec!["a".to_string()]), "dos rutas, se va una");
        assert_eq!(run("a=1; a=1", "a=1; a=1; a=1"), (vec![pair("a", "1")], vec![]));
    }

    #[test]
    fn domains_cannot_be_suffixes_or_strangers() {
        assert_eq!(domain_of("Example.COM", "www.example.com").as_deref(), Some("example.com"));
        assert_eq!(domain_of("www.example.com", "www.example.com").as_deref(), Some("www.example.com"));
        for (domain, host) in [
            (".example.com", "www.example.com"),
            ("com", "example.com"),
            ("github.io", "a.github.io"),
            ("other.com", "example.com"),
            ("ample.com", "example.com"),
            ("sub.example.com", "example.com"),
            ("0.0.1", "127.0.0.1"),
        ] {
            assert_eq!(domain_of(domain, host), None, "{domain} en {host}");
        }
    }
}
