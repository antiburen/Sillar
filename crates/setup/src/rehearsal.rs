//! El «Windows» de una compilacion de ensayo, en lugar de `windows.rs`: las carpetas son las del ensayo y
//! el registro, un archivo suyo. Ni el registro del usuario, ni sus accesos, ni un cuadro de mensaje.

use crate::{Action, Exit, Package, Paths, System, Ui, install, parse, uninstall};
use sillar_rehearsal::{Stamp, stamp};
use sillar_sys::system::SingleInstance;
use std::io;
use std::path::{Path, PathBuf};

/// El registro: lineas `clave<TAB>nombre<TAB>valor`.
struct Fake {
    file: PathBuf,
    profile_in_use: Box<dyn Fn(&Path) -> bool>,
}

type Value = (String, String, String);

impl Fake {
    fn values(&self) -> io::Result<Vec<Value>> {
        let text = match std::fs::read_to_string(&self.file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(),
            other => other?,
        };
        let value = |l: &str| {
            let mut parts = l.splitn(3, '\t');
            Some((parts.next()?.to_string(), parts.next()?.to_string(), parts.next()?.to_string()))
        };
        Ok(text.lines().filter_map(value).collect())
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<Value>)) -> io::Result<()> {
        let mut values = self.values()?;
        change(&mut values);
        let text: String = values.iter().map(|(k, n, v)| format!("{k}\t{n}\t{v}\n")).collect();
        std::fs::write(&self.file, text)
    }
}

impl System for Fake {
    fn set_string(&mut self, key: &str, name: &str, value: &str) -> io::Result<()> {
        self.change(|all| {
            all.retain(|v| !(v.0 == key && v.1 == name));
            all.push((key.into(), name.into(), value.into()));
        })
    }
    fn set_dword(&mut self, key: &str, name: &str, value: u32) -> io::Result<()> {
        self.set_string(key, name, &value.to_string())
    }
    fn string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        Ok(self.values()?.into_iter().find(|v| v.0 == key && v.1 == name).map(|v| v.2))
    }
    fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()> {
        self.change(|all| all.retain(|v| !(v.0 == key && v.1 == name)))
    }
    fn delete_key(&mut self, key: &str) -> io::Result<()> {
        self.change(|all| all.retain(|v| v.0 != key))
    }
    fn create_shortcut(&mut self, link: &Path, target: &Path, _: &str) -> io::Result<()> {
        std::fs::write(link, target.display().to_string())
    }
    fn associations_changed(&mut self) {}
    fn running(&self, exe: &Path) -> bool {
        sillar_sys::window::running_from(exe)
    }
    fn profile_in_use(&self, dir: &Path) -> bool {
        (self.profile_in_use)(dir)
    }
}

/// En silencio no se llama a nada de esto.
struct Silent;

impl Ui for Silent {
    fn confirm(&mut self, _: &str, _: bool) -> bool {
        false
    }
    fn retry(&mut self, _: &str) -> bool {
        false
    }
    fn info(&mut self, _: &str) {}
    fn error(&mut self, text: &str) {
        eprintln!("{text}");
    }
}

fn paths(stamp: &Stamp) -> Paths {
    Paths {
        install: stamp.install(),
        start_menu: stamp.start_menu(),
        desktop: stamp.desktop(),
        temp: stamp.temp(),
        profile: Some(stamp.profile()),
        updates: Some(stamp.updates()),
    }
}

/// El registro y las carpetas del ensayo.
pub fn user_system() -> io::Result<(Box<dyn System>, Paths)> {
    let stamp = stamp();
    Ok((Box::new(Fake { file: stamp.registry(), profile_in_use: Box::new(|_| false) }), paths(stamp)))
}

/// Como el de verdad, pero siempre en silencio y sobre la carpeta del ensayo: el perfil que se ofrece
/// borrar es el suyo, no `_profile`.
pub fn run_if_asked(args: &[String], _version: &str, _profile: Option<PathBuf>, _: &dyn Fn(&Path) -> bool) -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let mut opts = match parse(args, &exe)? {
        Ok(o) => o,
        Err(why) => {
            eprintln!("{why}");
            return Some(Exit::Usage as i32);
        }
    };
    opts.silent = true;
    let stamp = stamp();
    let Ok(Some(_only)) = SingleInstance::acquire(crate::SETUP_LOCK) else { return Some(Exit::Running as i32) };
    let paths = paths(stamp);
    for folder in [&paths.temp, &stamp.start_menu(), &stamp.desktop()] {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::env::set_current_dir(&paths.temp);
    let package = Package { exe, version: stamp.version.clone() };
    let mut system = Fake { file: stamp.registry(), profile_in_use: Box::new(|_| false) };
    let run = match opts.action {
        Action::Install => install,
        Action::Uninstall => uninstall,
    };
    let code = run(&mut system, &mut Silent, &paths, &package, &opts) as i32;
    stamp.log(&format!("instalador {:?} {code}", opts.action));
    Some(code)
}
