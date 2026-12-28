//! Lo que la pagina ve de otras ventanas: `parent`, `top`, `contentWindow`, `postMessage`,
//! `window.open`, `opener` y el documento inicial en blanco de los marcos. El nucleo lo llama por
//! sus enganches (`sillar_webapi_core::areas`) y el estado de cada ventana cuelga de `Cx::frames`.
//! El registro de las ventanas de un mismo runtime (a cual pertenece cada objeto) sigue en el
//! nucleo (`sillar_webapi_core::blank`), porque lo consulta cada metodo de la plataforma.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod blank;
pub mod carry;
pub mod focus;
pub mod frames;
pub mod identity;
pub mod javascript;
pub mod loads;
pub mod picture;
pub mod popup;
pub mod windows;
pub mod written;

use sillar_js::Rooted;
use sillar_webapi_core::cx::Cx;
use sillar_webapi_host::host::WindowRef;

/// Lo que esta area guarda de cada ventana.
#[derive(Default)]
struct State {
    /// Objetos ya creados para otras ventanas: siempre el mismo para la misma ventana.
    remotes: Vec<(WindowRef, Rooted)>,
    /// Las de las emergentes cerradas, por una referencia debil (ver `frames::release_closed`).
    released: Vec<(WindowRef, Rooted)>,
    /// `opener`, `closed` y las ventanas abiertas.
    windows: windows::WindowsState,
    /// La ventana flotante de documento.
    picture: picture::Picture,
    /// Las dos funciones de los intermediarios: crear un objeto y reconocerlo.
    maker: Option<(Rooted, Rooted)>,
    /// Las URL `javascript:` que esperan su tarea, por marco (ver `javascript`).
    javascript_due: std::collections::HashMap<sillar_dom::NodeId, javascript::Due>,
    /// Los marcos que dieron el `load` de su documento en blanco al insertarse y cuyo integrador
    /// aun no ha terminado de cargarlo (ver `written::blank_loaded`).
    early: std::collections::HashSet<sillar_dom::NodeId>,
}

fn with<R>(cx: &Cx, f: impl FnOnce(&mut State) -> R) -> R {
    let mut slot = cx.frames.borrow_mut();
    if slot.as_ref().is_none_or(|b| !b.is::<State>()) {
        *slot = Some(Box::new(State::default()));
    }
    let mut fallback = State::default();
    let s = slot.as_mut().and_then(|b| b.downcast_mut::<State>()).unwrap_or(&mut fallback);
    f(s)
}
