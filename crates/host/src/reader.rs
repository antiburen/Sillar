//! Lo que hace el hilo que lee de un renderer con cada cosa que llega: una peticion de memoria de
//! WebAssembly o de las reglas de una zona horaria se contesta ahi mismo, sin esperar a nadie; lo
//! demas va a la bandeja del hilo principal, con tope de mensajes sin atender.

use crate::host::{HostConfig, HostMsg, MessageQuota};
use crate::inbox::Inbox;
use crate::wasm_memory;
use crate::zone_rules;
use sillar_protocol::{ToBrowser, WASM_MEMORY_BURST, WASM_MEMORY_PER_SECOND};
use sillar_sys::ipc::IpcError;
use sillar_sys::sandbox::SandboxedProcess;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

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
    let mut quota = MessageQuota::new(Instant::now(), WASM_MEMORY_BURST);
    let mut zones = zone_rules::Requests::default();
    let read = move |r: Read| {
        if counters.flooded.load(Ordering::Relaxed) {
            return None;
        }
        let flood = |why: &str| {
            counters.flooded.store(true, Ordering::Release);
            inbox.push(HostMsg::Renderer { host, msg: Err(why.into()), at: Instant::now() });
        };
        if r.as_ref().is_ok_and(|m| ToBrowser::is_wasm_memory(m)) && !quota.take(Instant::now(), WASM_MEMORY_BURST, WASM_MEMORY_PER_SECOND) {
            flood("inundacion de peticiones de memoria");
            return None;
        }
        if let Some(reply) = granted.serve(&r, &child, base) {
            return reply;
        }
        match zones.serve(&r) {
            Some(Ok(reply)) => return Some(reply),
            Some(Err(why)) => {
                flood(why);
                return None;
            }
            None => {}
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
