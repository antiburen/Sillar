//! Lo de los service workers que el nucleo necesita: serializar los mensajes con sus puertos y el aviso
//! de errores sin capturar. El arranque de sus hilos esta en `sillar-webapi-scripts`.

use super::*;

/// Los bytes de un mensaje de service worker y los puertos que lleva, que dejan de estar aqui.
#[doc(hidden)] // interno de sillar-webapi
pub fn sw_export(cx: &Cx, mut items: Vec<Item>, max: usize) -> Result<(Vec<u8>, Vec<(u64, u64)>), &'static str> {
    let Some(c) = child(cx) else { return export(cx, 0, items, max) };
    crate::message::materialize(cx, &mut items)?;
    let (data, ports) = crate::message::encode(&items, max)?;
    if !ports.is_empty() {
        // La ventana lleva la cuenta; va delante del mensaje.
        c.send(Up::Exported(ports.clone()));
    }
    Ok((data, ports))
}

/// En un hilo: los puertos `ids` vienen dentro de un mensaje que aun no se leyo.
#[doc(hidden)] // interno de sillar-webapi
pub fn expect_ports(cx: &Cx, ids: &[u64]) {
    for &id in ids {
        cx.wk.transit.borrow_mut().entry(id).or_default();
    }
}

/// Excepcion sin capturar mientras el hilo de un service worker ejecuta su script principal: la
/// version no se instala.
pub(crate) fn note_uncaught(cx: &Cx) {
    if let Some(c) = child(cx).filter(|c| c.service && !c.started.get()) {
        c.failed.set(true);
    }
}
