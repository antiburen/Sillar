//! Lo que un guion ve del global de cada clase de contexto, entero (`volcado.js`): no cambia de una
//! carga a otra ni con el orden en que la pagina lee los nombres. Con `SILLAR_VOLCADO=<carpeta>`
//! escribe los volcados, para comparar dos versiones.
#![forbid(unsafe_code)]

mod common;
use common::threads::*;
use common::*;
use sillar_webapi::*;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

const DUMP: &str = include_str!("volcado.js");
/// La pagina lee todos los nombres del global, del ultimo al primero, antes de volcarlos.
const BACKWARDS: &str = "for (const k of Reflect.ownKeys(globalThis).reverse()) Object.getOwnPropertyDescriptor(globalThis, k);";

fn json_string(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// El volcado de una ventana, o de un marco en blanco de ella.
fn document(url: &str, framed: bool, before: &str) -> String {
    document_with(url, framed, before, DUMP)
}

/// Lo que da `code` en una ventana, o en un marco en blanco de ella, tras ejecutar `before`.
fn document_with(url: &str, framed: bool, before: &str, code: &str) -> String {
    let (mut w, _) = page(url);
    let code = json_string(&format!("{before}\n{code}"));
    if framed {
        js(&mut w, &format!("const f = document.createElement('iframe'); document.body.append(f); f.contentWindow.eval({code})"))
    } else {
        js(&mut w, &format!("(0, eval)({code})"))
    }
}

fn thread(kind: Thread, before: &str) -> String {
    in_thread(kind, before, DUMP)
}

/// Comprueba que el volcado sale igual dos veces y leyendo antes los nombres al reves, y lo guarda.
fn same(name: &str, dump: impl Fn(&str) -> String, has: &[&str], lacks: &[&str]) {
    let first = dump("");
    if let Ok(dir) = std::env::var("SILLAR_VOLCADO") {
        std::fs::write(std::path::Path::new(&dir).join(format!("{name}.txt")), &first).expect("volcado");
    }
    for n in has {
        assert!(first.contains(&format!("\n  {n} ")), "{name}: falta {n}");
    }
    for n in lacks {
        assert!(!first.contains(&format!("\n  {n} ")), "{name}: sobra {n}");
    }
    for (how, other) in [("otra carga", dump("")), ("leyendo al reves", dump(BACKWARDS))] {
        if let Some((n, (a, b))) = first.lines().zip(other.lines()).enumerate().find(|(_, (a, b))| a != b) {
            panic!("{name}, {how}: cambia la linea {n}\n  antes: {a}\n  ahora: {b}");
        }
        assert_eq!(first.len(), other.len(), "{name}, {how}: cambia el largo");
    }
}

#[test]
fn ventana_segura() {
    let dump = |b: &str| document("https://example.test/dir/page.html", false, b);
    same("ventana", dump, &["Node", "WebGLRenderingContext", "SharedWorker", "caches", "indexedDB"], &[]);
}

#[test]
fn ventana_no_segura() {
    let dump = |b: &str| document("http://example.test/dir/page.html", false, b);
    same("ventana-http", dump, &["Node", "indexedDB"], &["caches"]);
}

#[test]
fn marco_en_blanco() {
    let dump = |b: &str| document("https://example.test/dir/page.html", true, b);
    same("marco", dump, &["Node", "WebGLRenderingContext"], &["WebGL2RenderingContext"]);
}

#[test]
fn worker_dedicado() {
    let dump = |b: &str| thread(Thread::Dedicated, b);
    same("worker", dump, &["DedicatedWorkerGlobalScope", "Request"], &["Node", "Document"]);
}

#[test]
fn shared_worker() {
    let dump = |b: &str| thread(Thread::Shared, b);
    same("shared-worker", dump, &["SharedWorkerGlobalScope", "Request"], &["Node", "DedicatedWorkerGlobalScope"]);
}

#[test]
fn service_worker() {
    let dump = |b: &str| thread(Thread::Service, b);
    same("service-worker", dump, &["ServiceWorkerGlobalScope", "Request"], &["Node", "XMLHttpRequest"]);
}

#[test]
fn marco_en_blanco_no_seguro() {
    let dump = |b: &str| document("http://example.test/dir/page.html", true, b);
    same("marco-http", dump, &["Node"], &["SubtleCrypto", "WebGL2RenderingContext"]);
}

// ---- los nombres de cada global ----

/// Los nombres propios y heredados del global, con su forma: en que eslabon de la cadena estan,
/// sus atributos y si son un dato (y de que tipo) o un accesor.
const NAMES: &str = "(function () {
  const out = [];
  let depth = 0;
  for (let o = globalThis; o !== null; o = Object.getPrototypeOf(o), depth++) {
    const at = depth + ':' + Object.prototype.toString.call(o).slice(8, -1) + '.';
    for (const key of Reflect.ownKeys(o)) {
      const d = Object.getOwnPropertyDescriptor(o, key), data = 'value' in d;
      const flags = (data && d.writable ? 'w' : '-') + (d.enumerable ? 'e' : '-') + (d.configurable ? 'c' : '-');
      const kind = data ? typeof d.value : (d.get ? 'get' : '') + (d.set ? 'set' : '');
      out.push(at + (typeof key === 'symbol' ? '[' + key.description + ']' : key) + ' ' + flags + ' ' + kind);
    }
  }
  return out.sort().join(String.fromCharCode(10));
})()";

/// Cada clase de global tiene los nombres de su lista en `nombres/`, ni uno menos ni uno mas:
/// quitar uno (o que un worker lo pierda) falla, y anadir uno obliga a apuntarlo. Las listas se
/// reescriben con `SILLAR_NOMBRES=1`.
#[test]
fn cada_global_tiene_los_nombres_de_su_lista() {
    let url = "https://example.test/dir/page.html";
    let contexts = [
        ("ventana", document_with(url, false, "", NAMES)),
        ("marco", document_with(url, true, "", NAMES)),
        ("worker", in_thread(Thread::Dedicated, "", NAMES)),
        ("worker-modulo", in_thread(Thread::Module, "", NAMES)),
        ("shared-worker", in_thread(Thread::Shared, "", NAMES)),
        ("service-worker", in_thread(Thread::Service, "", NAMES)),
    ];
    let mut wrong = String::new();
    for (name, got) in contexts {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nombres").join(format!("{name}.txt"));
        if std::env::var_os("SILLAR_NOMBRES").is_some() {
            std::fs::write(&path, format!("{got}\n")).expect("lista");
            continue;
        }
        let held = std::fs::read_to_string(&path).expect("lista");
        let (held, got): (BTreeSet<&str>, BTreeSet<&str>) = (held.lines().collect(), got.lines().collect());
        let gone: Vec<&&str> = held.difference(&got).collect();
        let new: Vec<&&str> = got.difference(&held).collect();
        if !gone.is_empty() || !new.is_empty() {
            wrong.push_str(&format!("{name}: faltan {gone:#?}, sobran {new:#?}\n"));
        }
    }
    assert!(wrong.is_empty(), "{wrong}");
}

/// La planificacion y los avisos funcionan dentro de cada clase de worker, no solo estan.
#[test]
fn planificador_y_avisos_en_cada_hilo() {
    const PROBE: &str = "(async () => {
      const log = [], c = new TaskController();
      await scheduler.postTask(async () => { await scheduler.yield(); log.push('tarea'); }, { priority: 'user-blocking' });
      log.push((await Observable.from([1, 2]).map(v => v * 2).toArray()).join(''));
      const t = new EventTarget(), got = t.when('x').first();
      t.dispatchEvent(new Event('x'));
      log.push((await got).type);
      const o = new ReportingObserver(() => {});
      o.observe();
      log.push(o.takeRecords().length);
      c.setPriority('background');
      log.push(c.signal.priority, scheduler === self.scheduler);
      return log.join();
    })()";
    for kind in [Thread::Dedicated, Thread::Module, Thread::Shared, Thread::Service] {
        assert_eq!(in_thread(kind, "", PROBE), "tarea,24,x,0,background,true");
    }
}

/// En un worker no hay cadenas de CSS en las matrices: ni se leen ni se escriben.
#[test]
fn geometria_en_cada_hilo() {
    const PROBE: &str = "(() => {
      let texto = 'cadena';
      try { new DOMMatrix('matrix(1,0,0,1,0,0)'); } catch (e) { texto = e.name; }
      return [texto, String(new DOMMatrix()), 'setMatrixValue' in DOMMatrix.prototype, typeof WebKitCSSMatrix, typeof DOMQuad].join();
    })()";
    for kind in [Thread::Dedicated, Thread::Module, Thread::Shared, Thread::Service] {
        assert_eq!(in_thread(kind, "", PROBE), "TypeError,[object DOMMatrix],false,undefined,function");
    }
}

// ---- las clases se construyen al pedirlas ----

const HTTPS: &str = "https://example.test/dir/page.html";

/// La pagina trampea los prototipos base: cualquier lectura o escritura que pase por ellos cuenta y
/// falla. `__limpiar()` los deja como estaban y devuelve las veces que se llamo a algo suyo.
const DIRTY: &str = "(function () {
  let calls = 0;
  const O = Object, dp = O.defineProperty, gopd = O.getOwnPropertyDescriptor, undo = [];
  const hit = () => { calls++; throw new Error('pagina'); };
  const trap = (o, k) => {
    const old = gopd(o, k);
    if (old !== undefined) O.setPrototypeOf(old, null);
    undo[undo.length] = [o, k, old];
    dp(o, k, { __proto__: null, configurable: true, get: hit, set: hit });
  };
  const names = ['name', 'length', 'prototype', 'caller', 'get', 'set', 'value', 'writable', 'enumerable', 'configurable',
    'constructor', 'Node', 'EventTarget', 'Event', 'Element', 'HTMLElement', 'nodeType', 'addEventListener', 'ELEMENT_NODE',
    Symbol.toStringTag, Symbol.species, Symbol.iterator, '0', '1'];
  for (let i = 0; i < names.length; i++) trap(Object.prototype, names[i]);
  trap(Array.prototype, '0'); trap(Array.prototype, '1');
  trap(Function.prototype, 'toString'); trap(Function.prototype, 'call'); trap(Function.prototype, 'apply'); trap(Function.prototype, 'bind');
  trap(Function.prototype, 'prototype');
  self.__limpiar = () => {
    for (let i = undo.length - 1; i >= 0; i--) {
      const o = undo[i][0], k = undo[i][1], old = undo[i][2];
      if (old === undefined) delete o[k]; else dp(o, k, old);
    }
    delete self.__limpiar;
    Array.prototype.length = 0;
    return String(calls);
  };
})()";

/// Lee el descriptor de cada nombre del global: construye todas las clases.
const READ_ALL: &str =
    "(function () { const k = Reflect.ownKeys(globalThis); for (let i = 0; i < k.length; i++) Object.getOwnPropertyDescriptor(globalThis, k[i]); })()";

fn dump_of(w: &mut Window) -> String {
    js(w, &format!("(0, eval)({})", json_string(DUMP)))
}

fn assert_same(name: &str, clean: &str, other: &str) {
    if let Some((n, (a, b))) = clean.lines().zip(other.lines()).enumerate().find(|(_, (a, b))| a != b) {
        panic!("{name}: cambia la linea {n}\n  limpio: {a}\n  ahora:  {b}");
    }
    assert_eq!(clean.len(), other.len(), "{name}: cambia el largo");
}

#[test]
fn construir_no_llama_a_nada_de_la_pagina() {
    let clean = dump_of(&mut page(HTTPS).0);
    let (mut w, _) = page(HTTPS);
    js(&mut w, DIRTY);
    js(&mut w, READ_ALL);
    assert_eq!(js(&mut w, "__limpiar()"), "0");
    assert_same("con los prototipos trampeados", &clean, &dump_of(&mut w));
}

#[test]
fn con_los_prototipos_congelados() {
    let (mut w, _) = page(HTTPS);
    js(&mut w, "Object.freeze(Object.prototype); Object.freeze(Function.prototype); Object.freeze(Array.prototype);");
    js(&mut w, READ_ALL);
    check(
        &mut w,
        r#"
        let n = 0;
        for (const k of Reflect.ownKeys(globalThis)) {
          const d = Object.getOwnPropertyDescriptor(globalThis, k), C = d.value;
          if (typeof C !== 'function' || !Object.getOwnPropertyDescriptor(C, 'prototype') || C.prototype === undefined) continue;
          if (C.name === k && C.prototype.constructor === C) n++;
        }
        eq(n > 300, true);
        eq(Object.getPrototypeOf(HTMLTableElement.prototype), HTMLElement.prototype);
        eq(Object.getPrototypeOf(HTMLElement), Element);
        "#,
    );
}

/// El navegador crea objetos de clases cuyo nombre global la pagina cambio o borro antes de que
/// nadie las leyera: salen con la cadena de siempre.
#[test]
fn el_nombre_global_no_cuenta_para_construir() {
    let (mut w, _) = page(HTTPS);
    check(
        &mut w,
        r#"
        try { Object.freeze(window); } catch (e) { eq(e.name, 'TypeError'); }
        Object.defineProperty(window, 'HTMLTableElement', { value: 5, writable: false, configurable: false });
        delete window.Comment;
        window.HTMLVideoElement = 1;
        window.HTMLElement = function falsa() {};
        window.Attr = null;
        const table = document.createElement('table'), video = document.createElement('video');
        const chain = o => { const out = []; for (let p = Object.getPrototypeOf(o); p; p = Object.getPrototypeOf(p)) out.push(p.constructor.name); return out.join(' '); };
        eq(chain(table), 'HTMLTableElement HTMLElement Element Node EventTarget Object');
        eq(chain(video), 'HTMLVideoElement HTMLMediaElement HTMLElement Element Node EventTarget Object');
        eq(chain(document.createComment('c')), 'Comment CharacterData Node EventTarget Object');
        table.setAttribute('x', '1');
        eq(chain(table.getAttributeNode('x')), 'Attr Node EventTarget Object');
        eq(window.HTMLTableElement, 5); eq(window.Comment, undefined); eq(window.HTMLVideoElement, 1);
        "#,
    );
}

#[test]
fn construir_con_el_recolector_en_estres() {
    let clean = dump_of(&mut page(HTTPS).0);
    // Leer un descriptor de una interfaz de guion lo carga (son propiedades de datos). Los guiones
    // grandes se cargan antes: en estres tardarian un minuto. El presupuesto crece como en
    // `stressed_window`.
    let mut options = WindowOptions { url: HTTPS.into(), ..Default::default() };
    options.task_time_limit *= 90;
    let (mut w, _) = page_with(options);
    // Los nombres pendientes sobreviven a una recoleccion antes de construir nada.
    w.collect_garbage();
    js(&mut w, "for (const k of ['AudioContext', 'ReadableStream', 'IDBRequest', 'Navigation', 'ServiceWorker']) window[k]; '1'");
    w.collect_garbage();
    w.runtime().set_gc_stress(true);
    js(&mut w, READ_ALL);
    w.runtime().set_gc_stress(false);
    assert_same("con el recolector en estres", &clean, &dump_of(&mut w));
}

/// Construir clases con el monton al limite es como cualquier otra reserva: como mucho un
/// `RangeError` en el guion, y al liberar la ventana esta entera.
#[test]
fn sin_memoria_no_queda_nada_a_medias() {
    const HEAP: usize = 48 << 20;
    let small = || {
        let opts = WindowOptions { url: HTTPS.into(), limits: sillar_js::Limits { heap_bytes: HEAP, ..Default::default() }, ..Default::default() };
        let shared = Rc::new(Shared { seed: Cell::new(0x9e3779b97f4a7c15), service_workers: Cell::new(true), ..Default::default() });
        window_with_shared("<!DOCTYPE html><html><head></head><body></body></html>", opts, shared).0
    };
    let clean = dump_of(&mut small());
    let mut w = small();
    js(
        &mut w,
        "self.keys = Reflect.ownKeys(globalThis); self.ballast = []; try { for (;;) ballast.push(new Array(500).fill(1.5)); } catch (e) { ballast.length -= 4; }",
    );
    let built = w.runtime().built_classes();
    let out = w.eval("for (let i = 0; i < keys.length; i++) { try { Object.getOwnPropertyDescriptor(globalThis, keys[i]); } catch (e) { if (e.name !== 'RangeError') throw e; } }", "leer");
    assert!(out.as_ref().is_ok() || out.as_ref().is_err_and(|e| e.contains("Out of memory")), "{out:?}");
    assert!(w.runtime().built_classes() > built);
    assert!(w.runtime().memory_usage() > HEAP - (1 << 20), "no se llego al limite");
    w.collect_garbage();
    js(&mut w, "delete self.ballast; delete self.keys;");
    w.collect_garbage();
    js(&mut w, READ_ALL);
    assert_same("despues de quedarse sin memoria", &clean, &dump_of(&mut w));
}

/// Lo que llega clonado a un worker que nunca leyo su interfaz sale de su clase.
#[test]
fn clonar_hacia_quien_no_ha_leido_la_interfaz() {
    // Primero la clase de cada objeto, y solo despues el nombre global.
    const SHOW: &str = "c => { const C = Object.getPrototypeOf(c).constructor; return C.name + ':' + (C === self[C.name]); }";
    let (mut w, sh) = page(HTTPS);
    let script = format!("onmessage = e => fetch('/volcado', {{ method: 'POST', body: [...e.data, ...e.ports].map({SHOW}).join('|') }});");
    js(
        &mut w,
        "self.w = new Worker('w.js'); const c = new MessageChannel();
         crypto.subtle.generateKey({ name: 'AES-GCM', length: 128 }, true, ['encrypt'])
           .then(k => w.postMessage([new Blob(['a']), new File(['b'], 'n'), new DOMException('m', 'AbortError'), k], [c.port1]));",
    );
    assert_eq!(receive(&mut w, &sh, &script), "Blob:true|File:true|DOMException:true|CryptoKey:true|MessagePort:true");
}

/// Las cadenas, los `instanceof` y lo que los guiones internos anaden a las interfaces salen igual
/// se lea antes el hijo o el padre.
#[test]
fn instanceof_y_herencia_en_cualquier_orden() {
    const CHECKS: &str = r#"
        const NS = 'http://www.w3.org/2000/svg', el = n => document.createElementNS(NS, n);
        const s = el('svg'), r = el('rect'), t = el('text');
        document.body.appendChild(s); s.appendChild(r); s.appendChild(t); t.textContent = 'ab';
        const v = document.createElement('video');
        for (const C of [HTMLVideoElement, HTMLMediaElement, HTMLElement, Element, Node, EventTarget]) eq(v instanceof C, true, C.name);
        eq(v instanceof HTMLDivElement, false);
        eq(Object.getPrototypeOf(HTMLVideoElement), HTMLMediaElement);
        eq(new File([], 'n') instanceof Blob, true);
        for (const C of [SVGRectElement, SVGGeometryElement, SVGGraphicsElement, SVGElement, Element]) eq(r instanceof C, true, C.name);
        eq(r.viewportElement, s);
        s.setAttribute('viewBox', '0 1 2 3'); eq(s.viewBox.baseVal.height, 3);
        // Como en los demas navegadores, son interfaces aparte de las de Geometry.
        eq(s.createSVGRect() instanceof SVGRect, true); eq(s.createSVGRect() instanceof DOMRectReadOnly, false);
        eq(s.createSVGPoint() instanceof DOMPoint, false); eq(s.createSVGMatrix() instanceof SVGMatrix, true);
        eq(s.createSVGNumber() instanceof SVGNumber, true); eq(s.createSVGTransform() instanceof SVGTransform, true);
        eq(t.LENGTHADJUST_SPACINGANDGLYPHS, 2); eq(SVGTextContentElement.LENGTHADJUST_SPACING, 1);
        eq(typeof t.textLength.baseVal.value, 'number');
        eq(SVGGradientElement.SVG_SPREADMETHOD_REPEAT, 3);
        eq(NodeFilter.SHOW_ALL, 0xFFFFFFFF); eq(Node.ELEMENT_NODE, 1); eq(document.body.ELEMENT_NODE, 1);
    "#;
    const PARENTS_FIRST: &str = "void EventTarget; void Node; void Element; void SVGElement; void HTMLElement; void DOMRectReadOnly; void Blob;";
    for before in ["", PARENTS_FIRST] {
        let (mut w, _) = page(HTTPS);
        js(&mut w, before);
        check(&mut w, CHECKS);
    }
    let (mut w, sh) = page(HTTPS);
    let script = "onmessage = () => fetch('/volcado', { method: 'POST', body: [
        new File([], 'a') instanceof Blob, self instanceof DedicatedWorkerGlobalScope, self instanceof WorkerGlobalScope,
        self instanceof EventTarget, Object.getPrototypeOf(File.prototype) === Blob.prototype, typeof MediaSource.canConstructInDedicatedWorker,
      ].join() });";
    js(&mut w, "new Worker('w.js').postMessage(0);");
    assert_eq!(receive(&mut w, &sh, script), "true,true,true,true,true,boolean");
}

/// Lo que un guion puede ver de su ventana llamando a los accesores (los del global, `navigator`,
/// `screen` y `document`): de cada nombre, su tipo; y que contextos de lienzo da.
const PROBE: &str = "(function () {
  const out = [];
  const type = (o, k) => { try { const v = o[k]; return v === null ? 'null' : typeof v; } catch (e) { return 'lanza ' + e.name; } };
  const all = (name, o) => {
    const names = new Set();
    for (let p = o; p && p !== Object.prototype; p = Object.getPrototypeOf(p)) for (const k of Object.getOwnPropertyNames(p)) names.add(k);
    for (const k of [...names].sort()) if (!/^[0-9]+$/.test(k)) out.push(name + '.' + k + ' ' + type(o, k));
  };
  all('window', window);
  all('navigator', navigator);
  for (const kind of ['2d', 'webgl', 'webgl2', 'bitmaprenderer']) out.push('lienzo ' + kind + ' ' + (document.createElement('canvas').getContext(kind) === null ? 'no' : 'si'));
  out.push('seguro ' + isSecureContext);
  return out.sort().join('\\n');
})()";

/// El documento en blanco de un marco ofrece lo mismo que la ventana que lo contiene: ni mas en una
/// pagina `http` (`caches`, `deviceMemory`, `userAgentData`...), ni menos (lienzos, WebGL).
#[test]
fn marco_en_blanco_como_su_ventana() {
    let mut wrong = Vec::new();
    for url in ["https://example.test/dir/page.html", "http://example.test/dir/page.html"] {
        let shared = Rc::new(Shared { seed: Cell::new(0x9e3779b97f4a7c15), service_workers: Cell::new(true), ..Default::default() });
        shared.canvas.set(true);
        shared.webgl.set(true);
        shared.webgl2.set(true);
        let (mut w, _) =
            window_with_shared("<!DOCTYPE html><html><head></head><body></body></html>", WindowOptions { url: url.into(), ..Default::default() }, shared);
        let code = json_string(PROBE);
        let dump = json_string(DUMP);
        let window_probe = js(&mut w, &format!("(0, eval)({code})"));
        let window_dump = js(&mut w, &format!("(0, eval)({dump})"));
        js(&mut w, "self.f = document.createElement('iframe'); document.body.append(f); 'ok'");
        let frame_probe = js(&mut w, &format!("f.contentWindow.eval({code})"));
        let frame_dump = js(&mut w, &format!("f.contentWindow.eval({dump})"));
        for (what, window, frame) in [("accesores", window_probe, frame_probe), ("volcado", window_dump, frame_dump)] {
            if let Ok(dir) = std::env::var("SILLAR_VOLCADO") {
                let scheme = &url[..url.find(':').unwrap_or(0)];
                std::fs::write(std::path::Path::new(&dir).join(format!("{scheme}-{what}-ventana.txt")), &window).expect("volcado");
                std::fs::write(std::path::Path::new(&dir).join(format!("{scheme}-{what}-marco.txt")), &frame).expect("volcado");
            }
            // `frameElement` es lo unico que ha de diferir: el elemento del marco, o `null` arriba.
            let lines = |s: &str| s.lines().filter(|l| !l.starts_with("window.frameElement ")).map(str::to_string).collect::<BTreeSet<String>>();
            let (a, b) = (lines(&window), lines(&frame));
            let only_window: Vec<&String> = a.difference(&b).collect();
            let only_frame: Vec<&String> = b.difference(&a).collect();
            if !only_window.is_empty() || !only_frame.is_empty() {
                wrong.push(format!("{url}, {what}:\nsolo en la ventana {only_window:#?}\nsolo en el marco {only_frame:#?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Desde el documento en blanco de un marco no se llega a los service workers: las peticiones se
/// contestan, no se quedan esperando.
#[test]
fn service_workers_en_un_marco_en_blanco() {
    let (mut w, sh) = page("https://example.test/dir/page.html");
    js(
        &mut w,
        "const f = document.createElement('iframe'); document.body.append(f); const sw = f.contentWindow.navigator.serviceWorker; self.log = [];
         sw.register('/sw.js').then(() => log.push('registrado'), e => log.push('register ' + e.name));
         sw.getRegistration().then(r => log.push('getRegistration ' + r), e => log.push(e.name));
         sw.getRegistrations().then(r => log.push('getRegistrations ' + r.length), e => log.push(e.name));
         'ok'",
    );
    for _ in 0..10 {
        w.run_tasks(1000);
    }
    assert_eq!(js(&mut w, "log.sort().join()"), "getRegistration undefined,getRegistrations 0,register InvalidStateError", "{:?}", sh.console.borrow());
}

/// Las clases que la instalacion de una ventana y la del documento en blanco de un marco dejan ya
/// construidas. Los topes solo pueden bajar: algo que lea o mueva descriptores al instalar las
/// construiria sin que se note mas que en el coste. Enumerar un global y preguntar con `in` no
/// construye nada.
#[test]
fn instalar_no_construye_mas_clases_de_las_que_ya_toca() {
    const ENUMERATE: &str = "for (const o of [g, g.Window.prototype]) { g.Object.getOwnPropertyNames(o); g.Reflect.ownKeys(o); for (const k in o) k in o; } 'Animation' in g && 'URLPattern' in g";
    let (mut w, _) = page(HTTPS);
    let window = w.runtime().built_classes();
    assert!(window <= 83, "la ventana construye {window}");
    js(&mut w, "self.g = self; self.f = document.createElement('iframe'); self.body = document.body; 1");
    let before = w.runtime().built_classes();
    assert_eq!(js(&mut w, ENUMERATE), "true");
    assert_eq!(w.runtime().built_classes(), before, "enumerar el global de la ventana");
    js(&mut w, "body.appendChild(f); g = f.contentWindow; 1");
    let frame = w.runtime().built_classes() - before;
    assert!(frame <= 83, "un marco en blanco construye {frame}");
    let before = w.runtime().built_classes();
    assert_eq!(js(&mut w, ENUMERATE), "true");
    assert_eq!(w.runtime().built_classes(), before, "enumerar el global de un marco");
}

/// Las interfaces que se instalan al usarlas son desde el principio propiedades de datos, no se
/// cargan hasta que se leen, lo que la pagina ponga antes se queda y las de un marco son suyas.
#[test]
fn las_interfaces_perezosas_son_datos_y_no_se_cargan_antes() {
    const NAMES: &str = "['IDBRequest', 'Cache', 'BroadcastChannel', 'ReadableStream', 'Navigation', 'AudioContext']";
    let (mut w, _) = window();
    let before = w.deferred_ran();
    js(
        &mut w,
        &format!(
            "for (const k of {NAMES}) if (!(k in window)) throw new Error(k);\
        Object.getOwnPropertyNames(window); window.IDBFactory = 5; delete window.CacheStorage; window.Lock = 6; '1'"
        ),
    );
    assert_eq!(w.deferred_ran(), before);
    let shapes = js(
        &mut w,
        &format!(
            "{NAMES}.map(k => {{ const d = Object.getOwnPropertyDescriptor(window, k);\
        return [typeof d.value, d.writable, d.enumerable, d.configurable].join(); }}).join(';')"
        ),
    );
    assert_eq!(shapes, ["function,true,false,true"; 6].join(";"));
    // Cargar el guion no pisa lo que la pagina puso o borro.
    assert_eq!(js(&mut w, "[IDBFactory, typeof CacheStorage, Lock].join()"), "5,undefined,6");
    let ran = w.deferred_ran();
    for module in ["indexeddb", "cache", "coord", "streams", "navigation", "webaudio"] {
        assert!(ran.iter().any(|n| n == module), "{module}: {ran:?}");
    }
    let framed = js(
        &mut w,
        &format!(
            "const f = document.createElement('iframe'); document.body.append(f); const c = f.contentWindow;\
        {NAMES}.filter(k => {{ let p = c[k].prototype; while (Object.getPrototypeOf(p) !== null) p = Object.getPrototypeOf(p); return p !== c.Object.prototype; }}).join()"
        ),
    );
    assert_eq!(framed, "");
}

/// Los constructores que piden los IDL y faltaban, o pedian menos de lo que dicen.
#[test]
fn los_constructores_que_faltaban_hacen_lo_que_dice_su_norma() {
    let (mut w, _) = window();
    let out = js(
        &mut w,
        r#"
        const caught = f => { try { f(); return 'no'; } catch (e) { return e.name; } };
        const p = new ProcessingInstruction('a', 'b'), q = new ProcessingInstruction('c');
        class Mine extends ProcessingInstruction {}
        const init = { time: 2, rootBounds: null, boundingClientRect: { x: 1, width: 3 }, intersectionRect: {},
            isIntersecting: 1, isVisible: true, intersectionRatio: 0.5, target: document.body };
        const e = new IntersectionObserverEntry(init);
        const rect = e.boundingClientRect;
        [p.target, p.data, p.nodeType, p.ownerDocument === document, q.data === '', new Mine('m') instanceof Mine,
         caught(() => new ProcessingInstruction('a', '?>')), caught(() => new ProcessingInstruction('1')), caught(() => new ProcessingInstruction()),
         e.time, e.rootBounds, rect.constructor.name, rect.x, rect.width, e.isIntersecting, e.isVisible, e.intersectionRatio, e.target === document.body,
         caught(() => new IntersectionObserverEntry({ ...init, target: {} })), caught(() => new IntersectionObserverEntry({ ...init, time: undefined })),
         caught(() => new IntersectionObserverEntry()), caught(() => new FormDataEvent('formdata'))].join()
    "#,
    );
    assert_eq!(
        out,
        "a,b,7,true,true,true,InvalidCharacterError,InvalidCharacterError,TypeError,2,,DOMRectReadOnly,1,3,true,true,0.5,true,TypeError,TypeError,TypeError,TypeError"
    );
}
