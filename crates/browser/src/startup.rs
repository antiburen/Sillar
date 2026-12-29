//! El arranque: lo que se decide con las opciones y el perfil antes de la primera ventana (un navegador por
//! perfil, los idiomas, los contextos de red y la configuracion de los procesos).

use crate::app::passkeys;
use crate::cmdline::Options;
use crate::host::{HostConfig, NetContext};
use crate::instance::{Claim, Launch};
use crate::profile::{self, Profile};
use crate::storage::LocalStorage;
use sillar_net::{Client, Config};
use sillar_sys::system::SingleInstance;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Idiomas que se piden a los sitios en esta sesion: siguen al de la interfaz si lo eligio el
/// usuario y, si salio de Windows, los de Windows (`locale::site_languages`).
static LANGUAGES: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn requested_languages() -> Vec<String> {
    let chosen = LANGUAGES.lock().map(|l| l.clone()).unwrap_or_default();
    if chosen.is_empty() { sillar_sys::system::preferred_languages().unwrap_or_default() } else { chosen }
}

/// Idioma de la interfaz, como Chrome: `--lang`, si no el elegido en Configuracion y, si no, el de la
/// interfaz de Windows (espanol si lo es; ingles en cualquier otro caso).
pub fn choose_language(opt: Option<sillar_strings::Lang>, permissions: &[(String, u32)], windows: &[String]) -> sillar_strings::Lang {
    use crate::locale::{UI_LANGUAGE_EN, UI_LANGUAGE_ES, ui_language};
    use sillar_strings::Lang;
    opt.unwrap_or_else(|| match ui_language(permissions) {
        UI_LANGUAGE_EN => Lang::En,
        UI_LANGUAGE_ES => Lang::Es,
        _ => Lang::from_ui_languages(windows),
    })
}

/// Entorno de los renderers: el pedido, mas el de la identidad (con las Client Hints que de
/// verdad se usan, las mismas que la red).
fn renderer_launch_env(opts: &Options) -> Vec<(std::ffi::OsString, std::ffi::OsString)> {
    let mut env = opts.renderer_env.clone();
    if opts.no_webgl2 {
        env.push((crate::renderer::webgl::ENV_NO_WEBGL2.into(), "1".into()));
    }
    env.extend(crate::identity::renderer_env(opts.user_agent, opts.window_chrome, opts.effective_client_hints()));
    env
}

/// Fija el idioma de la interfaz y los que se piden a los sitios, y da el primero.
pub(crate) fn set_languages(opt: Option<sillar_strings::Lang>, permissions: &[(String, u32)]) -> sillar_strings::Lang {
    let windows_languages = sillar_sys::system::preferred_languages().unwrap_or_default();
    let ui_lang = choose_language(opt, permissions, &windows_languages);
    sillar_strings::set_lang(ui_lang);
    if let Ok(mut l) = LANGUAGES.lock() {
        let chosen = opt.is_some() || crate::locale::ui_language(permissions) != crate::locale::UI_LANGUAGE_SYSTEM;
        *l = crate::locale::site_languages(ui_lang.code(), chosen, &windows_languages);
    }
    ui_lang
}

/// Un navegador por perfil. Con `Ok` se sigue (con el guardia, escuchando con ese nombre); `Err` es el codigo
/// con el que salir.
pub(crate) fn claim_profile(opts: &Options, profile_dir: Option<&Path>) -> Result<Option<(SingleInstance, String)>, i32> {
    // Sin ventana, ni se habla con uno abierto ni se atiende a los siguientes.
    if opts.headless {
        return Ok(None);
    }
    // Las pruebas por guion nunca hablan con uno ya abierto.
    let request = Launch { incognito: opts.incognito, urls: opts.urls.clone() };
    let forward = opts.test_script.is_none() || opts.handoff_in_test;
    // Las versiones publicadas antes de esta no se anunciaban: con el perfil de siempre se mira si
    // hay una abierta. En las pruebas cuenta la ruta entera: otra copia de las mismas pruebas en
    // marcha se llama igual.
    let own = std::env::current_exe().ok().and_then(|p| if opts.test_script.is_some() { Some(p) } else { p.file_name().map(PathBuf::from) });
    let own = own.map(|p| p.to_string_lossy().into_owned());
    let mut older = Vec::new();
    if forward && !opts.custom_profile && (opts.test_script.is_none() || opts.profile_answer.is_some()) {
        older.extend(own.as_deref());
        if opts.test_script.is_none() {
            older.push("sillar.exe");
        }
    }
    let ask = |what| {
        if opts.test_script.is_some() || opts.profile_answer.is_some() {
            return opts.profile_answer == Some(true);
        }
        // En el idioma del navegador; el perfil solo se lee.
        let settings = profile_dir.map(profile::saved_settings).unwrap_or_default();
        let languages = sillar_sys::system::preferred_languages().unwrap_or_default();
        sillar_strings::set_lang(choose_language(opts.lang, &settings.permissions, &languages));
        crate::instance::dialog(what)
    };
    match profile_dir.map(|d| crate::instance::claim(d, &request, forward, &older, &ask)) {
        Some(Claim::Forwarded) => Err(0),
        Some(Claim::NotOpened) => Err(5),
        Some(Claim::Run(guard)) => Ok(guard),
        None => Ok(None),
    }
}

pub(crate) fn net_context(profile: &Profile, incognito: bool, user_agent: Option<&str>, client_hints: Option<&sillar_net::ClientHints>) -> NetContext {
    let languages = requested_languages();
    let cfg = Config {
        incognito,
        profile_dir: if incognito { None } else { profile.net_dir() },
        accept_language: crate::locale::accept_language(&languages),
        user_agent: user_agent.map_or_else(sillar_net::default_user_agent, str::to_string),
        client_hints: client_hints.cloned(),
        // Tambien tras un reinicio para actualizar, que ha de dejar todo como estaba.
        keep_session_cookies: !incognito
            && (profile.settings.startup == crate::profile::STARTUP_CONTINUE || profile.dir.as_deref().is_some_and(sillar_upgrade::resumes)),
        ..Config::default()
    };
    let client = Client::new(cfg.clone()).unwrap_or_else(|_| Client::new(Config { profile_dir: None, incognito: true, ..cfg }).expect("cliente en memoria"));
    NetContext { client, storage: Arc::new(LocalStorage::new()), incognito }
}

/// Proceso de GPU segun el ajuste. En modo de prueba, `SILLAR_GPU_PRUEBA` (comportamiento del
/// proceso de GPU, ver [`crate::gpu::ENV_TEST`]) y `SILLAR_GPU_BLOQUEO` (fabricante en
/// hexadecimal que se pone en la lista de bloqueo) permiten provocar fallos.
fn gpu_config(opts: &Options, profile: &Profile) -> crate::host::gpu::GpuConfig {
    // En Linux no hay proceso de GPU (es Direct3D): apagada, `getContext` de WebGL da null.
    let enabled = !cfg!(target_os = "linux") && !opts.no_gpu && crate::host::scripts::gpu_enabled(&profile.settings.permissions);
    let mut c = crate::host::gpu::GpuConfig { enabled, ..Default::default() };
    if opts.test_script.is_some() {
        if let Some(v) = opts.gpu_test.clone().or_else(|| std::env::var(crate::gpu::ENV_TEST).ok()) {
            c.launch_env.push((crate::gpu::ENV_TEST.into(), v.into()));
        }
        let env_block = std::env::var("SILLAR_GPU_BLOQUEO").ok().and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok());
        if let Some(v) = opts.gpu_block_vendor.or(env_block) {
            c.extra_blocklist.push((v, None, None));
        }
        c.start_cpu_limit = opts.gpu_start_cpu;
        c.crash_window = opts.gpu_crash_window;
    }
    if let Some(l) = &opts.child_launch {
        c.launch_args = Some(l.gpu.clone());
    }
    c
}

/// Con que se crean los procesos: renderers, medios, GPU y lo que les llega de la maquina.
pub(crate) fn host_config(opts: &Options, profile: &Profile, ui_lang: sillar_strings::Lang) -> HostConfig {
    let mut cfg = HostConfig {
        log_console: opts.log_console,
        // En modo de prueba nunca suena nada: el audio va a un sumidero que solo lo mide.
        media: crate::host::media::MediaConfig {
            null_audio: opts.unattended(),
            launch_args: opts.child_launch.as_ref().map(|l| l.media.clone()),
            extensions: crate::host::scripts::webm_allowed(&profile.settings.permissions),
            ..Default::default()
        },
        launch_args: opts.child_launch.as_ref().map_or_else(|| HostConfig::default().launch_args, |l| l.renderer.clone()),
        passkeys: passkeys::provider(opts.unattended()),
        service_workers: (opts.service_workers && opts.test_script.is_some()).then(Default::default),
        document_pip: opts.document_pip && opts.test_script.is_some(),
        // En las pruebas el proceso de captura entra por la misma puerta que el de medios.
        capture: crate::capture::config(opts.unattended(), profile.dir.as_deref(), opts.child_launch.as_ref().map(|l| l.media.clone())),
        devices: crate::devices::providers(opts.unattended()),
        drag: crate::devices::drag(opts.unattended()),
        // El formulario local de las pruebas va por http://127.0.0.1.
        autofill_loopback_http: opts.test_script.is_some(),
        gpu: gpu_config(opts, profile),
        launch_failures: opts.renderer_launch_failures,
        net_log: crate::testmode::net_log(opts),
        fs: crate::file_access_ui::config(profile.dir.as_deref(), opts.test_script.as_deref()),
        launch_env: {
            let mut env = renderer_launch_env(opts);
            env.push((sillar_strings::ENV_LANG.into(), ui_lang.code().into()));
            env
        },
        ..HostConfig::default()
    };
    // Las pruebas comprueban a que accion vale cada pulsacion, no cuanto dura: que la carga del
    // equipo no decida el resultado.
    if opts.test_script.is_some() {
        cfg.user_activation = Duration::from_secs(600);
    }
    if let Some(limit) = opts.input_hang_timeout {
        cfg.input_hang_timeout = limit;
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmdline::parse_args;
    use sillar_strings::Lang;

    /// Como Chrome: `--lang`, despues el ajuste y por ultimo el idioma de la interfaz de Windows.
    #[test]
    fn interface_language_is_chosen_like_chrome() {
        let es = vec!["es-ES".to_string(), "en-US".to_string()];
        let de = vec!["de-DE".to_string()];
        let mut perms = Vec::new();
        assert_eq!(choose_language(None, &perms, &es), Lang::Es);
        assert_eq!(choose_language(None, &perms, &de), Lang::En);
        crate::locale::set_ui_language(&mut perms, crate::locale::UI_LANGUAGE_EN);
        assert_eq!(choose_language(None, &perms, &es), Lang::En);
        assert_eq!(choose_language(Some(Lang::Es), &perms, &de), Lang::Es);
        let o = parse_args(&["--lang=en".to_string()]);
        assert_eq!(o.lang, Some(Lang::En));
        assert_eq!(parse_args(&["--lang=fr".to_string()]).lang, None);
    }

    /// Los renderers reciben las Client Hints que se usan de verdad (las del agente si no se
    /// pidieron otras), no solo las de la opcion.
    #[test]
    fn renderers_get_the_effective_client_hints() {
        let hints = |args: &[&str]| {
            let o = parse_args(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
            renderer_launch_env(&o).into_iter().find(|(k, _)| k == crate::identity::ENV_CLIENT_HINTS).map(|(_, v)| v)
        };
        assert_eq!(hints(&[]), None);
        assert_eq!(hints(&["--ua=hibrido"]), Some("sillar-chromium".into()));
        assert_eq!(hints(&["--client-hints=sillar"]), Some("sillar".into()));
        assert_eq!(hints(&["--client-hints=no"]), None);
    }
}
