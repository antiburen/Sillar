//! Estado del bloqueo del puntero (Pointer Lock). El comportamiento esta en
//! `sillar-webapi-fullscreen`, al que el nucleo llama por `areas`.

use crate::cx::Cx;
use sillar_dom::NodeId;
use sillar_js::Rooted;

/// Ranura con el elemento que ha pedido la captura del puntero (`setPointerCapture`).
pub const CAPTURE_PENDING: &str = "pointerPending";

/// El documento tiene el puntero bloqueado.
pub fn locked(cx: &Cx) -> bool {
    cx.page.borrow().pointer_lock.target.is_some()
}

/// La peticion que espera al navegador.
pub struct Request {
    pub id: u32,
    /// El ultimo elemento pedido.
    pub target: NodeId,
    /// `unadjustedMovement`.
    pub raw: bool,
    pub promises: Vec<Rooted>,
}

/// Estado del bloqueo del puntero del documento.
#[derive(Default)]
pub struct PointerLockState {
    pub target: Option<NodeId>,
    pub pending: Option<Request>,
    /// `unadjustedMovement` del bloqueo que hay.
    pub raw: bool,
    /// Numero del ultimo `exitPointerLock` sin contestar, o cero.
    pub exit: u32,
    pub next: u32,
}

impl PointerLockState {
    pub fn number(&mut self) -> u32 {
        self.next = self.next.wrapping_add(1).max(1);
        self.next
    }
}
