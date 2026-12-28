//! Las funciones de fabrica para los scripts internos que se cargan despues de que la pagina haya
//! corrido (`editing.js`, `idb.js`, `cache.js`, `coord.js`): se toman al crear la ventana o el
//! worker, antes de cualquier script suyo, asi que no llaman nunca a algo que la pagina haya
//! podido cambiar. Al crearla solo se guardan las funciones; la tabla por nombres (sin prototipo y
//! congelada) se hace la primera vez que se pide, llamando a la ranura `originals` del `Cx`.

use sillar_js::{HostResult, Runtime, Value};
use sillar_webapi_core::bind::call;
use sillar_webapi_core::cx::{Cx, Res};
use std::rc::Rc;

/// Globales y, de cada uno, los miembros que se usan: `Clase` es el propio global;
/// `Clase.miembro`, el metodo o el lector (del prototipo o, si no, estatico); con `=` al final, el
/// escritor.
const WANTED: &[(&str, &str)] = &[
    ("window", ""),
    ("document", ""),
    ("getComputedStyle", ""),
    ("StaticRange", ""),
    ("Object", "defineProperty getOwnPropertyDescriptor getPrototypeOf setPrototypeOf freeze create hasOwnProperty"),
    ("Reflect", "apply ownKeys get set has getOwnPropertyDescriptor defineProperty"),
    ("Array", "isArray indexOf sort splice entries keys values forEach"),
    ("ArrayBuffer", "isView byteLength slice"),
    ("Date", "getTime"),
    ("Map", "get set has delete forEach clear size entries"),
    ("Set", "add has delete clear values entries forEach size"),
    ("AbstractRange", "startOffset endOffset"),
    ("NodeRange", "startContainer endContainer"),
    ("WeakMap", "get set"),
    ("Math", "min trunc cos sin tan sqrt"),
    ("Promise", "then resolve reject"),
    ("Blob", "size"),
    ("File", "lastModified"),
    ("String", "split indexOf slice toLowerCase toWellFormed"),
    ("Number", ""),
    ("Symbol", ""),
    ("RegExp", "exec"),
    ("TypeError", ""),
    ("RangeError", ""),
    ("Uint8Array", ""),
    ("Proxy", ""),
    ("DOMException", ""),
    ("QuotaExceededError", ""),
    ("Event", "preventDefault stopImmediatePropagation"),
    ("EventTarget", "addEventListener removeEventListener"),
    ("Request", "url"),
    ("Response", "body"),
    ("AbortSignal", "aborted reason"),
    ("FinalizationRegistry", "register"),
    ("Document", "getSelection createElement createTextNode createRange readyState body documentElement"),
    (
        "Node",
        "isConnected nodeType parentNode firstChild lastChild nextSibling previousSibling childNodes insertBefore appendChild removeChild cloneNode contains",
    ),
    ("NodeList", "length"),
    ("Element", "localName getAttribute setAttribute removeAttribute getAttributeNames innerHTML="),
    ("HTMLElement", "isContentEditable style"),
    ("CSSStyleDeclaration", "getPropertyValue setProperty"),
    ("CharacterData", "data data= insertData deleteData replaceData"),
    ("Text", "splitText"),
    ("Selection", "rangeCount removeAllRanges setBaseAndExtent toString"),
    (
        "Range",
        "startContainer startOffset endContainer endOffset collapsed commonAncestorContainer deleteContents extractContents setStart setEnd intersectsNode cloneContents",
    ),
    ("HTMLTemplateElement", "content"),
    ("MutationObserver", "observe takeRecords disconnect"),
    ("MutationRecord", "type target addedNodes removedNodes nextSibling attributeName oldValue"),
    ("HTMLInputElement", "value selectionStart selectionEnd setRangeText setSelectionRange select disabled readOnly maxLength type"),
    ("HTMLTextAreaElement", "value selectionStart selectionEnd setRangeText setSelectionRange select disabled readOnly maxLength"),
];

/// Los `next` de los iteradores de `Set` y de `Map`: no cuelgan de ningun global, y quien los pida
/// despues de la pagina los recibe cambiados. Nombre en la tabla, clase y metodo que da uno.
const ITERATORS: [(&str, &str, &str); 2] = [("SetIterator.next", "Set", "values"), ("MapIterator.next", "Map", "entries")];

pub(crate) fn install(cx: &Rc<Cx>, rt: &mut Runtime) -> Res<()> {
    let global = rt.global_object();
    let mut values = Vec::with_capacity(192);
    for &(class, members) in WANTED {
        let own = rt.get_property(global, class).map_err(|e| cx.jerr(e))?;
        values.push(own);
        let prototype = if own.is_object() { rt.get_property(own, "prototype").map_err(|e| cx.jerr(e))? } else { Value::UNDEFINED };
        for member in members.split_ascii_whitespace() {
            let (name, setter) = member.strip_suffix('=').map_or((member, false), |m| (m, true));
            let mut found = rt.lookup_functions(prototype, name).map_err(|e| cx.jerr(e))?;
            if found.0.is_undefined() && found.1.is_undefined() {
                found = rt.lookup_functions(own, name).map_err(|e| cx.jerr(e))?;
            }
            values.push(match (class, name, setter) {
                // El de `editing.js`, que analiza texto ya admitido: sin pasar por Trusted Types.
                ("Element", "innerHTML", true) => {
                    let c = cx.clone();
                    rt.new_function(name, 1, move |rt, call| sillar_webapi_core::element::inner_html_set_unchecked(&c, rt, call))
                }
                _ if setter => found.1,
                _ => found.0,
            });
        }
    }
    for (_, class, method) in ITERATORS {
        let ctor = rt.get_property(global, class).map_err(|e| cx.jerr(e))?;
        let prototype = rt.get_property(ctor, "prototype").map_err(|e| cx.jerr(e))?;
        let make = rt.get_property(prototype, method).map_err(|e| cx.jerr(e))?;
        let object = rt.get_property(global, "Object").map_err(|e| cx.jerr(e))?;
        let prototype_of = rt.get_property(object, "getPrototypeOf").map_err(|e| cx.jerr(e))?;
        let made = rt.construct_object(ctor, &[]).map_err(|e| cx.jerr(e))?;
        let iterator = rt.call_function(make, made, &[]).map_err(|e| cx.jerr(e))?;
        let prototype = rt.call_function(prototype_of, Value::UNDEFINED, &[iterator]).map_err(|e| cx.jerr(e))?;
        values.push(rt.get_property(prototype, "next").map_err(|e| cx.jerr(e))?);
    }
    let list = rt.array(&values).map_err(|e| cx.jerr(e))?;
    cx.set_misc(rt, "originalValues", list);
    let c = cx.clone();
    let get = rt.new_function("", 0, move |rt, _| table(&c, rt));
    cx.set_misc(rt, "originals", get);
    Ok(())
}

/// La tabla por nombres.
pub(crate) fn table(cx: &Rc<Cx>, rt: &mut Runtime) -> HostResult {
    let made = cx.misc(rt, "originalTable");
    if made.is_object() {
        return Ok(made);
    }
    let list = cx.misc(rt, "originalValues");
    let table = cx.nobj(rt)?;
    let keep = rt.root(table);
    let names = WANTED
        .iter()
        .flat_map(|&(class, members)| std::iter::once(class.to_string()).chain(members.split_ascii_whitespace().map(move |m| format!("{class}.{m}"))))
        .chain(ITERATORS.iter().map(|i| i.0.to_string()));
    let mut freeze = Value::UNDEFINED;
    for (i, name) in (0..).zip(names) {
        let value = rt.get_index(list, i).map_err(|e| cx.jerr(e))?;
        rt.define_property(table, &name, value, true).map_err(|e| cx.jerr(e))?;
        if name == "Object.freeze" {
            freeze = value;
        }
    }
    call(cx, rt, freeze, Value::UNDEFINED, &[table])?;
    cx.set_misc(rt, "originalTable", table);
    drop(keep);
    Ok(table)
}
