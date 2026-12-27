//! Lo que el nucleo sabe de popover sin `sillar-webapi-dialogs`, que tiene el comportamiento.

use crate::cx::Cx;
use sillar_dom::NodeId;

#[doc(hidden)] // para sillar-webapi-fullscreen
pub fn is_open(cx: &Cx, n: NodeId) -> bool {
    cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.popover_open)
}
