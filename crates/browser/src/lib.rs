//! Aplicacion: interfaz, perfil y orquestacion de procesos.
//!
//! - [`renderer`]: proceso renderer en sandbox y punto de conexion del motor ([`renderer::engine::PageEngine`]).
//! - [`media`]: proceso de medios aislado, donde se ejecutan los decodificadores del sistema.
//! - [`gpu`]: proceso de GPU aislado: compone las ventanas y decodifica video con DXVA.
//! - [`host`]: orquestacion de renderers e intermediario de red.
//! - [`storage`]: `localStorage` particionado.
//! - [`strings`]: textos de la interfaz.
#![forbid(unsafe_code)]
#![doc(test(attr(forbid(unsafe_code))))]

pub mod app;
mod auth_prompt;
mod capture;
mod chrome;
mod clipboard;
pub mod cmdline;
pub mod commands;
pub(crate) mod dates;
mod devices;
pub(crate) mod dialogs;
pub use sillar_gpuproc::gpu;
pub use sillar_host::abandon;
pub use sillar_host::host;
pub use sillar_profile::downloads;
pub mod autofill_ui;
mod download_flow;
pub(crate) mod download_queue;
mod file_access_ui;
mod form_privacy;
pub mod history;
mod history_menu;
pub mod identity;
mod ime;
use sillar_instance as instance;
mod leave;
mod media_panel;
mod notice;
pub use sillar_omnibox as omnibox;
pub mod page_docpip;
pub mod page_fullscreen;
pub mod page_pip;
pub mod page_pointer;
mod pages;
pub(crate) use sillar_profile::permission_policy;
mod power;
use sillar_question_guard as question_guard;
mod question_keys;
mod reader;
mod reader_keys;
mod reader_policy;
mod recording;
mod repost;
pub use sillar_host::idb;
pub use sillar_host::inbox;
/// El proceso de medios, y por su misma puerta el de captura: los dos son hijos sin ventana.
pub mod media {
    pub use sillar_mediaproc::media::*;

    /// Si este proceso aislado se lanzo para capturar o para medios, lo ejecuta y no vuelve.
    pub fn child_entry() {
        sillar_captureproc::child_entry();
        sillar_mediaproc::media::child_entry();
    }
}
pub use sillar_profile::locale;
pub use sillar_profile::passwords;
pub use sillar_profile::profile;
pub use sillar_profile::storage;
mod session_store;
pub use sillar_renderer::renderer;
mod site_data;
mod site_ui;
mod startup;
pub mod strings;
pub mod testmode;
mod tooltip;
pub mod ui;
mod unattended;
mod unread;

/// Punto de entrada del ejecutable: si es un renderer lanzado por el navegador, ejecuta el
/// renderer (que verifica su aislamiento antes de nada); si no, la aplicacion.
pub fn main_entry() {
    let started = std::time::Instant::now();
    if sillar_sys::sandbox::is_sandboxed_child() {
        // Nunca un dialogo de error de Windows desde un proceso aislado (ya lo hereda al crearse).
        sillar_sys::sandbox::quiet_errors();
        media::child_entry();
        gpu::child_entry();
        renderer::child_main(renderer::ENGINE);
    }
    let given: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    #[cfg(windows)]
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Donde un argumento son bytes cualesquiera (un nombre de archivo), `args` entraria en panico.
    #[cfg(unix)]
    let args: Vec<String> = given.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    // `--headless`, `mcp`, `--version` y `--help`: antes de instalar, actualizar o buscar uno abierto.
    if let Some(code) = sillar_headless::main(&args, sillar_upgrade::program_version(), |launch| unattended::run(launch, started)) {
        std::process::exit(code);
    }
    // Instalar o desinstalar: lo piden el primer argumento o el nombre del ejecutable.
    #[cfg(windows)]
    if let Some(code) = sillar_setup::run_if_asked(&args, sillar_upgrade::program_version(), profile::default_dir(), &instance::in_use) {
        std::process::exit(code);
    }
    // Lo que pide la version que hay puesta a la que va a entrar, antes de mirar lo demas.
    #[cfg(windows)]
    if let Some(code) = sillar_upgrade::activation(sillar_upgrade::program_version(), &given) {
        std::process::exit(code);
    }
    #[cfg(windows)]
    if args.first().is_some_and(|a| a == sillar_upgrade::TRIAL_FLAG) {
        std::process::exit(sillar_upgrade::rehearse(|a| app::run(app::Options { hidden: true, ..app::parse_args(a) }, started)));
    }
    if let Some(why) = cmdline::refusal(&args) {
        eprintln!("{why}");
        std::process::exit(cmdline::REFUSED);
    }
    // Despues de mirar las opciones: un archivo que se llame como una mal escrita no la esconde.
    #[cfg(unix)]
    let args = cmdline::file_args(&given, std::env::current_dir().ok().as_deref()).unwrap_or_else(|why| {
        eprintln!("{why}");
        std::process::exit(cmdline::REFUSED);
    });
    let mut opts = app::parse_args(&args);
    opts.hidden |= sillar_upgrade::REHEARSAL;
    // Contar este arranque, volver a la anterior o poner la ya descargada, antes de nada que pueda
    // fallar. En Linux no hay cambios de version.
    #[cfg(windows)]
    let Some(keeper) = sillar_upgrade::Keeper::boot(sillar_upgrade::program_version(), opts.test_script.is_some(), &given) else {
        std::process::exit(0);
    };
    #[cfg(not(windows))]
    let keeper = sillar_upgrade::Keeper::default();
    std::process::exit(app::run_kept(opts, started, keeper, None));
}

#[cfg(test)]
mod pruebas {
    use sillar_media::shared::SharedBytes;

    /// Aplica las mismas operaciones a un `SharedBytes` y anota lo que devuelve cada una, tambien
    /// fuera de rango y en posiciones sin alinear.
    fn recorrido(m: &dyn SharedBytes) -> Vec<String> {
        let mut out = vec![format!("len {} vacio {}", m.len(), m.is_empty())];
        for off in [0usize, 3, 4, 8, 56, 60, 61, 63, 64, 65, usize::MAX - 3] {
            m.store_u32(off, 0xA1B2_C3D4);
            m.store_u64(off, 0x0102_0304_0506_0708);
            out.push(format!("{off}: u32 {:#x} u64 {:#x}", m.load_u32(off), m.load_u64(off)));
            let mut b = [0u8; 5];
            out.push(format!("{off}: escribe {} lee {} {:?}", m.write(off, &[9, 8, 7, 6, 5]), m.read(off, &mut b), b));
        }
        let mut todo = vec![0u8; m.len()];
        out.push(format!("final {} {:?}", m.read(0, &mut todo), todo));
        out
    }

    /// La copia de `Shm` del renderer (`sillar_renderer::media::Shm`) y la del proceso de medios
    /// (`sillar_mediaproc::media::Shm`) se comportan igual.
    #[test]
    fn shm_del_renderer_igual_que_el_de_medios() {
        let a = sillar_mediaproc::media::Shm(sillar_sys::ipc::SharedMemory::create(64).unwrap());
        let b = sillar_renderer::media::Shm(sillar_sys::ipc::SharedMemory::create(64).unwrap());
        let (ra, rb) = (recorrido(&a), recorrido(&b));
        assert_eq!(ra, rb);
        assert!(ra.iter().any(|l| l.contains("escribe false")), "tambien cubre lo que falla: {ra:?}");
        assert!(ra.iter().any(|l| l.contains("escribe true")), "y lo que funciona: {ra:?}");
    }
}
