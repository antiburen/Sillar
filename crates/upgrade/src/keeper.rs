//! Lo que el navegador tiene de los cambios de version, desde que arranca hasta que se cierra, y lo
//! que ensena de ellos. Fuera de Windows no hay nada que hacer.

#[cfg(windows)]
use crate::prepare::{NO_SPACE, prepare, ready};
#[cfg(windows)]
use crate::{ACTIVATE_FLAG, Env, Notice, Refused, Startup, activate, started_well, startup};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;
#[cfg(windows)]
use std::time::Instant;

/// Lo que ha de aguantar pintada la primera ventana para dar la version por buena.
const SETTLED: Duration = Duration::from_secs(60);
/// En el perfil: el siguiente arranque restaura la sesion, diga lo que diga el ajuste.
const RESUME: &str = "reanudar";

/// Lo del cambio de version en un navegador en marcha. Por omision, nada.
#[derive(Default)]
pub struct Keeper {
    /// El mismo de principio a fin: sujeta el apunte del arranque.
    #[cfg(windows)]
    env: Option<Env>,
    /// Desde cuando, y la hora que era: entre arrancar y reiniciar pueden pasar dias.
    #[cfg(windows)]
    clock: Option<(Instant, u64)>,
    /// Con lo que se arranco, para volver a abrirlo.
    args: Vec<OsString>,
    ready: Option<String>,
    notice: Option<String>,
    skip_session: bool,
    confirmed: bool,
    /// Pedido reiniciar, y avisado ya de lo que se pierde.
    restart: bool,
    warned: bool,
    /// Solo en las pruebas del navegador: el perfil donde dejar lo que se habria hecho.
    preview: Option<PathBuf>,
}

impl Keeper {
    /// La version que se podria poner reiniciando.
    pub fn ready(&self) -> Option<&str> {
        self.ready.as_deref()
    }

    /// Lo que contar: que se volvio a la anterior o que el sistema no dejo arrancar la nueva.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// Los dos arranques anteriores no llegaron a estar bien: ni se restaura la sesion, y se ofrece.
    pub fn skips_session(&self) -> bool {
        self.skip_session
    }

    /// Al ir a restaurar (`would`: la habria): `true` si no hay que hacerlo, sino ofrecerlo.
    pub fn skip_session(&mut self, would: bool) -> bool {
        self.skip_session &= would;
        self.skip_session
    }

    /// El usuario pide reiniciar. `loses`: se perderian descargas o ventanas de incognito, y la primera
    /// vez solo se avisa (`false`).
    pub fn ask_restart(&mut self, loses: bool) -> bool {
        self.restart = self.warned || !loses;
        self.warned |= loses;
        self.restart
    }

    /// Alguna pagina ha preguntado y el usuario se queda.
    pub fn cancel_restart(&mut self) {
        (self.restart, self.warned) = (false, false);
    }

    pub fn warned(&self) -> bool {
        self.warned
    }

    pub fn restarting(&self) -> bool {
        self.restart
    }

    /// Mientras este arranque no este bien, la sesion guardada no se pisa.
    pub fn holds_session(&self) -> bool {
        self.skip_session && !self.confirmed
    }

    /// El usuario ha visto lo contado, o ha contestado a lo de la sesion.
    pub fn dismiss(&mut self) {
        (self.notice, self.skip_session) = (None, false);
    }

    /// `shown`: lo que lleva pintada la primera ventana. `true` la vez que se da por buena.
    pub fn tick(&mut self, shown: Option<Duration>) -> bool {
        let now = !self.confirmed && shown.is_some_and(|d| d >= SETTLED);
        if now {
            self.confirm();
        }
        now
    }

    /// Cierre normal: con la ventana ya pintada vale, aunque no haya pasado el minuto.
    pub fn closing(&mut self, painted: bool) {
        if painted && !self.confirmed {
            self.confirm();
        }
    }

    fn confirm(&mut self) {
        self.confirmed = true;
        if let Some(profile) = &self.preview {
            let _ = std::fs::write(profile.join("confirmado.prueba"), "si");
        }
        #[cfg(windows)]
        if let Some(env) = &mut self.env {
            started_well(env);
        }
        self.refresh();
    }

    /// Vuelve a mirar si hay version que poner: tras una descarga o un arranque bueno.
    pub fn refresh(&mut self) {
        #[cfg(windows)]
        if let Some(env) = &mut self.env {
            later(self.clock, env);
            self.ready = ready(env).map(|v| v.to_string());
        }
    }

    /// Tras el cierre normal y sin renderizadores: pone la nueva y sale, o, si no se puede, vuelve a
    /// abrir la que hay.
    pub fn relaunch(&mut self) {
        let args = flags(&self.args);
        if let Some(profile) = &self.preview {
            let text: Vec<_> = args.iter().map(|a| a.to_string_lossy()).collect();
            // El de las pruebas no lleva `env`: solo deja dicho lo que habria hecho.
            let _ = std::fs::write(profile.join("reinicio.prueba"), text.join("\n"));
        }
        #[cfg(windows)]
        if let Some(env) = &mut self.env {
            later(self.clock, env);
            // Lo que se acaba de cerrar puede tardar en soltarse.
            let started = Instant::now();
            loop {
                match install(env, &args) {
                    Ok(()) => return,
                    Err(Refused::Busy) if started.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(200)),
                    Err(_) => break,
                }
            }
            let _ = sillar_sys::install::program_command(&env.me).args(&args).spawn();
        }
    }

    /// El de las pruebas del navegador, que no instalan nada: lineas `lista <version>`,
    /// `vuelta <mala> <buena>`, `bloqueada <version>` y `sin-sesion` en `version.prueba` del perfil.
    #[cfg(feature = "pruebas")]
    pub fn preview(profile: &Path) -> Keeper {
        let Ok(text) = std::fs::read_to_string(profile.join("version.prueba")) else { return Keeper::default() };
        let mut keeper = Keeper { preview: Some(profile.into()), ..Keeper::default() };
        for line in text.lines() {
            match line.split(' ').collect::<Vec<_>>()[..] {
                ["lista", v] => keeper.ready = Some(v.into()),
                ["vuelta", bad, good] => keeper.notice = Some(sillar_strings::update_returned(bad, good)),
                ["bloqueada", v] => keeper.notice = Some(sillar_strings::update_blocked(v)),
                ["sin-sesion"] => keeper.skip_session = true,
                _ => {}
            }
        }
        keeper
    }
}

/// Las opciones con las que volver a abrir, sin direcciones ni incognito: lo abierto vuelve con la
/// sesion.
fn flags(args: &[OsString]) -> Vec<OsString> {
    let text = |a: &OsString| a.to_string_lossy().into_owned();
    let options = args.iter().take_while(|a| text(a) != "--single-argument");
    options.filter(|a| text(a).starts_with("--") && text(a) != "--incognito").cloned().collect()
}

/// Apunta en el perfil que el siguiente arranque es el de un reinicio.
pub fn mark_resume(profile: &Path) {
    let _ = std::fs::write(profile.join(RESUME), "");
}

/// Si este arranque viene de un reinicio.
pub fn resumes(profile: &Path) -> bool {
    profile.join(RESUME).is_file()
}

/// Como [`resumes`], y lo gasta.
pub fn take_resume(profile: &Path) -> bool {
    std::fs::remove_file(profile.join(RESUME)).is_ok()
}

#[cfg(windows)]
fn later(clock: Option<(Instant, u64)>, env: &mut Env) {
    if let Some((since, then)) = clock {
        env.now = then.saturating_add(since.elapsed().as_secs());
    }
}

/// Comprueba, ensaya y entrega. Si sale bien hay que salir ya.
#[cfg(windows)]
fn install(env: &mut Env, args: &[OsString]) -> Result<(), Refused> {
    let handover = prepare(env)?.hand_over(env, args)?;
    // Se suelta al acabar el proceso: el que activa espera a eso.
    std::mem::forget(handover);
    Ok(())
}

#[cfg(windows)]
impl Keeper {
    /// Lo primero del proceso principal. `None`: salir ya, que vuelve la anterior o entra la nueva.
    #[cfg(not(feature = "ensayo"))]
    pub fn boot(version: &str, test_mode: bool, args: &[OsString]) -> Option<Keeper> {
        match Env::installed(version, test_mode) {
            Some(env) => Keeper::with(env, args),
            None => Some(Keeper::default()),
        }
    }

    /// [`Keeper::boot`] sobre un `Env` dado.
    pub fn with(mut env: Env, args: &[OsString]) -> Option<Keeper> {
        // Sin claves raiz nada se instala: sin un cambio ya apuntado no se toca ni el registro.
        if env.trust.roots.iter().all(Option::is_none) && !env.state_file().exists() {
            return Some(Keeper::default());
        }
        if let Startup::Leave(handover) = startup(&mut env, args) {
            std::mem::forget(handover);
            return None;
        }
        // Lo ya descargado se pone antes de abrir, sin preguntar. Si no se puede, se abre lo que hay.
        if ready(&env).is_some() && install(&mut env, args).is_ok() {
            return None;
        }
        let notice = env.notice.map(|n| match n {
            Notice::Returned(bad) => sillar_strings::update_returned(&bad.to_string(), &env.current.to_string()),
            Notice::Blocked(version) => sillar_strings::update_blocked(&version.to_string()),
        });
        let skip_session = env.skip_session;
        let clock = Some((Instant::now(), env.now));
        let mut keeper = Keeper { env: Some(env), clock, args: args.to_vec(), notice, skip_session, ..Keeper::default() };
        keeper.refresh();
        Some(keeper)
    }
}

/// Si el arranque pide [`ACTIVATE_FLAG`], lo hace y devuelve el codigo de salida.
#[cfg(windows)]
pub fn activation(version: &str, args: &[OsString]) -> Option<i32> {
    if args.first().is_none_or(|a| a != ACTIVATE_FLAG) {
        return None;
    }
    Some(Env::installed(version, false).map_or(1, |mut env| activate(&mut env, &args[1..])))
}

/// La pagina del ensayo. Su titulo lo dice el renderizador (sin el, la pestana ensena la direccion).
#[cfg(windows)]
const PAGE: &str = "data:text/html,<title>ensayo</title><p>Sillar</p>";

/// Todo lo del arranque con [`crate::TRIAL_FLAG`]: un perfil desechable y un guion en temporales, con
/// los que `run` abre el navegador en modo de prueba (sin red, sin tocar nada del usuario) y sin
/// ventana a la vista. Devuelve su codigo de salida y lo borra todo.
#[cfg(windows)]
pub fn rehearse(run: impl FnOnce(&[String]) -> i32) -> i32 {
    #[cfg(feature = "ensayo")]
    crate::rehearsal::before_trial();
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let folder = std::env::temp_dir().join(format!("sillar-ensayo-{}-{stamp}", std::process::id()));
    let script = folder.join("guion");
    // `capturar` pinta la ventana, que sin mostrarse no lo pide sola, y falla si la pagina no se pinta.
    let steps = "esperar_titulo ensayo 30\ncapturar pagina.png\nsalir\n";
    let made = std::fs::create_dir(&folder).and_then(|()| std::fs::write(&script, steps));
    let code = match made {
        Ok(()) => run(&[format!("--perfil={}", folder.join("perfil").display()), format!("--prueba={}", script.display()), "--sin-gpu".into(), PAGE.into()]),
        Err(e) if e.kind() == std::io::ErrorKind::StorageFull => NO_SPACE,
        Err(_) => 1,
    };
    let _ = std::fs::remove_dir_all(&folder);
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    #[test]
    fn al_volver_a_abrir_solo_van_las_opciones() {
        let given = os(&["--perfil=x", "una pagina", "--incognito", "--sin-gpu", "--single-argument", "--trampa"]);
        assert_eq!(flags(&given), os(&["--perfil=x", "--sin-gpu"]));
    }

    #[test]
    fn reiniciar_avisa_una_vez_de_lo_que_se_pierde() {
        let mut keeper = Keeper::default();
        assert!(!keeper.ask_restart(true) && keeper.warned() && !keeper.restarting());
        assert!(keeper.ask_restart(true) && keeper.restarting());
        keeper.cancel_restart();
        assert!(!keeper.restarting() && !keeper.warned());
        assert!(keeper.ask_restart(false));
    }

    #[test]
    fn sin_sesion_guardada_no_se_ofrece_ni_se_retiene() {
        let mut keeper = Keeper { skip_session: true, ..Keeper::default() };
        assert!(keeper.holds_session() && keeper.skip_session(true));
        assert!(!keeper.skip_session(false) && !keeper.skips_session() && !keeper.holds_session());
    }

    #[cfg(windows)]
    #[test]
    fn el_ensayo_usa_un_perfil_desechable_y_lo_borra() {
        let mut seen = None;
        let code = rehearse(|args| {
            let profile = PathBuf::from(args[0].strip_prefix("--perfil=").unwrap());
            let script = PathBuf::from(args[1].strip_prefix("--prueba=").unwrap());
            let folder = script.parent().unwrap().to_path_buf();
            assert!(profile.starts_with(&folder) && folder.starts_with(std::env::temp_dir()) && script.is_file());
            std::fs::create_dir_all(profile.join("red")).unwrap();
            assert!(args.last().unwrap().starts_with("data:text/html,"));
            seen = Some(folder);
            7
        });
        assert_eq!(code, 7);
        assert!(!seen.unwrap().exists());
        assert_eq!(activation("0.1.0", &os(&["una pagina", "--activar"])), None);
    }

    #[test]
    fn la_marca_de_reinicio_vale_una_vez() {
        let dir = std::env::temp_dir().join(format!("sillar-reanudar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!resumes(&dir) && !take_resume(&dir));
        mark_resume(&dir);
        assert!(resumes(&dir) && take_resume(&dir) && !resumes(&dir));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
