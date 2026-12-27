//! `VideoDecoder` en un worker dedicado: sus peticiones pasan por la ventana, que las manda al
//! integrador (`Host::codec_send`) con un numero suyo y le devuelve lo que llegue. Los mensajes
//! comparten la cola (y la espera) de los demas del worker: una ventana que no los atiende frena
//! al worker.

use super::*;
use sillar_webapi_host::codecs::{CodecEvent, CodecOp};

/// Desde aqui van los numeros de los decodificadores de workers; los de la ventana cuentan desde 1.
const FIRST: u32 = 1 << 31;

/// Los decodificadores de los workers de una ventana: (numero de la ventana, worker, numero del
/// worker).
#[derive(Default)]
pub(super) struct Relayed {
    next: u32,
    open: Vec<(u32, u32, u32)>,
}

impl Relayed {
    /// El numero de la ventana para `op` del decodificador `local` de `worker`: lo da de alta al
    /// abrirlo y de baja al cerrarlo. `None`: no esta abierto.
    fn number(&mut self, worker: u32, local: u32, op: &CodecOp) -> Option<u32> {
        match self.open.iter().position(|d| (d.1, d.2) == (worker, local)) {
            Some(at) if *op == CodecOp::Close => Some(self.open.remove(at).0),
            Some(at) => Some(self.open[at].0),
            None if matches!(op, CodecOp::Open { .. }) => {
                self.next = self.next.wrapping_add(1);
                let number = FIRST | self.next;
                self.open.push((number, worker, local));
                Some(number)
            }
            None => None,
        }
    }
}

/// Desde un worker, manda `op` de su decodificador `id` a la ventana. Fuera de un worker devuelve
/// `op`.
#[doc(hidden)] // interno de sillar-webapi
pub fn codec_up(cx: &Cx, id: u32, op: CodecOp) -> Option<CodecOp> {
    let Some(c) = child(cx) else { return Some(op) };
    let size = match &op {
        CodecOp::Chunk { data, .. } => data.len(),
        CodecOp::Open { config, .. } => config.len(),
        _ => 0,
    }
    .min(MAX_QUEUED_BYTES);
    // Solo falla si el worker se esta cerrando, y entonces la ventana suelta lo suyo.
    if wait_room(cx, &c, size).is_ok() {
        c.shared.up_bytes.fetch_add(size, Ordering::SeqCst);
        c.shared.up_count.fetch_add(1, Ordering::SeqCst);
        c.send(Up::Codec(id, Box::new(op), size));
    }
    None
}

/// En la ventana: lo que pide el worker `worker` de su decodificador `local`.
#[doc(hidden)] // interno de sillar-webapi
pub fn from_worker(cx: &Cx, worker: u32, local: u32, op: CodecOp, size: usize) {
    let number = {
        let mut slot = cx.wk.parent.borrow_mut();
        let Some(p) = slot.as_mut() else { return };
        let Some(h) = p.workers.get(&worker) else { return };
        h.shared.up_bytes.fetch_sub(size, Ordering::SeqCst);
        h.shared.up_count.fetch_sub(1, Ordering::SeqCst);
        // De uno que se cierra no se manda nada mas; lo abierto se suelta al salir su hilo.
        if h.shared.closing.load(Ordering::SeqCst) {
            return;
        }
        p.codecs.number(worker, local, &op)
    };
    if let Some(number) = number {
        cx.host().codec_send(number, op);
    }
}

/// En la ventana: lo que llega del integrador para el decodificador `number`. Devuelve `event` si
/// no es de un worker.
#[doc(hidden)] // interno de sillar-webapi
pub fn codec_to_worker(cx: &Cx, number: u32, event: CodecEvent) -> Option<CodecEvent> {
    if number < FIRST {
        return Some(event);
    }
    let slot = cx.wk.parent.borrow();
    let p = slot.as_ref()?;
    let &(_, worker, local) = p.codecs.open.iter().find(|d| d.0 == number)?;
    if let Some(h) = p.workers.get(&worker) {
        let _ = h.down.send(Down::Codec(local, event));
    }
    None
}

/// El hilo de `worker` ha salido: cierra lo que dejara abierto.
#[doc(hidden)] // interno de sillar-webapi
pub fn gone(cx: &Cx, worker: u32) {
    let mut left = Vec::new();
    if let Some(p) = cx.wk.parent.borrow_mut().as_mut() {
        p.codecs.open.retain(|d| {
            let keep = d.1 != worker;
            if !keep {
                left.push(d.0);
            }
            keep
        });
    }
    for number in left {
        cx.host().codec_send(number, CodecOp::Close);
    }
}
