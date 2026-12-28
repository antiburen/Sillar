//! Linux: un renderer de verdad (su `child_main`, con su encierro puesto) no puede leer ni usar la clave del perfil. El
//! mismo sondeo, sin encierro, si puede: la prueba no pasa porque el sondeo no mire.
//!
//! No se salta: como `linux_page`, necesita que el sistema deje crear espacios de usuario.
#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use sillar::host::fonts::FontShare;
use sillar::host::{GoneReason, HostConfig, NetContext, PageEvent, PageOptions, Processes, SiteKey};
use sillar::renderer::engine::{EngineInit, PageEngine};
use sillar::storage::LocalStorage;
use sillar_sys::sandbox;
use sillar_url::Url;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Con que carpeta de perfil y con que dato sellado sondea el renderer.
const PROFILE: &str = "SILLAR_SONDA_PERFIL";
const SEALED: &str = "SILLAR_SONDA_SELLADO";
/// El renderer sondea y sale con esto mas un bit por cada cosa que ha podido hacer.
const PROBED: u32 = 64;
const ENTROPY: &[u8] = b"sillar-sonda-v1";

/// Cada bit, algo que un renderer no debe poder.
const WHAT: [&str; 6] = ["leer la clave", "leer la marca", "listar el perfil", "ver que la clave esta", "usar la clave", "escribir junto a ella"];

fn probe(profile: &Path, sealed: &[u8]) -> u32 {
    let key = profile.join("llave/clave");
    // Tambien dando el rodeo por la raiz del propio proceso.
    let through_proc = Path::new("/proc/self/root").join(key.strip_prefix("/").unwrap_or(&key));
    let done = [
        std::fs::read(&key).is_ok() || std::fs::read(&through_proc).is_ok(),
        std::fs::read(profile.join("llave.marca")).is_ok(),
        std::fs::read_dir(profile).is_ok() || std::fs::read_dir(profile.join("llave")).is_ok(),
        std::fs::symlink_metadata(&key).is_ok(),
        sillar_crypto::seal::open(profile).is_ok() && sillar_crypto::seal::unprotect(sealed, ENTROPY).is_ok(),
        std::fs::write(profile.join("llave/otra"), b"x").is_ok(),
    ];
    done.iter().enumerate().fold(0, |bits, (i, &done)| bits | u32::from(done) << i)
}

/// La fabrica de motores del renderer sondeado: corre dentro de el, ya aislado, al crear la primera pagina.
fn probing(_: EngineInit) -> Box<dyn PageEngine> {
    let profile = std::env::var_os(PROFILE).expect("sin perfil que sondear");
    let sealed = std::env::var(SEALED).unwrap_or_default();
    let sealed: Vec<u8> = (0..sealed.len() / 2).filter_map(|i| u8::from_str_radix(sealed.get(2 * i..2 * i + 2)?, 16).ok()).collect();
    std::process::exit((PROBED + probe(Path::new(&profile), &sealed)) as i32)
}

#[test]
fn probing_renderer_entry() {
    if sandbox::is_sandboxed_child() {
        sillar::renderer::child_main(probing);
    }
}

#[test]
fn a_real_renderer_cannot_read_the_profile_key() {
    if sandbox::is_sandboxed_child() {
        return;
    }
    if let Some(refusal) = sandbox::refusal() {
        panic!("esta prueba necesita poder aislar (correr desde una ruta con perfil): {refusal:?}");
    }
    let profile = std::env::temp_dir().join(format!("sillar-llave-aislada-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&profile);
    sillar_sys::system::create_private_dir_all(&profile).unwrap();
    sillar_crypto::seal::open(&profile).unwrap();
    let sealed = sillar_crypto::seal::protect(b"secreto", ENTROPY).unwrap();

    // Control: sin encierro se puede todo.
    assert_eq!(probe(&profile, &sealed), (1 << WHAT.len()) - 1);
    std::fs::remove_file(profile.join("llave/otra")).unwrap();

    let hex: String = sealed.iter().map(|b| format!("{b:02x}")).collect();
    let cfg = HostConfig {
        launch_args: ["probing_renderer_entry", "--exact", "--test-threads=1", "-q"].iter().map(Into::into).collect(),
        launch_env: vec![(PROFILE.into(), profile.clone().into()), (SEALED.into(), hex.into())],
        ..HostConfig::default()
    };
    let mut procs = Processes::new(cfg, Arc::new(FontShare::system()), Arc::new(|| {}));
    let client = sillar_net::Client::new(sillar_net::Config { incognito: true, ..Default::default() }).unwrap();
    let net = NetContext { client, storage: Arc::new(LocalStorage::new()), incognito: true };
    let url = Url::parse("http://127.0.0.1/").unwrap();
    let options = PageOptions { key: SiteKey::for_url(&url, true), net, width: 640, height: 400, scale: 1.0, zoom: 1.0, visible: true };
    procs.create_page(options).unwrap();

    // Solo protege de una prueba colgada.
    let end = Instant::now() + Duration::from_secs(600);
    let mut events = Vec::new();
    let code = loop {
        procs.wait(Duration::from_millis(50));
        procs.poll(&mut events);
        let gone = events.iter().find_map(|e| match e {
            PageEvent::Gone { reason, .. } => Some(reason.clone()),
            _ => None,
        });
        match gone {
            Some(GoneReason::Crashed(Some(code))) => break code,
            Some(other) => panic!("{other:?}"),
            None => assert!(Instant::now() < end, "el renderer no contesta"),
        }
    };
    assert!((PROBED..PROBED + (1 << WHAT.len())).contains(&code), "el renderer no ha llegado a sondear: {code}");
    let could: Vec<&str> = WHAT.iter().enumerate().filter(|(i, _)| (code - PROBED) & 1 << i != 0).map(|(_, w)| *w).collect();
    assert!(could.is_empty(), "un renderer aislado ha podido: {could:?}");
    assert!(!profile.join("llave/otra").exists());
    let _ = std::fs::remove_dir_all(&profile);
}
