//! Lo concedido de memoria de WebAssembly frente a lo que un proceso aislado tiene de verdad
//! comprometido: un renderer que dice que la devuelve sin soltarla no deja libre el total.
//!
//! El mismo binario hace de renderer: `memory_child_entry` no hace nada salvo en un proceso
//! lanzado por `sandbox::launch`.
// Mira el limite del job de Windows.
#![cfg(windows)]
#![forbid(unsafe_code)]

use sillar_host_base::wasm_memory::{Grant, Ledger};
use sillar_protocol::{ToBrowser, ToRenderer};
use sillar_sys::ipc::{Channel, IpcError, Limits};
use sillar_sys::sandbox::{self, SandboxConfig, SandboxedProcess};
use std::sync::Arc;
use std::time::Duration;

const MB: u64 = 1 << 20;
/// El limite del job sin nada concedido.
const BASE: u64 = 256 * MB;
/// Lo que el hijo compromete: mas que `BASE`.
const TAKEN: u64 = 600 * MB;

const COMMIT: u8 = 1;
const FREE: u8 = 2;

#[test]
fn memory_child_entry() {
    if !sandbox::is_sandboxed_child() {
        return;
    }
    let Ok(chan) = sandbox::child_channel(Limits::default()) else { std::process::exit(3) };
    let mut held: Vec<Vec<u8>> = Vec::new();
    // Orden y megas; contesta si lo consiguio.
    while let Ok(m) = chan.recv() {
        let (order, mb) = (m[0], u64::from(u16::from_le_bytes([m[1], m[2]])));
        let done = match order {
            COMMIT => {
                let mut block = Vec::new();
                let ok = block.try_reserve_exact((mb * MB) as usize).is_ok();
                held.push(block);
                ok
            }
            _ => {
                held.clear();
                true
            }
        };
        let _ = chan.send(&[u8::from(done)]);
    }
    std::process::exit(0);
}

fn launch() -> (Arc<SandboxedProcess>, Channel) {
    let cfg = SandboxConfig {
        args: ["memory_child_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        memory_limit: BASE as usize,
        ..SandboxConfig::default()
    };
    let (process, chan) = sandbox::launch(&cfg).expect("el sandbox debe poder aplicarse");
    (Arc::new(process), chan)
}

fn order(chan: &Channel, order: u8, bytes: u64) -> bool {
    let mb = u16::try_from(bytes / MB).unwrap().to_le_bytes();
    chan.send(&[order, mb[0], mb[1]]).unwrap();
    chan.recv().unwrap() == [1]
}

/// El mensaje del renderer con su total, como lo recibe el hilo que lee de el.
fn says(grant: &Grant, process: &Arc<SandboxedProcess>, id: u32, total: u64) -> Option<bool> {
    let read = Ok(ToBrowser::WasmMemory { id, total }.encode());
    let reply = grant.serve(&read, &Arc::downgrade(process), BASE as usize).expect("era de memoria")?;
    match ToRenderer::decode(&reply) {
        Ok(ToRenderer::WasmMemoryReply { id: got, granted }) if got == id => Some(granted),
        _ => panic!("otra respuesta"),
    }
}

/// Si otro proceso puede tomar ahora `total`; lo suelta enseguida.
fn another_gets(ledger: &Arc<Ledger>, total: u64) -> bool {
    Grant::new(ledger.clone()).set(total, |_| true)
}

#[test]
fn what_a_process_keeps_committed_stays_counted_when_it_says_it_gave_it_back() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    let ledger = Ledger::new(1024 * MB, 1024 * MB);
    let grant = Grant::new(ledger.clone());
    let (process, chan) = launch();

    assert_eq!(says(&grant, &process, 1, 1024 * MB), Some(true));
    assert!(order(&chan, COMMIT, TAKEN), "con lo concedido le cabe");
    // Dice que la devuelve y no suelta nada.
    assert_eq!(says(&grant, &process, 0, 0), None);
    let kept = grant.extra();
    assert!((TAKEN - BASE..TAKEN).contains(&kept), "sigue contado lo que pasa del limite de siempre: {} MiB", kept / MB);
    assert!(!another_gets(&ledger, 768 * MB), "el total no queda libre");
    // Y no puede comprometer mas que antes.
    assert!(!order(&chan, COMMIT, 128 * MB), "el limite del job es lo contado");

    // Volver a pedir lo que ya tiene contado, o menos, se concede y le deja el limite que pide.
    assert_eq!(says(&grant, &process, 2, 1024 * MB - 256 * MB), Some(true));
    assert!(order(&chan, COMMIT, 100 * MB), "el limite sube con lo concedido");

    // Suelta de verdad y lo dice: queda libre.
    assert!(order(&chan, FREE, 0));
    assert_eq!(says(&grant, &process, 0, 0), None);
    assert_eq!(grant.extra(), 0);
    assert!(another_gets(&ledger, 1024 * MB));

    // Canal roto con el proceso vivo y la memoria tomada: sigue contada.
    assert_eq!(says(&grant, &process, 3, 1024 * MB), Some(true));
    assert!(order(&chan, COMMIT, TAKEN));
    let broken: Result<Vec<u8>, IpcError> = Err(IpcError::Disconnected);
    assert!(grant.serve(&broken, &Arc::downgrade(&process), BASE as usize).is_none());
    assert!(!another_gets(&ledger, 768 * MB), "con el canal roto y el proceso vivo sigue contada");

    // Ya muerto, queda libre sin esperar a que nadie lo recoja.
    process.kill().unwrap();
    assert!(process.wait(Some(Duration::from_secs(120))).unwrap().is_some());
    assert!(grant.serve(&broken, &Arc::downgrade(&process), BASE as usize).is_none());
    assert_eq!(grant.extra(), 0);
    assert!(another_gets(&ledger, 1024 * MB));
}
