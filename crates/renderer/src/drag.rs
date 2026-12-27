//! Arrastrar y soltar entre el motor y el protocolo: aqui solo se traduce. La sesion es del
//! navegador, que no se fia de este proceso.

use sillar_drag::{Allowed, Effect, Mods, Offer, Tell};
use sillar_protocol::drag::{DragAsk, DragItem, DragTell};

pub(crate) fn start(offer: Offer) -> DragAsk {
    let items = offer.items.into_iter().map(|(kind, data)| DragItem { kind, data }).collect();
    DragAsk::Start { items, allowed: offer.allowed.code(), movable: offer.movable }
}

/// Lo que dice el navegador para la pagina, y el numero con el que espera respuesta.
pub(crate) fn to_page(tell: DragTell) -> (Option<u32>, Tell) {
    let mods = |m: sillar_protocol::Modifiers| Mods { ctrl: m.ctrl, shift: m.shift, alt: m.alt };
    let offer = |items: Vec<DragItem>, allowed, movable| Offer {
        items: items.into_iter().map(|i| (i.kind, i.data)).collect(),
        allowed: Allowed::from_code(allowed),
        movable,
    };
    match tell {
        DragTell::Step { seq, x, y, mods: m, source, over, allowed, movable, items } => {
            (Some(seq), Tell::Step { x, y, mods: mods(m), source, over, offer: offer(items, allowed, movable) })
        }
        DragTell::Leave {} => (None, Tell::Leave),
        DragTell::Drop { seq, x, y, mods: m, allowed, movable, items } => {
            (Some(seq), Tell::Drop { x, y, mods: mods(m), offer: offer(items, allowed, movable) })
        }
        DragTell::End { x, y, mods: m, effect } => (None, Tell::End { x, y, mods: mods(m), effect: Effect::from_code(effect) }),
    }
}
