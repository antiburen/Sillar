//! Lo que el nucleo sabe de popover sin `rsm-webapi-dialogs`, que tiene el comportamiento.

use crate::cx::Cx;
use rsm_dom::NodeId;

#[doc(hidden)] // para rsm-webapi-fullscreen
pub fn is_open(cx: &Cx, n: NodeId) -> bool {
    cx.s.borrow().node_extra.get(&n).is_some_and(|x| x.popover_open)
}
