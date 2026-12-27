//! Lo del nucleo sobre los marcos: lo que el integrador dice de la ventana cuando es un marco, y
//! que elementos del documento alojan uno. Los objetos de otras ventanas (`parent`, `top`,
//! `contentWindow`, `postMessage`, `window.open`) estan en `sillar-webapi-frames`, a la que el
//! nucleo llama por sus enganches (ver `areas`).

use crate::cx::{Cx, Res};
use crate::host::FrameTree;
use sillar_dom::NodeId;
use sillar_js::{Runtime, Value};

/// Lo que el integrador dice de la ventana cuando es un marco.
#[derive(Default)]
#[doc(hidden)] // interno de sillar-webapi
pub struct FrameState {
    /// 0 en la ventana de nivel superior.
    pub depth: u8,
    /// Origenes serializados de quienes contienen al documento (`location.ancestorOrigins`).
    pub ancestor_origins: Vec<String>,
    /// Origen que fijo el navegador, si no es el de la URL (`about:srcdoc`, aislados).
    pub origin: Option<sillar_url::Origin>,
    /// URL base de un documento `about:`: la de quien lo contiene.
    pub base: Option<sillar_url::Url>,
    pub link: Option<sillar_webapi_host::host::FrameLink>,
    /// Los marcos de las ventanas ajenas, cuando el navegador ya los ha dicho.
    pub tree: Option<FrameTree>,
    /// Elementos de marco cuyo documento ya termino de cargar alguna vez: antes, uno con un
    /// `src` del mismo origen muestra su documento inicial.
    pub loaded: std::collections::HashSet<NodeId>,
    /// Elementos de marco desde los que ya escribio un documento de fuera: se ve ese y no el
    /// inicial, haya terminado de cargar o no.
    pub replaced: std::collections::HashSet<NodeId>,
    /// Marcos en blanco cuyo documento pidio ir a una direccion de fuera: al volver a cargar, si
    /// lo que hay no es del agente, el inicial ya no esta.
    pub away: std::collections::HashSet<NodeId>,
    /// Este es el documento inicial de un marco que aun carga su `src`: un `postMessage` que
    /// le llegue va por el navegador al marco de esa clave.
    pub forward: Option<u32>,
}

/// Clave con la que el integrador conoce al marco de un elemento.
pub fn frame_key(n: NodeId) -> u32 {
    n.index() as u32
}

/// El elemento aloja un marco: `<iframe>` o `<frame>` (los dos por el mismo camino).
#[doc(hidden)] // interno de sillar-webapi
pub fn hosts_frame(e: &sillar_dom::Element) -> bool {
    e.is_html("iframe") || e.is_html("frame")
}

/// Ventana del marco `i` del documento, en orden.
pub(crate) fn nth_frame(cx: &Cx, rt: &mut Runtime, i: u32) -> Res<Option<Value>> {
    let n = {
        let d = cx.doc();
        d.descendants(d.root()).filter(|n| d.element(*n).is_some_and(hosts_frame)).take(crate::limits::MAX_FRAMES).nth(i as usize)
    };
    match n {
        // Uno sin ventana no da propiedad.
        Some(n) => (crate::areas::areas().content_window)(cx, rt, n).map(|w| (w != Value::NULL).then_some(w)),
        None => Ok(None),
    }
}

/// `window.length`: marcos del documento.
#[doc(hidden)] // interno de sillar-webapi
pub fn frame_count(cx: &Cx) -> u32 {
    let d = cx.doc();
    d.descendants(d.root()).filter(|n| d.element(*n).is_some_and(hosts_frame)).take(crate::limits::MAX_FRAMES).count() as u32
}
