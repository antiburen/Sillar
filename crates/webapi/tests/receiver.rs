//! Cada getter, setter y metodo de una interfaz de la plataforma lanza `TypeError` si `this` no es
//! de esa interfaz (WebIDL). La prueba recorre todas las que hay en la ventana, asi que una nueva
//! entra sola.
#![forbid(unsafe_code)]

mod common;
use common::*;
use sillar_webapi::*;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Lo que puede aceptar un `this` ajeno, con su motivo.
const EXCEPTIONS: &[&str] = &[
    // `[LegacyLenientThis]`: no hacen nada y dan `undefined`.
    "Document.onreadystatechange",
    "Document.onmouseenter",
    "Document.onmouseleave",
    "HTMLElement.onmouseenter",
    "HTMLElement.onmouseleave",
    "SVGElement.onmouseenter",
    "SVGElement.onmouseleave",
    "MathMLElement.onmouseenter",
    "MathMLElement.onmouseleave",
    "window.onmouseenter",
    "window.onmouseleave",
    // Son los iteradores de `Array.prototype`, que valen sobre cualquier objeto (tambien en Chrome).
    "NodeList.entries",
    "NodeList.keys",
    "NodeList.values",
    "DOMTokenList.entries",
    "DOMTokenList.keys",
    "DOMTokenList.values",
    // Los mismos, que aqui estan ademas como propios de `RadioNodeList` (Chrome los hereda).
    "RadioNodeList.entries",
    "RadioNodeList.keys",
    "RadioNodeList.values",
    // Y los de las listas de Typed OM, que se iteran por indice.
    "CSSNumericArray.entries",
    "CSSNumericArray.keys",
    "CSSNumericArray.values",
    "CSSTransformValue.entries",
    "CSSTransformValue.keys",
    "CSSTransformValue.values",
    "CSSUnparsedValue.entries",
    "CSSUnparsedValue.keys",
    "CSSUnparsedValue.values",
];

/// `builtins` son los globales del lenguaje, que no son de WebIDL. Deja en `report` cada miembro
/// que acepto el `this` ajeno.
const WALK: &str = r#"
globalThis.report = [];
(() => {
const builtins = new Set(BUILTINS);
// Lo que se crea al usarlo, creado: la envoltura tiene que seguir puesta despues.
for (const name of Object.getOwnPropertyNames(globalThis)) {
  try { const v = globalThis[name]; if (typeof v === 'function' && v.prototype) Object.getOwnPropertyNames(v.prototype); } catch (e) {}
}
for (const name of Object.getOwnPropertyNames(Object.getPrototypeOf(navigator))) { try { navigator[name]; } catch (e) {} }
const wrong = [['{}', () => ({})], ['prototype', p => p]];
const members = (label, owner, accepts) => {
  for (const key of Object.getOwnPropertyNames(owner)) {
    if (key === 'constructor') continue;
    const d = Object.getOwnPropertyDescriptor(owner, key);
    const list = d.get || d.set ? [['get', d.get], ['set', d.set]] : [['call', d.value]];
    for (const [kind, f] of list) {
      if (typeof f !== 'function' || !accepts(f)) continue;
      for (const [who, make] of wrong) {
        const name = label + '.' + key, note = how => report.push(name + ' ' + kind + ' ' + who + ' ' + how);
        let r;
        try { r = Reflect.apply(f, make(owner), ['']); }
        catch (e) { if (!(e instanceof TypeError)) note('threw ' + e.name); continue; }
        if (r instanceof Promise) r.then(() => note('resolved'), e => { if (!(e instanceof TypeError)) note('rejected ' + e.name); });
        else note('returned ' + typeof r);
      }
    }
  }
};
let interfaces = 0;
for (const name of Object.getOwnPropertyNames(globalThis)) {
  if (builtins.has(name) || !/^[A-Z]/.test(name)) continue;
  const ctor = globalThis[name];
  if (typeof ctor !== 'function' || !ctor.prototype) continue;
  interfaces++;
  members(name, ctor.prototype, () => true);
}
// Los miembros de `Window` van en el propio global: nulo y `undefined` son el global, `{}` no.
// (Las propiedades con mayuscula son constructores.)
for (const name of Object.getOwnPropertyNames(globalThis)) {
  if (builtins.has(name) || !/^[a-z]/.test(name)) continue;
  const d = Object.getOwnPropertyDescriptor(globalThis, name);
  for (const [kind, f] of [['get', d.get], ['set', d.set], ['call', d.value]]) {
    if (typeof f !== 'function') continue;
    const label = 'window.' + name + ' ' + kind + ' {} ';
    let r;
    try { r = Reflect.apply(f, {}, ['']); }
    catch (e) { if (!(e instanceof TypeError)) report.push(label + 'threw ' + e.name); continue; }
    if (r instanceof Promise) r.then(() => report.push(label + 'resolved'), e => { if (!(e instanceof TypeError)) report.push(label + 'rejected ' + e.name); });
    else report.push(label + 'returned');
  }
}
// Los `[LegacyUnforgeable]`, propios de su objeto y no del prototipo.
for (const [label, o] of [['location', globalThis.location], ['document', globalThis.document], ['event', new Event('x')]]) {
  if (!o) continue;
  for (const key of Object.getOwnPropertyNames(o)) {
    const d = Object.getOwnPropertyDescriptor(o, key);
    for (const [kind, f] of [['get', d.get], ['set', d.set], ['call', d.value]]) {
      if (typeof f !== 'function' || f === Object.prototype.valueOf) continue;
      const name = 'own:' + label + '.' + key + ' ' + kind + ' {} ';
      try { Reflect.apply(f, {}, ['']); report.push(name + 'returned'); }
      catch (e) { if (!(e instanceof TypeError)) report.push(name + 'threw ' + e.name); }
    }
  }
}
globalThis.interfaces = interfaces;
})();
'ok'
"#;

/// [`WALK`] con los globales del lenguaje, que se preguntan a un motor sin nada.
fn script() -> String {
    let mut bare = sillar_js::Runtime::new(sillar_js::Limits::default());
    let names = bare.eval("Object.getOwnPropertyNames(globalThis).join()", "nombres.js").expect("nombres");
    let names = bare.value_to_string(names).expect("texto");
    let list: Vec<String> = names.split(',').map(|n| format!("'{n}'")).collect();
    WALK.replace("BUILTINS", &format!("[{}]", list.join(",")))
}

fn page() -> (Window, Rc<Shared>) {
    window_with("<!DOCTYPE html><body><p>x", WindowOptions { url: "https://example.test/".into(), ..Default::default() })
}

fn check(report: &[String], interfaces: u32, at_least: u32) {
    assert!(interfaces > at_least, "solo {interfaces} interfaces recorridas");
    let wrong: Vec<&str> = report.iter().map(String::as_str).filter(|line| !EXCEPTIONS.contains(&line.split(' ').next().unwrap_or(""))).collect();
    assert!(wrong.is_empty(), "{} miembros aceptan un `this` ajeno:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_platform_member_rejects_a_foreign_this() {
    let (mut w, _) = page();
    js(&mut w, &script());
    // Las promesas ya estan resueltas al volver del primer guion.
    let report = js(&mut w, "report.join('\\n')");
    let interfaces = js(&mut w, "String(interfaces)").parse().unwrap_or(0);
    check(&report.lines().map(String::from).collect::<Vec<_>>(), interfaces, 300);
}

#[test]
fn every_platform_member_of_a_worker_rejects_a_foreign_this() {
    let (mut w, sh) = page();
    let worker = format!("{};setTimeout(() => postMessage(interfaces + '\\n' + report.join('\\n')), 0);", script());
    js(&mut w, "var got = null; const w = new Worker('/w.js'); w.onmessage = e => got = e.data; w.onerror = e => got = '0\\nerror: ' + e.message; 'ok'");
    let mut served = 0;
    // El plazo solo corta un cuelgue.
    let end = Instant::now() + Duration::from_secs(180);
    while js(&mut w, "String(got === null)") == "true" {
        w.run_tasks(1000);
        let requests: Vec<(RequestId, FetchRequest)> = sh.fetches.borrow()[served..].to_vec();
        served += requests.len();
        for (id, request) in requests {
            let head = ResponseHead {
                url: request.url,
                status: 200,
                status_text: "OK".into(),
                headers: vec![("Content-Type".into(), "text/javascript".into())],
                response_type: "basic".into(),
                redirected: false,
            };
            w.fetch_response(id, &head);
            w.fetch_data(id, worker.as_bytes());
            w.fetch_finished(id, true);
        }
        assert!(Instant::now() < end, "el worker no responde: {:?}", sh.console.borrow());
        std::thread::sleep(Duration::from_millis(1));
    }
    let got = js(&mut w, "got");
    eprintln!("{}", &got[..got.len().min(600)]);
    let mut lines = got.lines().map(String::from);
    let interfaces = lines.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    check(&lines.collect::<Vec<_>>(), interfaces, 50);
}
