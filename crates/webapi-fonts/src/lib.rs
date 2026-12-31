//! `document.fonts` (`FontFaceSet` como conjunto) y `FontFace`: las caras `@font-face` del
//! documento y las que crean sus scripts.
//!
//! Contra la huella digital: solo enumera las caras del propio documento y las de sus scripts,
//! nunca fuentes del sistema. Las que solo tienen origenes `local()` se quedan en `unloaded`;
//! con `local()` y `url()` juntos, el estado si deja ver si la fuente local esta instalada (pasa a
//! `loaded` sin descargar nada), como en Chrome. Las claves de cada cara son un contador opaco,
//! nunca direcciones, y la cola usa los intrinsecos que guarda al instalarse.
//!
//! En un worker (`self.fonts` y `FontFace`) solo hay las caras de sus scripts; se piden con su
//! origen, su referente y su CSP `font-src` ([`pump`]).
//!
//! Interno de sillar-webapi: el nucleo lo llama por su enganche (`areas`) y la fachada lo registra.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

use sillar_js::{CallInfo, HostResult, Runtime, Value};
use sillar_url::Url;
use sillar_webapi_core::bind::*;
use sillar_webapi_core::cx::{Cx, Res};
use sillar_webapi_core::events;
use sillar_webapi_core::obj::ObjData;
use sillar_webapi_host::fonts::{FontDownload, FontResponse};
use sillar_webapi_host::host::{Destination, FetchRequest, RequestId};
use std::rc::Rc;

/// Pone `document.fonts` y `FontFace`; en los workers, `self.fonts`.
#[doc(hidden)] // interno de sillar-webapi
pub fn install(cx: &Rc<Cx>, rt: &mut Runtime, worker: bool) -> Res<()> {
    let def = rt
        .eval_internal("(d=>(o,n,g)=>d(o,n,{__proto__:null,get:g,enumerable:true,configurable:true}))(Object.defineProperty)", "sillar:fonts-def")
        .map_err(|e| cx.jerr(e))?;
    // Solo en el global que hay: pedir el prototipo del otro lo construiria.
    let owner = if worker { "WorkerGlobalScope" } else { "Document" };
    let owner = rt.class_prototype(cx.c().get(owner));
    let c3 = cx.clone();
    let g = rt.new_function("get fonts", 0, move |rt, _| fonts_obj(&c3, rt));
    let k = rt.string("fonts")?;
    call(cx, rt, def, Value::UNDEFINED, &[owner, k, g])?;
    let c6 = cx.clone();
    let data = rt.new_function("faces", 0, move |rt, _| face_data(&c6, rt));
    let c7 = cx.clone();
    let op = rt.new_function("op", 3, move |rt, call| face_op(&c7, rt, call));
    let glue = rt.eval_internal(FONT_FACES, "sillar:fonts").map_err(|e| cx.jerr(e))?;
    let [later, ran] = sillar_webapi_core::deferred::helpers(cx, rt);
    call(cx, rt, glue, Value::UNDEFINED, &[data, op, later, ran])?;
    Ok(())
}

fn fonts_obj(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let g = rt.global_object();
    let v = cx.slot_get(rt, g, "fontSet")?;
    if v.is_object() {
        return Ok(v);
    }
    let c = cx.c().get("FontFaceSet");
    let v = cx.new_obj(rt, c, ObjData::Plain)?;
    let p = rt.create_promise();
    if loaded(cx) && !cx.with_host(|h, _| h.fonts_loading()) {
        rt.fulfill_promise(p, v).map_err(|e| cx.jerr(e))?;
    }
    cx.slot_set(rt, v, "ready", p)?;
    cx.slot_set(rt, g, "fontSet", v)?;
    Ok(v)
}

/// El documento ya cargo; un worker no tiene que esperar a nada.
fn loaded(cx: &Cx) -> bool {
    cx.page.borrow().ready_state == "complete" || sillar_webapi_core::worker::thread_services(cx).is_some()
}

/// Lo que llega de una peticion de un worker; `true` si era de una de sus fuentes.
#[doc(hidden)] // interno de sillar-webapi
pub fn response(cx: &Cx, id: RequestId, part: FontResponse<'_>) -> bool {
    cx.with_host(|h, _| h.script_fonts(false).is_some_and(|f| f.response(id, part)))
}

/// Tras cada turno de un worker: pide las fuentes que hagan falta. `true` si alguna cambio y hay
/// que avisar a los scripts ([`changed`]).
#[doc(hidden)] // interno de sillar-webapi
pub fn pump(cx: &Cx, _rt: &mut Runtime) -> bool {
    loop {
        let Some(downloads) = cx.with_host(|h, _| h.script_fonts(false).map(|f| f.downloads())) else { return false };
        if downloads.is_empty() {
            break;
        }
        for d in downloads {
            // Una que no sale pasa a su siguiente origen, que se pide en la vuelta siguiente.
            let id = fetch(cx, &d);
            cx.with_host(|h, _| {
                if let Some(f) = h.script_fonts(false) {
                    f.started(d.face, id);
                }
            });
        }
    }
    cx.with_host(|h, _| h.script_fonts(false).is_some_and(|f| f.take_progressed()))
}

/// Pide una fuente, como la pide una pagina: CORS, con su CSP `font-src` en cada salto.
fn fetch(cx: &Cx, d: &FontDownload) -> Option<RequestId> {
    // Contra la misma base que un `fetch` del worker.
    let url = Url::parse_with_base(&d.url, Some(&sillar_webapi_core::page::base_url(cx))).ok()?;
    let doc = sillar_webapi_core::page::policy_url(cx);
    let names = sillar_webapi_host::csp::FONT;
    if !sillar_webapi_core::csp::check_sample(cx, "font-src", url.as_str(), "", |p| p.allows_nonced(names, &url, &doc, "")) {
        return None;
    }
    let request = FetchRequest {
        opaque_origin: false,
        url: url.as_str().to_string(),
        method: "GET".into(),
        headers: Vec::new(),
        body: None,
        mode: "cors".into(),
        credentials: "same-origin".into(),
        cache: "default".into(),
        redirect: "follow".into(),
        referrer: Default::default(),
        integrity: String::new(),
        keepalive: false,
        destination: Destination::Font,
        csp_src: sillar_webapi_core::csp::source_lists(cx, names),
        paced: false,
        priority: Default::default(),
        progress: false,
        files: Vec::new(),
    };
    cx.with_host(|h, _| h.fetch(request))
}

/// Empezo o termino una carga de fuentes, o cargo el documento: resuelve las promesas de las
/// caras, dispara `loading`, `loadingdone` y `loadingerror` y cumple `ready`.
#[doc(hidden)] // interno de sillar-webapi
pub fn changed(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    let g = rt.global_object();
    let notify = cx.ex.fonts_notify.borrow().as_ref().map(|f| f.get(rt));
    let Some(notify) = notify else { return Ok(()) };
    let progress = cx.with_host(|h, d| h.font_progress(d));
    let set = cx.slot_get(rt, g, "fontSet")?;
    let loaded = keys(cx, rt, &progress.loaded)?;
    let failed = keys(cx, rt, &progress.failed)?;
    let loading = if progress.loading { Value::TRUE } else { Value::FALSE };
    call(cx, rt, notify, Value::UNDEFINED, &[set, loading, loaded, failed])?;
    Ok(())
}

fn keys(cx: &Cx, rt: &mut Runtime, list: &[usize]) -> Res<Value> {
    let mut out = Vec::with_capacity(list.len());
    for k in list {
        out.push(Value::number(*k as f64));
    }
    rt.array(&out).map_err(|e| cx.jerr(e))
}

/// Las caras `@font-face` del documento: `[clave, familia, estilo, peso, anchura, rango, display,
/// rasgos, estado, variant, ejes, ascenso, descenso, interlineado, size-adjust]` por cara.
fn face_data(cx: &Cx, rt: &mut Runtime) -> HostResult {
    let faces = cx.with_host(|h, d| h.font_faces(d));
    let mut out = Vec::with_capacity(faces.len());
    for f in faces {
        let mut row = vec![num(f.key as f64)?];
        for s in [&f.family, &f.style, &f.weight, &f.stretch, &f.unicode_range, &f.display, &f.feature_settings, f.status] {
            row.push(sv(rt, s)?);
        }
        // `font-variant` no es un descriptor de `@font-face`.
        for s in ["normal", &f.variation_settings, &f.ascent_override, &f.descent_override, &f.line_gap_override, &f.size_adjust] {
            row.push(sv(rt, s)?);
        }
        out.push(rt.array(&row).map_err(|e| cx.jerr(e))?);
    }
    rt.array(&out).map_err(|e| cx.jerr(e))
}

/// Operaciones de las caras creadas por scripts: `op(0, css)` crea (clave o -1), `op(1, clave)`
/// da el estado, `op(2, clave)` y `op(3, clave)` la meten y la sacan de `document.fonts`,
/// `op(4, clave)` la descarga, `op(5, css, buffer)` crea una con esos bytes, `op(6, font, text)`
/// carga las que haria falta (sus claves, o -1 si `font` no vale), `op(7, avisar)` guarda a
/// quien avisar de los cambios, `op(8, tipo, vestir)` dispara un suceso de `document.fonts`,
/// `op(9)` renueva `ready` si ya se cumplio y hay una carga, `op(10)` lo cumple si el documento cargo
/// y `op(11, clave, descriptor, valor)` cambia un descriptor (lo que se lee despues, o `false` si el
/// valor no cumple su gramatica).
fn face_op(cx: &Cx, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let which = c.arg(0).as_number().unwrap_or(-1.0);
    if which == 0.0 {
        let css = arg_str(cx, rt, c, 1)?;
        let key = cx.with_host(|h, d| h.font_face_create(d, &css));
        return num(key.map_or(-1.0, |k| k as f64));
    }
    match which {
        5.0 => {
            let css = arg_str(cx, rt, c, 1)?;
            let bytes = rt.buffer_bytes(c.arg(2)).map(<[u8]>::to_vec).unwrap_or_default();
            let key = cx.with_host(|h, d| h.font_face_binary(d, &css, &bytes));
            return num(key.map_or(-1.0, |k| k as f64));
        }
        6.0 => {
            let font = arg_str(cx, rt, c, 1)?;
            let text = arg_str(cx, rt, c, 2)?;
            return match cx.with_host(|h, d| h.fonts_load(d, &font, &text)) {
                Some(found) => keys(cx, rt, &found),
                None => num(-1.0),
            };
        }
        7.0 => {
            let notify = rt.root(c.arg(1));
            *cx.ex.fonts_notify.borrow_mut() = Some(notify);
            return Ok(Value::UNDEFINED);
        }
        8.0..=10.0 => return set_op(cx, rt, c, which),
        11.0 => return describe(cx, rt, c),
        _ => {}
    }
    let key = c.arg(1).as_number().filter(|k| *k >= 0.0).map_or(0, |k| k as usize);
    match which {
        1.0 => {
            let st = cx.with_host(|h, _| h.font_face_status(key));
            sv(rt, st)
        }
        2.0 | 3.0 => boolean(cx.with_host(|h, _| h.font_face_add(key, which == 2.0))),
        4.0 => {
            cx.with_host(|h, d| h.font_face_load(d, key));
            Ok(Value::UNDEFINED)
        }
        _ => Ok(Value::UNDEFINED),
    }
}

/// `op(11, clave, descriptor, valor)`: el valor se comprueba aunque la cara este en `error` (clave
/// -1) y no haya nada que cambiar.
fn describe(cx: &Cx, rt: &mut Runtime, c: &CallInfo) -> HostResult {
    let (name, value) = (arg_str(cx, rt, c, 2)?, arg_str(cx, rt, c, 3)?);
    let options = sillar_css::ParseOptions::default();
    let blank = sillar_css::FontFaceRule::parse_descriptors("", &options);
    let Some((_, read)) = blank.with_descriptor(&name, &value, &options) else { return boolean(false) };
    if let Some(key) = c.arg(1).as_number().filter(|k| *k >= 0.0) {
        cx.with_host(|h, d| h.font_face_set(d, key as usize, &name, &value));
    }
    sv(rt, &read)
}

/// `op(8, tipo, vestir)`, `op(9)` y `op(10)`, sobre `document.fonts`.
fn set_op(cx: &Cx, rt: &mut Runtime, c: &CallInfo, which: f64) -> HostResult {
    let g = rt.global_object();
    let set = cx.slot_get(rt, g, "fontSet")?;
    if !set.is_object() {
        return Ok(Value::UNDEFINED);
    }
    let ready = cx.slot_get(rt, set, "ready")?;
    let pending = rt.promise_state(ready).is_none();
    if which == 8.0 {
        let kind = arg_str(cx, rt, c, 1)?;
        let target = events::target_of(cx, rt, set)?;
        let (ev, d) = events::new_trusted_event(cx, rt, "Event", &kind, false, false)?;
        call(cx, rt, c.arg(2), Value::UNDEFINED, &[ev])?;
        events::dispatch(cx, rt, target, set, ev, d)?;
    } else if which == 9.0 && !pending && cx.with_host(|h, _| h.fonts_loading()) {
        let next = rt.create_promise();
        cx.slot_set(rt, set, "ready", next)?;
    } else if which == 10.0 && pending && loaded(cx) {
        rt.fulfill_promise(ready, set).map_err(|e| cx.jerr(e))?;
    }
    Ok(Value::UNDEFINED)
}

/// `FontFace` y `document.fonts` como conjunto (setlike) de caras: la misma regla da siempre el
/// mismo objeto. Estan las de las hojas del documento y, detras, las que los scripts crean con
/// `new FontFace(familia, origen, descriptores)` y anaden. El origen es una lista de `url()` y
/// `local()` o los bytes de la fuente. Las promesas de las caras y los sucesos del conjunto se
/// atienden cuando la pagina avisa de un cambio (`changed`).
const FONT_FACES: &str = r#"((faces, op, lazy, ran) => { const TE = TypeError, R = Reflect.apply, DP = Object.defineProperty, OC = Object.create, Str = String, Prom = Promise, DOMEx = DOMException;
  const MG = Map.prototype.get, MS = Map.prototype.set, MD = Map.prototype.delete, WG = WeakMap.prototype.get, WS = WeakMap.prototype.set, WH = WeakMap.prototype.has;
  const MapC = Map, ObjectC = Object, PThen = Promise.prototype.then, isView = ArrayBuffer.isView, AB = ArrayBuffer;
  const Ev = Event, construct = Reflect.construct, freeze = Object.freeze, gopd = Object.getOwnPropertyDescriptor;
  const setProto = ObjectC.setPrototypeOf, toStringTag = Symbol.toStringTag, iterator = Symbol.iterator, FFS = FontFaceSet;
  const Iter = ObjectC.getPrototypeOf([][iterator]());
  // La clase corre despues que la pagina: sus descriptores no heredan lo que ella haya puesto.
  const dp = (o, k, desc) => DP(o, k, setProto(desc, null));
  const mget = (m, k) => R(MG, m, [k]), mset = (m, k, v) => R(MS, m, [k, v]), mdel = (m, k) => R(MD, m, [k]);
  const wget = (m, k) => R(WG, m, [k]), wset = (m, k, v) => R(WS, m, [k, v]), whas = (m, k) => R(WH, m, [k]);
  const S = new WeakMap(), mine = new WeakMap(), promises = new WeakMap(), events = new WeakMap(), added = new MapC(); let sheet = new MapC();
  // Caras con una promesa por resolver, y lo terminado de la tanda de cargas en curso.
  let waiting = [], active = false, done = [], failed = [];
  const d = (o, k, v) => DP(o, k, { __proto__: null, value: v, writable: true, configurable: true });
  // `FontFace` y lo que hace `document.fonts`, al primer uso de cualquiera de ellos.
  const build = () => {
    const quote = s => { let out = '"'; for (let i = 0; i < s.length; i++) { const c = s[i]; out += c === '\\' || c === '"' ? '\\' + c : c === '\n' ? '\\a ' : c; } return out + '"'; };
    // Los descriptores del constructor, con su sitio en la fila y su nombre en CSS.
    const DESC = [['style', 2, 'font-style'], ['weight', 3, 'font-weight'], ['stretch', 4, 'font-stretch'], ['unicodeRange', 5, 'unicode-range'], ['display', 6, 'font-display'], ['featureSettings', 7, 'font-feature-settings'], ['variant', 9, 'font-variant'], ['variationSettings', 10, 'font-variation-settings'], ['ascentOverride', 11, 'ascent-override'], ['descentOverride', 12, 'descent-override'], ['lineGapOverride', 13, 'line-gap-override'], ['sizeAdjust', 14, 'size-adjust']];
    const netErr = () => new DOMEx('A network error occurred.', 'NetworkError');
    function FontFace(family, source) { const descriptors = arguments.length > 2 ? arguments[2] : undefined;
      if (!new.target) throw new TE("Failed to construct 'FontFace': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
      if (arguments.length < 2) throw new TE(`Failed to construct 'FontFace': 2 arguments required, but only ${arguments.length} present.`);
      family = Str(family); const ds = descriptors == null ? { __proto__: null } : ObjectC(descriptors);
      const r = [-1, family, 'normal', 'normal', 'normal', 'U+0-10FFFF', 'auto', 'normal', 'error', 'normal', 'normal', 'normal', 'normal', 'normal', '100%'];
      let css = '@font-face{font-family:' + quote(family) + ';', wrong;
      // Cada valor se comprueba solo: uno mal escrito deja la cara en `error` (css-font-loading 2.1).
      const take = (i, name, v) => {
        const value = Str(v), read = op(11, -1, name, value);
        if (read === false) { wrong = value; r[i] = ''; return; }
        r[i] = read;
        // `font-variant` no es un descriptor de `@font-face`: solo lo guarda el objeto.
        if (i !== 9) css += name + ':' + value + ';';
      };
      for (let i = 0; i < DESC.length; i++) { const v = ds[DESC[i][0]]; if (v !== undefined) take(DESC[i][1], DESC[i][2], v); }
      // `width` es el nombre nuevo de `stretch`.
      if (ds.width !== undefined && ds.stretch === undefined) take(4, 'font-stretch', ds.width);
      const binary = source instanceof AB || isView(source);
      r[0] = wrong !== undefined ? -1 : binary ? op(5, css, source) : op(0, css + 'src:' + Str(source) + '}');
      if (r[0] >= 0) r[8] = binary ? 'loaded' : 'unloaded';
      wset(S, this, r);
      wset(mine, this, true);
      if (r[0] < 0) { const m = promiseOf(this); m.settled = true; m.ko(new DOMEx(wrong !== undefined ? `Failed to construct 'FontFace': Failed to set '${wrong}' as a property value.` : binary ? 'Invalid font data in ArrayBuffer.' : `Failed to construct 'FontFace': The source provided ('${source}') could not be parsed as a value list.`, 'SyntaxError')); }
    }
    const P = FontFace.prototype;
    // Lo de `document.fonts`, para los miembros que ya estan en su prototipo.
    const M = { __proto__: null };
    dp(FontFace, 'prototype', { writable: false });
    const row = f => { const r = wget(S, f); if (!r) throw new TE('Illegal invocation'); return r; };
    const promiseOf = f => { let m = wget(promises, f); if (m) return m;
      let ok, ko; const p = new Prom((a, b) => { ok = a; ko = b; });
      // Que el rechazo no se informe, sin que `then` consulte la especie de la pagina.
      dp(p, 'constructor', { __proto__: null, value: undefined, configurable: true }); R(PThen, p, [undefined, () => {}]); delete p.constructor;
      m = { __proto__: null, p, ok, ko, settled: false, queued: false }; wset(promises, f, m); return m; };
    const settle = (f, st) => { const m = wget(promises, f); if (!m || m.settled) return; if (st === 'loaded') { m.settled = true; m.ok(f); }
      else if (st === 'error') { m.settled = true; m.ko(netErr()); } };
    const statusOf = f => { const r = row(f); const st = r[0] < 0 ? 'error' : op(1, r[0]); r[8] = st; settle(f, st); return st; };
    // Cada descriptor: su atributo, su sitio en la fila, su nombre en CSS y lo que vale sin poner.
    const attribute = (name, i, css, initial) => {
      const x = gopd({
        get [name]() { const r = row(this); return r.length > i ? r[i] : initial; },
        set [name](v) {
          const r = row(this), value = Str(v), read = op(11, r[0], css, value);
          if (read === false) throw new DOMEx(`Failed to set the '${name}' property on 'FontFace': Failed to set '${value}' as a property value.`, 'SyntaxError');
          dp(r, i, { value: read, writable: true, enumerable: true, configurable: true });
        },
      }, name);
      x.enumerable = x.configurable = true;
      dp(P, name, x);
    };
    attribute('family', 1, 'font-family', '');
    attribute('style', 2, 'font-style', 'normal');
    attribute('weight', 3, 'font-weight', 'normal');
    // `width` es el nombre nuevo de `stretch`.
    attribute('width', 4, 'font-stretch', 'normal');
    attribute('stretch', 4, 'font-stretch', 'normal');
    attribute('unicodeRange', 5, 'unicode-range', 'U+0-10FFFF');
    attribute('display', 6, 'font-display', 'auto');
    attribute('featureSettings', 7, 'font-feature-settings', 'normal');
    // Del 9 en adelante no vienen en la fila (el 8 es el estado).
    attribute('variant', 9, 'font-variant', 'normal');
    attribute('variationSettings', 10, 'font-variation-settings', 'normal');
    attribute('ascentOverride', 11, 'ascent-override', 'normal');
    attribute('descentOverride', 12, 'descent-override', 'normal');
    attribute('lineGapOverride', 13, 'line-gap-override', 'normal');
    attribute('sizeAdjust', 14, 'size-adjust', '100%');
    dp(P, 'status', { get() { return statusOf(this); }, enumerable: true, configurable: true });
    const loadedOf = f => { row(f); const m = promiseOf(f); statusOf(f);
      if (!m.settled && !m.queued) { m.queued = true; dp(waiting, waiting.length, { __proto__: null, value: f, writable: true, enumerable: true, configurable: true }); }
      return m.p; };
    dp(P, 'loaded', { get() { return loadedOf(this); }, enumerable: true, configurable: true });
    d(P, 'load', function load() { const r = row(this); if (r[0] >= 0) op(4, r[0]); op(9); return loadedOf(this); });
    dp(P, toStringTag, { value: 'FontFace', configurable: true });
    // Las caras de las hojas se guardan solo mientras siguen en ellas; las de los scripts, mientras
    // estan en el conjunto.
    const list = () => { const rows = faces(), out = [], next = new MapC();
      for (let i = 0; i < rows.length; i++) { const r = rows[i]; let f = mget(added, r[0]);
        if (!f) { f = mget(sheet, r[0]) || OC(P); mset(next, r[0], f); wset(S, f, r); }
        dp(out, i, { __proto__: null, value: f, writable: true, enumerable: true, configurable: true }); }
      sheet = next; return out; };
    const self = s => { if (!(s instanceof FFS)) throw new TE('Illegal invocation'); };
    const face = (f, m) => { if (!whas(S, f)) throw new TE(`Failed to execute '${m}' on 'FontFaceSet': parameter 1 is not of type 'FontFace'.`); };
    const IP = OC(Iter); d(IP, 'next', function () { return this.n(); });
    dp(IP, toStringTag, { value: 'FontFaceSet Iterator', configurable: true });
    const iter = (s, pair) => { self(s); const a = list(); let i = 0; const it = OC(IP);
      dp(it, 'n', { __proto__: null, value: () => i < a.length ? { value: pair ? [a[i], a[i++]] : a[i++], done: false } : { value: undefined, done: true } }); return it; };
    d(M, 'size', function () { self(this); return faces().length; });
    d(M, 'has', function has(f) { self(this); face(f, 'has'); const a = list(); for (let i = 0; i < a.length; i++) if (a[i] === f) return true; return false; });
    d(M, 'forEach', function forEach(cb, thisArg) { self(this); if (typeof cb !== 'function') throw new TE("Failed to execute 'forEach' on 'FontFaceSet': The callback provided as parameter 1 is not a function.");
      const a = list(); for (let i = 0; i < a.length; i++) R(cb, thisArg, [a[i], a[i], this]); });
    d(M, 'values', function values() { return iter(this, false); });
    d(M, 'entries', function entries() { return iter(this, true); });
    d(M, 'add', function add(f) { self(this); face(f, 'add'); const r = wget(S, f); if (whas(mine, f) && r[0] >= 0 && op(2, r[0])) mset(added, r[0], f); return this; });
    d(M, 'delete', ({ delete(f) { self(this); face(f, 'delete'); const r = wget(S, f); if (!whas(mine, f) || r[0] < 0 || !op(3, r[0])) return false; mdel(added, r[0]); return true; } }).delete);
    d(M, 'clear', function clear() { self(this); const a = list(); for (let i = 0; i < a.length; i++) { const r = wget(S, a[i]); if (whas(mine, a[i]) && op(3, r[0])) mdel(added, r[0]); } });
    const push = (a, v) => dp(a, a.length, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true });
    // Las caras del conjunto con esas claves, en el orden de las claves.
    const pick = keys => { const a = list(), out = [];
      for (let k = 0; k < keys.length; k++) for (let i = 0; i < a.length; i++) if (wget(S, a[i])[0] === keys[k]) { push(out, a[i]); break; }
      return out; };
    M.load = function (set, args) { return new Prom((ok, ko) => { self(set);
      if (args.length < 1) throw new TE("Failed to execute 'load' on 'FontFaceSet': 1 argument required, but only 0 present.");
      const font = Str(args[0]), keys = op(6, font, args[1] === undefined ? ' ' : Str(args[1]));
      if (keys === -1) throw new DOMEx(`Failed to execute 'load' on 'FontFaceSet': Could not resolve '${font}' as a font.`, 'SyntaxError');
      // `ready` es otra promesa desde que empieza la carga, como en Chrome.
      op(9);
      const found = pick(keys); let left = found.length;
      if (!left) ok(found);
      for (let i = 0; i < found.length; i++) R(PThen, loadedOf(found[i]), [() => { if (!--left) ok(found); }, ko]); }); };
    function FontFaceSetLoadEvent(type) { const init = arguments.length > 1 ? arguments[1] : undefined;
      if (!new.target) throw new TE("Failed to construct 'FontFaceSetLoadEvent': Please use the 'new' operator, this DOM object constructor cannot be called as a function.");
      if (arguments.length < 1) throw new TE("Failed to construct 'FontFaceSetLoadEvent': 1 argument required, but only 0 present.");
      const faces = []; if (init != null && init.fontfaces !== undefined) for (const f of init.fontfaces) push(faces, f);
      const e = construct(Ev, [type, init], new.target); wset(events, e, freeze(faces)); return e; }
    const EP = FontFaceSetLoadEvent.prototype;
    setProto(FontFaceSetLoadEvent, Ev); setProto(EP, Ev.prototype);
    dp(FontFaceSetLoadEvent, 'prototype', { writable: false });
    const fontfaces = function () { const f = wget(events, this); if (!f) throw new TE('Illegal invocation'); return f; };
    dp(fontfaces, 'name', { value: 'get fontfaces', configurable: true });
    dp(EP, 'fontfaces', { get: fontfaces, enumerable: true, configurable: true });
    dp(EP, toStringTag, { value: 'FontFaceSetLoadEvent', configurable: true });
    const fire = (type, faces) => op(8, type, e => { setProto(e, EP); wset(events, e, freeze(faces)); });
    M.changed = function (set, loading, ok, ko) {
      const rest = [];
      for (let i = 0; i < waiting.length; i++) { const f = waiting[i]; statusOf(f); if (!wget(promises, f).settled) push(rest, f); }
      waiting = rest;
      if (!set) return;
      for (let i = 0; i < ok.length; i++) push(done, ok[i]);
      for (let i = 0; i < ko.length; i++) push(failed, ko[i]);
      if (!active && (loading || done.length || failed.length)) { active = true; op(9); fire('loading', []); }
      if (active && !loading) { active = false; const a = pick(done), b = pick(failed); done = []; failed = [];
        fire('loadingdone', a); if (b.length) fire('loadingerror', b); }
      if (!loading) op(10);
    };
    ran('fonts', { __proto__: null, FontFace, FontFaceSetLoadEvent });
    return { __proto__: null, FontFace, FontFaceSetLoadEvent, M };
  };
  const FP = FFS.prototype;
  let built;
  const made = () => built || (built = build());
  lazy(globalThis, 'FontFace', () => made().FontFace);
  lazy(globalThis, 'FontFaceSetLoadEvent', () => made().FontFaceSetLoadEvent);
  // Sin nada que contar no hace falta construir las clases: solo se cumple `ready`.
  op(7, (set, loading, ok, ko) => {
    if (!built) { if (!set) return; if (!loading && !ok.length && !ko.length) { op(10); return; } }
    made().M.changed(set, loading, ok, ko);
  });
  d(FP, 'load', function load(font) { return made().M.load(this, arguments); });
  const via = (name, self, args) => R(made().M[name], self, args);
  dp(FP, 'size', { get() { return via('size', this, []); }, enumerable: true, configurable: true });
  d(FP, 'has', function has(f) { return via('has', this, [f]); });
  d(FP, 'forEach', function forEach(cb, thisArg) { return via('forEach', this, [cb, thisArg]); });
  d(FP, 'values', function values() { return via('values', this, []); });
  // En un `setlike`, `keys` es la misma funcion que `values` (WebIDL).
  d(FP, 'keys', FP.values);
  d(FP, 'entries', function entries() { return via('entries', this, []); });
  d(FP, iterator, FP.values);
  d(FP, 'add', function add(f) { return via('add', this, [f]); });
  d(FP, 'delete', ({ delete(f) { return via('delete', this, [f]); } }).delete);
  d(FP, 'clear', function clear() { return via('clear', this, []); });
})"#;
