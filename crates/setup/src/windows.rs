//! El Windows de verdad: el registro del usuario, sus carpetas y sus cuadros de mensaje.
//!
//! **NO PROBADO** en un equipo: las pruebas usan los de mentira. Lo de `sillar-sys` que usa si se prueba
//! en carpetas temporales y en un archivo de registro privado.

use crate::{Action, Exit, Package, Paths, System, Ui, install, parse, uninstall};
use sillar_strings::{self as s, Lang};
use sillar_sys::install as win;
use sillar_sys::system::SingleInstance;
use sillar_sys::window::dialog::{Buttons, message};
use std::io;
use std::path::{Path, PathBuf};

struct Windows<'a> {
    hive: win::Hive,
    profile_in_use: &'a dyn Fn(&Path) -> bool,
}

impl System for Windows<'_> {
    fn set_string(&mut self, key: &str, name: &str, value: &str) -> io::Result<()> {
        self.hive.set_string(key, name, value)
    }
    fn set_dword(&mut self, key: &str, name: &str, value: u32) -> io::Result<()> {
        self.hive.set_dword(key, name, value)
    }
    fn string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        self.hive.string(key, name)
    }
    fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()> {
        self.hive.delete_value(key, name)
    }
    fn delete_key(&mut self, key: &str) -> io::Result<()> {
        self.hive.delete_key(key)
    }
    fn create_shortcut(&mut self, link: &Path, target: &Path, description: &str) -> io::Result<()> {
        win::create_shortcut(link, target, description)
    }
    fn associations_changed(&mut self) {
        win::associations_changed();
    }
    fn running(&self, exe: &Path) -> bool {
        sillar_sys::window::running_from(exe)
    }
    fn profile_in_use(&self, dir: &Path) -> bool {
        (self.profile_in_use)(dir)
    }
}

struct Boxes;

impl Ui for Boxes {
    fn confirm(&mut self, text: &str, default_yes: bool) -> bool {
        message(s::SETUP_CAPTION, text, if default_yes { Buttons::Question } else { Buttons::YesNo })
    }
    fn retry(&mut self, text: &str) -> bool {
        message(s::SETUP_CAPTION, text, Buttons::RetryCancel)
    }
    fn info(&mut self, text: &str) {
        message(s::SETUP_CAPTION, text, Buttons::Info);
    }
    fn error(&mut self, text: &str) {
        message(s::SETUP_CAPTION, text, Buttons::Ok);
    }
}

fn paths(profile: Option<PathBuf>) -> io::Result<Paths> {
    let folders = win::folders()?;
    let temp = std::env::temp_dir();
    let updates = sillar_sys::system::local_data_dir().ok().map(|d| d.join("Sillar").join("Actualizaciones"));
    Ok(Paths { install: folders.programs.join("Sillar"), start_menu: folders.start_menu, desktop: folders.desktop, temp, profile, updates })
}

/// El registro del usuario y sus carpetas, para quien cambie de version la copia instalada.
pub fn user_system() -> io::Result<(Box<dyn System>, Paths)> {
    Ok((Box::new(Windows { hive: win::Hive::current_user(), profile_in_use: &|_| false }), paths(None)?))
}

/// Si el arranque pide instalar o desinstalar (ver [`parse`]), lo hace y devuelve el codigo de salida.
/// `profile` es el perfil por omision y `profile_in_use` dice si un navegador lo tiene abierto.
pub fn run_if_asked(args: &[String], version: &str, profile: Option<PathBuf>, profile_in_use: &dyn Fn(&Path) -> bool) -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let opts = match parse(args, &exe)? {
        Ok(o) => o,
        Err(why) => {
            eprintln!("{why}");
            return Some(Exit::Usage as i32);
        }
    };
    win::prepare_installer_process();
    let languages = sillar_sys::system::preferred_languages().unwrap_or_default();
    s::set_lang(opts.lang.unwrap_or_else(|| Lang::from_ui_languages(&languages)));
    let mut ui = Boxes;
    // Dos a la vez se pisarian los archivos.
    let _only = match SingleInstance::acquire(crate::SETUP_LOCK) {
        Ok(Some(guard)) => guard,
        _ => {
            if !opts.silent {
                ui.info(s::SETUP_BUSY);
            }
            return Some(Exit::Running as i32);
        }
    };
    let paths = match paths(profile) {
        Ok(p) => p,
        Err(e) => return Some(crate::install::fail(&mut ui, &opts, &e) as i32),
    };
    // Que el proceso no tenga abierta la carpeta que va a quitar.
    let _ = std::env::set_current_dir(&paths.temp);
    let package = Package { exe, version: version.into() };
    let mut system = Windows { hive: win::Hive::current_user(), profile_in_use };
    let run = match opts.action {
        Action::Install => install,
        Action::Uninstall => uninstall,
    };
    Some(run(&mut system, &mut ui, &paths, &package, &opts) as i32)
}
