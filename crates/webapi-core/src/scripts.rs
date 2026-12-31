//! Estado de los scripts de una pagina y lo que de ellos miran la CSP y otras areas; prepararlos y
//! ejecutarlos es de `sillar-webapi-scripts`.

use crate::bind::Cls;
use crate::csp::{Kind, Policy};
use crate::cx::{Cx, Res};
use crate::events;
use crate::host::RequestId;
use crate::modules::Fail;
use sillar_dom::NodeId;
use sillar_js::{ModuleId, Prepared, Rooted, Runtime};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Bytes maximos de un script externo.
pub const MAX_SCRIPT_BYTES: usize = 64 << 20;

/// Lo que termino de compilarse en otro hilo: un script clasico (por su peticion) o un modulo
/// (su entrada y su URL).
#[doc(hidden)] // interno de sillar-webapi
pub enum Done {
    Script(RequestId, Prepared),
    Module(usize, String, Prepared),
}

/// Compilaciones terminadas en otros hilos que aun no recogio la pagina.
#[doc(hidden)] // interno de sillar-webapi
pub type Compiled = Arc<Mutex<Vec<Done>>>;

#[doc(hidden)] // interno de sillar-webapi
pub struct Pending {
    pub node: Rooted,
    pub url: String,
    pub source: Option<String>,
    pub failed: bool,
    pub request: Option<RequestId>,
    /// Script de modulo: su grafo y, cuando `source` ya no es `None`, en que acabo.
    pub module: Option<(u32, Result<ModuleId, Fail>)>,
    /// Codigo ya compilado en otro hilo (entonces `source` queda vacio).
    pub prepared: Option<Prepared>,
    /// Llego de otro origen sin CORS: sus errores no se cuentan ("muted errors").
    pub muted: bool,
    /// Su elemento, si por `blocking=render` retiene el pintado hasta ejecutarse.
    pub render: Option<NodeId>,
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct ScriptState {
    pub policies: Vec<Policy>,
    pub current: Option<NodeId>,
    pub blocking: Option<Pending>,
    pub defer: Vec<Pending>,
    pub in_order: Vec<Pending>,
    pub async_set: Vec<Pending>,
    /// Peticion -> (bytes recibidos, charset de la respuesta, estado HTTP).
    /// Descargas de scripts clasicos: cuerpo, `charset`, estado y el nonce del elemento (para
    /// comprobar la URL final tras una redireccion).
    pub fetches: HashMap<RequestId, (Vec<u8>, Option<String>, u16, String, String)>,
    pub modules: crate::modules::State,
    /// Elementos `<script type=module>` preparados.
    pub module_nodes: Vec<NodeId>,
    /// Compilaciones en otros hilos: las terminadas y cuantas faltan.
    pub compiled: Compiled,
    pub compiling: usize,
    pub parsing: bool,
    pub dcl_fired: bool,
    /// `window.stop()` corto el analisis: `document.write` y `document.open` quedan sin efecto.
    pub aborted: bool,
    pub write_depth: u32,
    /// Lo que escribe un script externo o de modulo sin punto de insercion se ignora.
    pub ignore_writes: u32,
    /// Mayor que 0 mientras corre un script asincrono o en orden: no lo puso el analizador, asi
    /// que no tiene punto de insercion aunque el documento aun se este leyendo.
    pub off_parser: u32,
    /// `document.open()` abrio el documento y aun no se ha cerrado.
    pub reopened: bool,
    /// El documento escrito es el de la URL `javascript:` del `src` de su marco: el `load` del
    /// elemento lo da quien cargo el marco, no el cierre del documento.
    pub no_frame_load: bool,
}

impl ScriptState {
    /// El grafo `g` de un script de modulo ha terminado.
    pub fn module_ready(&mut self, g: u32, outcome: Result<ModuleId, Fail>) {
        let all = self.defer.iter_mut().chain(&mut self.in_order).chain(&mut self.async_set);
        for s in all {
            if let Some(m) = s.module.as_mut().filter(|m| m.0 == g) {
                m.1 = outcome;
                s.source = Some(String::new());
                return;
            }
        }
    }
    /// Scripts que aun no se ejecutaron, contando lo que se compila en otros hilos.
    pub fn pending_count(&self) -> usize {
        self.blocking.is_some() as usize + self.defer.len() + self.in_order.len() + self.async_set.len() + self.compiling
    }
}

/// Compilar WebAssembly (`'wasm-unsafe-eval'` o `'unsafe-eval'` en `script-src`). Si no se permite, lo
/// avisa en la consola.
#[doc(hidden)] // interno de sillar-webapi
pub fn wasm_allowed(cx: &Cx) -> bool {
    // Como `eval`: avisa de cada politica que lo niega y solo bloquean las que no son de solo aviso.
    crate::csp::check(cx, "script-src", "wasm-eval", |p| p.allows_wasm())
}
#[doc(hidden)] // interno de sillar-webapi
pub fn csp_inline(cx: &Cx, kind: Kind, nonce: &str, source: &str) -> bool {
    // Los hashes necesitan al integrador: se decide primero, se avisa despues.
    let policies = cx.page.borrow().scripts.policies.clone();
    let oks: Vec<bool> = {
        let mut h = cx.host();
        policies.iter().map(|p| p.allows_inline(kind, nonce, source, &mut **h)).collect()
    };
    let mut it = oks.into_iter();
    let directive = if kind == Kind::Attribute { "script-src-attr" } else { "script-src-elem" };
    crate::csp::check(cx, directive, "inline", |_| it.next().unwrap_or(true))
}
pub(crate) fn inline_handler_allowed(cx: &Cx, _rt: &mut Runtime, _el: Option<NodeId>, code: &str) -> Res<bool> {
    Ok(csp_inline(cx, Kind::Attribute, "", code))
}

/// Tipos MIME de JavaScript.
#[doc(hidden)] // interno de sillar-webapi
pub fn is_js_mime(t: &str) -> bool {
    const JS: &[&str] = &[
        "application/ecmascript",
        "application/javascript",
        "application/x-ecmascript",
        "application/x-javascript",
        "text/ecmascript",
        "text/javascript",
        "text/javascript1.0",
        "text/javascript1.1",
        "text/javascript1.2",
        "text/javascript1.3",
        "text/javascript1.4",
        "text/javascript1.5",
        "text/jscript",
        "text/livescript",
        "text/x-ecmascript",
        "text/x-javascript",
    ];
    JS.contains(&t)
}

impl crate::obj::ScriptFlags {
    /// `async` implicito retirado (el script pidio `async = false`).
    #[doc(hidden)] // interno de sillar-webapi
    pub fn non_blocking_cleared(&self) -> bool {
        self.non_blocking
    }
}

#[doc(hidden)] // interno de sillar-webapi
pub fn decode(bytes: &[u8], charset: Option<&str>, attr: Option<&str>) -> String {
    use sillar_html::encoding::{Decoder, Encoding, sniff_bom};
    let (enc, skip) = match sniff_bom(bytes) {
        Some((e, n)) => (e, n),
        None => {
            let e = charset.or(attr).and_then(|c| Encoding::for_label(c.trim().as_bytes())).unwrap_or(Encoding::Utf8);
            (e, 0)
        }
    };
    let mut d = Decoder::new(enc);
    let mut out = String::new();
    d.decode(&bytes[skip..], true, &mut out);
    out
}

/// Punto de control de microtareas entre dos scripts de una misma tarea.
#[doc(hidden)] // para sillar-webapi-fullscreen
pub fn checkpoint(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    match rt.run_microtasks() {
        Ok(()) => Ok(()),
        Err(e) => {
            let v = cx.jerr(e);
            if cx.is_term(v) { Err(v) } else { events::report_exception(cx, rt, v) }
        }
    }
}

/// Script bloqueante listo para ejecutarse.
#[doc(hidden)] // interno de sillar-webapi
pub fn blocking_ready(cx: &Cx) -> bool {
    cx.page.borrow().scripts.blocking.as_ref().is_some_and(|s| s.source.is_some() || s.failed)
}
#[doc(hidden)] // interno de sillar-webapi
pub fn has_blocking(cx: &Cx) -> bool {
    cx.page.borrow().scripts.blocking.is_some()
}

/// Si la CSP deja navegar a una URL `javascript:` (ver `Policy::allows_javascript_url`).
#[doc(hidden)] // para sillar-webapi-frames
pub fn javascript_url_allowed(cx: &Cx, url: &str) -> bool {
    let policies = cx.page.borrow().scripts.policies.clone();
    let oks: Vec<bool> = {
        let mut h = cx.host();
        policies.iter().map(|p| p.allows_javascript_url(url, &mut **h)).collect()
    };
    let mut it = oks.into_iter();
    crate::csp::check(cx, "script-src-elem", "inline", |_| it.next().unwrap_or(true))
}

// Lo demas esta en `sillar-webapi-scripts`; el nucleo y otras areas lo llaman por aqui.

pub(crate) fn on_connected(cx: &Cx, rt: &mut Runtime, n: NodeId) -> Res<()> {
    (crate::areas::areas().scripts.on_connected)(cx, rt, n)
}
#[doc(hidden)] // para sillar-webapi-dom
pub fn script_mixin(c: Cls) -> Cls {
    (crate::areas::areas().scripts.element_members)(c)
}
#[doc(hidden)] // para sillar-webapi-frames
pub fn pump_written(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    (crate::areas::areas().scripts.pump_written)(cx, rt)
}
#[doc(hidden)] // para sillar-webapi-frames
pub fn run_blocking(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    (crate::areas::areas().scripts.run_blocking)(cx, rt)
}
#[doc(hidden)] // para sillar-webapi-frames
pub fn try_finish_defer(cx: &Cx, rt: &mut Runtime) -> Res<()> {
    (crate::areas::areas().scripts.try_finish_defer)(cx, rt)
}
