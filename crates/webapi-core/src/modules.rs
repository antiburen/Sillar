//! Estado de los modulos ES de un realm y lo que otras areas preguntan de el; la carga esta en
//! `sillar-webapi-scripts`.

use crate::cx::{Cx, Res};
use crate::host::RequestId;
use sillar_js::{ModuleId, Rooted, Runtime};
use sillar_url::Url;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Opciones de descarga que los modulos importados heredan de quien los importa.
#[derive(Clone, Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Options {
    pub nonce: String,
    /// `crossorigin=use-credentials`.
    pub include: bool,
    pub referrer_policy: String,
    pub parser_inserted: bool,
    /// Grafo de un worker de modulo (el principal y sus `import` estaticos): se piden como `worker`
    /// y los rige `worker-src`. Solo la raiz va en modo `same-origin`.
    pub worker: bool,
    /// `credentials: 'omit'` (`addModule`).
    pub omit: bool,
    /// Grafo de un `audioWorklet.addModule`: se pide como `audioworklet`.
    pub audio_worklet: bool,
}

/// Por que no se puede ejecutar un modulo.
#[derive(Clone)]
#[doc(hidden)] // interno de sillar-webapi
pub enum Fail {
    /// No se pudo obtener.
    Fetch(String),
    /// Excepcion (sintaxis, especificador sin resolver).
    Error(Rc<Rooted>),
}

#[doc(hidden)] // interno de sillar-webapi
pub enum Load {
    Loading,
    Ready(ModuleId),
    Failed(Fail),
}

#[doc(hidden)] // interno de sillar-webapi
pub struct Entry {
    pub load: Load,
    pub deps: Vec<usize>,
    /// Las dependencias ya estan conectadas en el motor.
    pub connected: bool,
    /// Grafos que esperan a este modulo.
    pub waiters: Vec<u32>,
    /// `<link rel=modulepreload>` por avisar.
    pub links: Vec<Rooted>,
    pub depth: u32,
    pub json: bool,
    pub options: Rc<Options>,
}

/// Quien espera un grafo.
#[doc(hidden)] // interno de sillar-webapi
pub enum Waiting {
    /// Un script de las listas de `scripts`, que lo reconoce por el numero de grafo.
    Script,
    Import(Rooted),
    /// El script principal de un worker de modulo.
    Worker,
    /// Un `addModule` de un worklet, con su numero.
    Worklet(u32),
}

#[doc(hidden)] // interno de sillar-webapi
pub struct Graph {
    pub root: usize,
    pub seen: HashSet<usize>,
    /// Modulos que faltan por llegar.
    pub pending: usize,
    pub fail: Option<Fail>,
    pub waiting: Waiting,
}

#[doc(hidden)] // interno de sillar-webapi
pub struct Transfer {
    pub entry: usize,
    pub bytes: Vec<u8>,
    pub status: u16,
    pub mime: String,
    pub url: String,
    pub too_big: bool,
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct State {
    /// (URL, es JSON) -> posicion en `entries`.
    pub map: HashMap<(String, bool), usize>,
    pub entries: Vec<Entry>,
    pub transfers: HashMap<RequestId, Transfer>,
    pub graphs: HashMap<u32, Graph>,
    pub next_graph: u32,
    /// URL base y opciones de cada modulo compilado.
    pub info: HashMap<ModuleId, (Url, Rc<Options>)>,
    /// Opciones de los scripts clasicos, por nombre, para sus `import()`.
    pub classic: HashMap<String, Rc<Options>>,
    /// Importaciones dinamicas listas para terminar.
    pub imports: Vec<(Rooted, Result<ModuleId, Fail>)>,
    /// Los `addModule` de un worklet cuyo grafo esta completo.
    pub worklet: Vec<(u32, Result<ModuleId, Fail>)>,
    pub import_map: ImportMap,
    /// Especificadores ya resueltos: un mapa posterior no los cambia.
    pub resolved: HashSet<String>,
    /// Bytes de fuentes recibidos.
    pub bytes: usize,
    /// Grafo del script principal de un worker de modulo, ya completo.
    pub worker_main: Option<Result<ModuleId, Fail>>,
}

// ---- mapas de importacion ----

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct Table {
    exact: HashMap<String, Option<String>>,
    /// Claves acabadas en `/`, de la mas larga a la mas corta.
    prefixes: Vec<String>,
}

impl Table {
    #[doc(hidden)] // interno de sillar-webapi
    pub fn add(&mut self, key: String, address: Option<String>) -> bool {
        if self.exact.contains_key(&key) {
            return false;
        }
        if key.ends_with('/') {
            let at = self.prefixes.partition_point(|p| p.len() >= key.len());
            self.prefixes.insert(at, key.clone());
        }
        self.exact.insert(key, address);
        true
    }
    /// `Err` si el mapa bloquea el especificador; `None` si no dice nada.
    #[doc(hidden)] // interno de sillar-webapi
    pub fn find(&self, spec: &str, as_url: Option<&Url>) -> Option<Result<Url, String>> {
        let blocked = || Err(format!("The specifier '{spec}' is blocked by the import map"));
        if let Some(a) = self.exact.get(spec) {
            return Some(a.as_ref().and_then(|a| Url::parse(a).ok()).map_or_else(blocked, Ok));
        }
        if as_url.is_some_and(|u| !matches!(u.scheme(), "http" | "https" | "file" | "ws" | "wss" | "ftp")) {
            return None;
        }
        let key = self.prefixes.iter().find(|p| spec.starts_with(p.as_str()))?;
        let target = self.exact.get(key).cloned().flatten();
        let url = target.and_then(|t| {
            let base = Url::parse(&t).ok()?;
            // No se puede salir del prefijo con `..`.
            Url::parse_with_base(&spec[key.len()..], Some(&base)).ok().filter(|u| u.as_str().starts_with(&t))
        });
        Some(url.map_or_else(blocked, Ok))
    }
}

#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct ImportMap {
    pub imports: Table,
    /// Prefijo de ambito y su tabla, del mas largo al mas corto.
    pub scopes: Vec<(String, Table)>,
    pub integrity: HashMap<String, String>,
}

/// La URL de un `addModule`, resuelta contra la base del documento.
#[doc(hidden)] // para sillar-webapi-audio
pub fn worklet_url(cx: &Cx, input: &str) -> Option<String> {
    crate::page::base_url(cx).join(input).ok().map(Url::into_string)
}

/// Lo que hay en una URL `blob:` o `data:` de un `addModule`, que solo la pagina puede leer:
/// `Some(None)` si no lo tiene, `None` si la URL va por la red.
#[doc(hidden)] // para sillar-webapi-audio
pub fn worklet_local(cx: &Cx, rt: &mut Runtime, url: &str) -> Res<Option<Option<Vec<u8>>>> {
    Ok(match Url::parse(url) {
        Ok(u) if matches!(u.scheme(), "blob" | "data") => Some(crate::net::local_response(cx, rt, &u)?.map(|(bytes, _)| bytes)),
        _ => None,
    })
}

/// Como acabo un `addModule`: bien, o con el nombre y el mensaje del error con que se rechaza.
#[doc(hidden)] // para sillar-webapi-audio
pub type WorkletLoad = (u32, Option<(String, String)>);

/// Hay `addModule` cuyo grafo esta completo.
#[doc(hidden)] // para sillar-webapi
pub fn has_worklet_modules(cx: &Cx) -> bool {
    !cx.page.borrow().scripts.modules.worklet.is_empty()
}

/// Si `id` es la descarga de un modulo: si es JSON.
#[doc(hidden)] // interno de sillar-webapi
pub fn transfer_is_json(cx: &Cx, id: RequestId) -> Option<bool> {
    let p = cx.page.borrow();
    let t = p.scripts.modules.transfers.get(&id)?;
    p.scripts.modules.entries.get(t.entry).map(|e| e.json)
}

// La carga esta en `sillar-webapi-scripts`; otras areas la llaman por aqui.

#[doc(hidden)] // para sillar-webapi-frames
pub fn install(cx: &Cx, rt: &mut Runtime) {
    (crate::areas::areas().scripts.modules_install)(cx, rt)
}
#[doc(hidden)] // para sillar-webapi-audio
pub fn start_worklet_module(cx: &Cx, rt: &mut Runtime, url: &str, credentials: &str, local: Option<Option<&[u8]>>, n: u32) {
    (crate::areas::areas().scripts.start_worklet_module)(cx, rt, url, credentials, local, n)
}
#[doc(hidden)] // para sillar-webapi-audio
pub fn run_worklet_modules(cx: &Cx, rt: &mut Runtime) -> Res<Vec<WorkletLoad>> {
    (crate::areas::areas().scripts.run_worklet_modules)(cx, rt)
}
