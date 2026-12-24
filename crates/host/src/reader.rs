//! Lo que hace el hilo que lee de un renderer con cada cosa que llega: una peticion de memoria de
//! WebAssembly se contesta ahi mismo, sin esperar a nadie; lo demas va a la bandeja del hilo principal,
//! con tope de mensajes sin atender.

use crate::host::{HostConfig, HostMsg, MessageQuota};
use crate::inbox::Inbox;
use crate::wasm_memory;
use rsm_protocol::ToBrowser;
use rsm_sys::ipc::IpcError;
use rsm_sys::sandbox::SandboxedProcess;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

/// Cupo de peticiones de memoria de un renderer, que se atienden sin pasar por la bandeja. Uno legitimo
/// pide una vez por escalon de 256 MiB (crecer de 64 en 64 KiB hasta 4 GiB y soltarlo todo son unas 30) y
/// tras un «no» deja de preguntar; cada peticion le cuesta al navegador cambiar el limite del proceso.
const MEMORY_BURST: u32 = 64;
const MEMORY_PER_SECOND: u32 = 8;

/// Los mensajes de un renderer que el hilo principal tiene por atender.
#[derive(Default)]
pub(crate) struct Counters {
    pub(crate) pending: AtomicUsize,
    pub(crate) flooded: AtomicBool,
}

/// Lo que el hilo lector saca del canal cada vez.
type Read = Result<Vec<u8>, IpcError>;

/// El lector del renderer `host`, y la memoria que se le va concediendo.
pub(crate) fn renderer(
    host: u32,
    counters: &Arc<Counters>,
    inbox: &Arc<Inbox<HostMsg>>,
    cfg: &HostConfig,
    ledger: &Arc<wasm_memory::Ledger>,
    process: &Arc<SandboxedProcess>,
) -> (Arc<wasm_memory::Grant>, impl FnMut(Read) -> Option<Vec<u8>> + Send + use<>) {
    let (counters, inbox, child) = (counters.clone(), inbox.clone(), Arc::downgrade(process));
    let (max_pending, base) = (cfg.max_pending, cfg.memory_limit);
    let grant = Arc::new(wasm_memory::Grant::new(ledger.clone()));
    let granted = grant.clone();
    let mut quota = MessageQuota::new(Instant::now(), MEMORY_BURST);
    let read = move |r: Read| {
        if counters.flooded.load(Ordering::Relaxed) {
            return None;
        }
        let flood = |why: &str| {
            counters.flooded.store(true, Ordering::Release);
            inbox.push(HostMsg::Renderer { host, msg: Err(why.into()), at: Instant::now() });
        };
        if r.as_ref().is_ok_and(|m| ToBrowser::is_wasm_memory(m)) && !quota.take(Instant::now(), MEMORY_BURST, MEMORY_PER_SECOND) {
            flood("inundacion de peticiones de memoria");
            return None;
        }
        if let Some(reply) = granted.serve(&r, &child, base) {
            return reply;
        }
        if counters.pending.fetch_add(1, Ordering::AcqRel) >= max_pending {
            flood("inundacion de mensajes");
            return None;
        }
        inbox.push(HostMsg::Renderer { host, msg: r.map_err(|e| e.to_string()), at: Instant::now() });
        None
    };
    (grant, read)
}
