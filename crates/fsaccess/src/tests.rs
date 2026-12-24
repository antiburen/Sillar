use super::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Una carpeta propia con un equipo inventado dentro: `home` es la del usuario.
struct Machine {
    root: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        let root = std::env::temp_dir().join(format!("rsm-fsaccess-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home/.ssh", "home/project/sub", "home/Documents/PowerShell", "home/Documents/notes", "home/AppData/Local", "home/bin", "win", "browser"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in ["home/.ssh/id", "home/.npmrc", "home/project/a.txt", "home/project/sub/.env", "home/loose.txt", "win/system.ini", "browser/cookies"] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        Machine { root: std::fs::canonicalize(root).unwrap() }
    }

    fn places(&self) -> Places {
        let root = self.root.clone();
        let var = move |name: &str| -> Option<OsString> {
            match name {
                "USERPROFILE" => Some(root.join("home").into()),
                "SystemRoot" => Some(root.join("win").into()),
                _ => None,
            }
        };
        Places::from_env(var, &[self.root.join("browser")])
    }

    fn at(&self, path: &str) -> PathBuf {
        path.split('/').fold(self.root.clone(), |p, n| p.join(n))
    }
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_refused_places_are_not_given() {
    let m = Machine::new("refused");
    let places = m.places();
    let pick = |path: &str, directory, write| places.pick(&m.at(path), directory, write).err();
    for (path, directory) in [("home/.ssh", true), ("home/.ssh/id", false), ("home/.npmrc", false), ("home/bin", true), ("home/Documents/PowerShell", true)] {
        assert_eq!(pick(path, directory, false), Some(Refusal::Credentials), "{path}");
    }
    for (path, directory) in [("win", true), ("win/system.ini", false), ("home/AppData/Local", true), ("browser/cookies", false)] {
        assert_eq!(pick(path, directory, false), Some(Refusal::System), "{path}");
    }
    // Las mayusculas no esquivan el veto.
    assert!(places.pick(&m.at("HOME/.SSH"), true, false).is_err());
    assert_eq!(pick("home/project", true, true), None);
    assert_eq!(pick("home/Documents/notes", true, true), None);
    assert_eq!(pick("home/loose.txt", false, true), None);
    for whole in ["home", "home/Documents"] {
        assert_eq!(pick(whole, true, true), Some(Refusal::WholeFolder), "{whole}");
        assert_eq!(pick(whole, true, false), None, "{whole} para leer");
    }
    assert_eq!(places.pick(&m.root, true, true), Err(Refusal::WholeFolder), "contiene la del usuario");
    assert_eq!(pick("home/loose.txt", true, false), Some(Refusal::NotFound), "no es una carpeta");
    assert_eq!(pick("home/gone", false, false), Some(Refusal::NotFound));
    let drive: PathBuf = m.root.components().take(2).collect();
    assert_eq!(places.pick(&drive, true, false), Err(if cfg!(windows) { Refusal::DriveRoot } else { Refusal::NotFound }));
}

/// El navegador en las descargas: se veta el, no todo lo descargado.
#[test]
fn a_program_in_a_common_folder_does_not_take_it_away() {
    let m = Machine::new("portable");
    std::fs::create_dir_all(m.at("home/Downloads")).unwrap();
    for file in ["home/Downloads/browser.exe", "home/Downloads/a.txt"] {
        std::fs::write(m.at(file), "x").unwrap();
    }
    let root = m.root.clone();
    let var = move |name: &str| (name == "USERPROFILE").then(|| root.join("home").into());
    let places = Places::from_env(var, &[m.at("home/Downloads/browser.exe"), m.at("home/Downloads")]);
    assert_eq!(places.pick(&m.at("home/Downloads/browser.exe"), false, false), Err(Refusal::System));
    assert!(places.pick(&m.at("home/Downloads/a.txt"), false, false).is_ok());
    assert!(places.pick(&m.at("home/Downloads"), true, false).is_ok());
}

#[cfg(windows)]
#[test]
fn network_and_device_paths_are_refused_without_touching_them() {
    let places = Places::default();
    assert_eq!(places.pick(Path::new(r"\\server\share\a.txt"), false, false), Err(Refusal::Network));
    assert_eq!(places.pick(Path::new(r"\\?\UNC\server\share"), true, false), Err(Refusal::Network));
    assert_eq!(places.pick(Path::new(r"\\.\pipe\x"), false, false), Err(Refusal::Device));
}

#[test]
fn walking_stays_inside_and_hides_what_is_refused() {
    let m = Machine::new("walk");
    let places = m.places();
    let home = places.pick(&m.at("home"), true, false).unwrap();
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let listed: Vec<_> = places.list(&home).unwrap().into_iter().map(|e| (e.name, e.directory)).collect();
    assert_eq!(listed, [("Documents".to_string(), true), ("loose.txt".to_string(), false), ("project".to_string(), true)]);
    assert!(places.resolve(&home, &names(&["project", "sub", ".env"]), false).is_ok(), "un punto mas abajo si se da");
    for refused in [&[".ssh"][..], &[".ssh", "id"], &[".SSH", "id"], &["AppData"], &["Documents", "PowerShell"]] {
        assert_eq!(places.resolve(&home, &names(refused), refused.len() == 1), Err(WalkError::Refused), "{refused:?}");
    }
    assert_eq!(places.resolve(&home, &names(&["project"]), false), Err(WalkError::TypeMismatch));
    assert_eq!(places.resolve(&home, &names(&["loose.txt"]), true), Err(WalkError::TypeMismatch));
    assert_eq!(places.resolve(&home, &names(&["loose.txt", "x"]), false), Err(WalkError::NotFound));
    assert_eq!(places.resolve(&home, &names(&["nothing"]), false), Err(WalkError::NotFound));
    for bad in ["..", ".", "", "a/b", "a\\b", "c:", "NUL", "con.txt", "com1", "a.", "a ", "x\u{1}"] {
        assert!(!valid_name(bad), "{bad:?}");
        assert_eq!(places.resolve(&home, &names(&["project", bad]), false), Err(WalkError::Name), "{bad:?}");
    }
    for good in ["a", ".env", "com0", "console", "null.txt", "a b", "ñandú.txt"] {
        assert!(valid_name(good), "{good:?}");
    }
    let project = places.resolve(&home, &names(&["project"]), true).unwrap();
    assert_eq!(relative(&home, &project), Some(names(&["project"])));
    assert_eq!(relative(&project, &project), Some(Vec::new()));
    assert_eq!(relative(&project, &home), None);
}

/// Un enlace (o una union, que no pide permisos para crearse) no se sigue.
#[cfg(windows)]
#[test]
fn a_junction_inside_the_picked_folder_leads_nowhere() {
    let m = Machine::new("junction");
    let places = m.places();
    let (link, target) = (m.at("home/project/link"), m.at("home/.ssh"));
    let plain = |p: &Path| p.to_string_lossy().trim_start_matches(r"\\?\").to_string();
    #[allow(clippy::disallowed_methods, reason = "prueba: mklink crea la union; no hay renderer que herede nada")]
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain(&link), &plain(&target)]).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    let project = places.pick(&m.at("home/project"), true, false).unwrap();
    let listed: Vec<_> = places.list(&project).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(listed, ["a.txt", "sub"]);
    let names = ["link".to_string(), "id".to_string()];
    assert_eq!(places.resolve(&project, &names[..1], true), Err(WalkError::NotFound));
    assert_eq!(places.resolve(&project, &names, false), Err(WalkError::NotFound));
    // Elegida ella, se resuelve y cae en lo vetado.
    assert_eq!(places.pick(&link, true, false), Err(Refusal::Credentials));
    std::fs::remove_dir(&link).unwrap();
}
