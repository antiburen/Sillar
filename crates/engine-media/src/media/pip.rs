//! La ventana flotante de un video: lo que piden los scripts y lo que hay que seguir mientras
//! dura (otra fuente, otro tamano, el final).

use super::{Medias, Order, playable};
use crate::host::PictureInPictureAsk as Ask;
use crate::w::PipNotice;
use sillar_dom::NodeId;

impl Medias {
    /// Un script pide la ventana para `n` (`on`) o la devuelve.
    pub fn pip_asked(&mut self, n: NodeId, on: bool) {
        let player = self.map.get(&n).and_then(|m| m.player);
        match (on, player, self.size(n)) {
            (true, Some(player), Some(size)) => self.orders.push(Order::Pip(player, Ask::Request, size)),
            (true, ..) => self.pip_notices.push((n, PipNotice::Refused)),
            (false, ..) => self.orders.push(Order::Pip(player.unwrap_or(0), Ask::Exit, (0, 0))),
        }
    }

    /// El video de `n` en la ventana: si cambio de fuente o de tamano, se cuenta; sin nada que
    /// ensenar, o con `disablePictureInPicture` (`disabled`) puesto ahora, sale de ella.
    pub fn pip_follow(&mut self, n: NodeId, disabled: bool) {
        let size = self.size(n);
        let Some(m) = self.map.get_mut(&n) else { return };
        let Some(told) = m.pip else { return };
        if disabled || !playable(&m.el) {
            m.pip = None;
            self.orders.push(Order::Pip(told.0, Ask::Exit, (0, 0)));
            self.pip_notices.push((n, PipNotice::Left));
        } else if let (Some(player), Some(size)) = (m.player, size)
            && told != (player, size)
        {
            m.pip = Some((player, size));
            self.orders.push(Order::Pip(player, Ask::Update, size));
        }
    }
}
