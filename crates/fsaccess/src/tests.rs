use super::*;
#[cfg(unix)]
use crate::places::Key;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Una carpeta propia con un equipo inventado dentro: `home` es la del usuario.
struct Machine {
    root: PathBuf,
}

impl Machine {
    fn new(name: &str) -> Machine {
        let root = std::env::temp_dir().join(format!("sillar-fsaccess-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in [
            "home/.ssh",
            // La misma que la anterior donde las mayusculas no cuentan.
            "home/.SSH",
            "home/project/sub",
            "home/Documents/PowerShell",
            "home/Documents/notes",
            "home/AppData/Local",
            "home/bin",
            "win",
            "browser",
            "moved/PowerShell",
            "moved/notes",
        ] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "home/.ssh/id",
            "home/.SSH/id",
            "home/.npmrc",
            "home/project/a.txt",
            "home/project/sub/.env",
            "home/loose.txt",
            "win/system.ini",
            "browser/cookies",
        ] {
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
        Places::from_env(var, &[self.root.join("browser")], &[self.root.join("moved")])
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
    let pick = |path: &str, directory| places.pick(&m.at(path), directory).err();
    for (path, directory) in [("home/.ssh", true), ("home/.ssh/id", false), ("home/.npmrc", false), ("home/bin", true), ("home/Documents/PowerShell", true)] {
        assert_eq!(pick(path, directory), Some(Refusal::Credentials), "{path}");
    }
    for (path, directory) in [("win", true), ("win/system.ini", false), ("home/AppData/Local", true), ("browser/cookies", false)] {
        assert_eq!(pick(path, directory), Some(Refusal::System), "{path}");
    }
    // Las mayusculas no esquivan el veto.
    assert!(places.pick(&m.at("HOME/.SSH"), true).is_err());
    assert_eq!(pick("home/project", true), None);
    assert_eq!(pick("home/Documents/notes", true), None);
    assert_eq!(pick("home/loose.txt", false), None);
    for whole in ["home", "home/Documents"] {
        assert_eq!(pick(whole, true), Some(Refusal::WholeFolder), "{whole}");
    }
    assert_eq!(places.pick(&m.root, true), Err(Refusal::WholeFolder), "contiene la del usuario");
    // Una carpeta del usuario movida fuera de la suya, segun el sistema.
    assert_eq!((pick("moved", true), pick("moved/notes", true)), (Some(Refusal::WholeFolder), None));
    assert_eq!(pick("moved/PowerShell", true), Some(Refusal::System));
    assert_eq!(pick("home/loose.txt", true), Some(Refusal::NotFound), "no es una carpeta");
    assert_eq!(pick("home/gone", false), Some(Refusal::NotFound));
    // La raiz de la unidad (`C:\`, dos componentes) o la del sistema (`/`, uno).
    let drive: PathBuf = m.root.components().take(if cfg!(windows) { 2 } else { 1 }).collect();
    assert_eq!(places.pick(&drive, true), Err(Refusal::DriveRoot));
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
    let places = Places::from_env(var, &[m.at("home/Downloads/browser.exe"), m.at("home/Downloads")], &[]);
    assert_eq!(places.pick(&m.at("home/Downloads/browser.exe"), false), Err(Refusal::System));
    assert!(places.pick(&m.at("home/Downloads/a.txt"), false).is_ok());
    assert_eq!(places.pick(&m.at("home/Downloads"), true), Err(Refusal::WholeFolder), "entera no, pero no por el programa");
}

#[cfg(windows)]
#[test]
fn network_and_device_paths_are_refused_without_touching_them() {
    let places = Places::default();
    assert_eq!(places.pick(Path::new(r"\\server\share\a.txt"), false), Err(Refusal::Network));
    assert_eq!(places.pick(Path::new(r"\\?\UNC\server\share"), true), Err(Refusal::Network));
    assert_eq!(places.pick(Path::new(r"\\.\pipe\x"), false), Err(Refusal::Device));
    assert_eq!(places.pick_save(Path::new(r"\\server\share\a.txt")), Err(Refusal::Network));
}

#[test]
fn walking_stays_inside_and_hides_what_is_refused() {
    let m = Machine::new("walk");
    let places = m.places();
    // La carpeta del usuario no se elige entera; aqui se recorre como si lo fuera.
    let home = m.at("home");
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
    let refused = [
        "..",
        ".",
        "",
        "..a",
        "a/b",
        "a\\b",
        "c:",
        "NUL",
        "con.txt",
        "com1",
        "clock$",
        "a.",
        "a ",
        " a",
        "~a",
        "a~",
        "x\u{1}",
        "exe\u{202e}txt.a",
        "x.dll",
        "x.LNK",
        "a.Ini",
        "a.url",
        "a.cfg",
        "a.scf",
        "a.manifest",
        "a.{645ff040-5081-101b-9f08-00aa002f954e}",
        "desktop.ini",
        "Thumbs.db",
    ];
    for bad in refused {
        assert!(!valid_name(bad), "{bad:?}");
        assert_eq!(places.resolve(&home, &names(&["project", bad]), false), Err(WalkError::Name), "{bad:?}");
    }
    for good in ["a", ".env", "com0", "console", "null.txt", "a b", "ñandú.txt", ".gitignore", "a.exe", "a.local"] {
        assert!(valid_name(good), "{good:?}");
    }
    for read_only in ["a.local", "a.SCR", "a.pif", "a.website", "a.search-ms", "a.library-ms", "a.theme", "AUTORUN.INF"] {
        assert!(!writable_name(read_only), "{read_only}");
    }
    for good in ["a.txt", "a.exe", ".env", "theme.css"] {
        assert!(writable_name(good), "{good}");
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
    let project = places.pick(&m.at("home/project"), true).unwrap();
    let listed: Vec<_> = places.list(&project).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(listed, ["a.txt", "sub"]);
    let names = ["link".to_string(), "id".to_string()];
    assert_eq!(places.resolve(&project, &names[..1], true), Err(WalkError::NotFound));
    assert_eq!(places.resolve(&project, &names, false), Err(WalkError::NotFound));
    // Elegida ella, se resuelve y cae en lo vetado.
    assert_eq!(places.pick(&link, true), Err(Refusal::Credentials));
    // Borrar la carpeta que la contiene quita el enlace sin mirar ni tocar adonde lleva.
    assert_eq!(places.removable(&project, true), Ok(()));
    std::fs::remove_dir_all(&project).unwrap();
    assert!(m.at("home/.ssh/id").exists());
}

/// Un archivo suelto se lee se llame como se llame: lo eligio el usuario.
#[test]
fn a_picked_file_of_a_refused_type_is_read_but_not_written() {
    let m = Machine::new("picked");
    let places = m.places();
    std::fs::write(m.at("home/project/a.ini"), "x").unwrap();
    let picked = places.pick(&m.at("home/project/a.ini"), false).unwrap();
    assert_eq!(places.resolve(&picked, &[], false), Ok(picked.clone()));
    assert_eq!(places.resolve(&picked, &[], true), Err(WalkError::TypeMismatch));
    assert_eq!(places.writable(&picked, false), Err(Refusal::FileType));
}

#[test]
fn saving_is_only_for_files_that_can_be_changed() {
    let m = Machine::new("save");
    let places = m.places();
    let save = |path: &str| places.pick_save(&m.at(path));
    assert_eq!(save("home/project/new.txt"), Ok(m.at("home/project/new.txt")));
    // Donde las mayusculas no cuentan es el que ya hay, con su nombre; donde cuentan, otro.
    let one_file = m.at("home/project/A.TXT").exists();
    let saved = if one_file { "home/project/a.txt" } else { "home/project/A.TXT" };
    assert_eq!(save("home/project/A.TXT"), Ok(m.at(saved)), "lo que hay, con su nombre");
    assert_eq!(save("home/Documents/loose.txt"), Ok(m.at("home/Documents/loose.txt")), "suelto en una carpeta comun");
    for (path, why) in [
        ("home/.profile", Refusal::Credentials),
        ("home/.ssh/authorized_keys", Refusal::Credentials),
        ("win/new.txt", Refusal::System),
        ("browser/new.txt", Refusal::System),
        ("home/project/a.lnk", Refusal::FileType),
        ("home/project/a.scr", Refusal::FileType),
        ("home/project/sub", Refusal::NotFound),
        ("home/gone/a.txt", Refusal::NotFound),
    ] {
        assert_eq!(save(path), Err(why), "{path}");
    }
}

#[test]
fn what_git_and_the_others_run_is_not_written() {
    let m = Machine::new("vcs");
    let places = m.places();
    for dir in [".git/objects/info", ".git/hooks", ".git/refs/heads", ".hg", "nested/.jj"] {
        std::fs::create_dir_all(m.at("home/project").join(dir)).unwrap();
    }
    std::fs::write(m.at("home/project/.git/config"), "x").unwrap();
    let check = |path: &str, directory| places.writable(&m.at("home/project").join(path), directory);
    for allowed in [".git/index", ".git/HEAD.lock", ".git/objects/ab/cd", ".git/refs/heads/main", ".git/logs/HEAD", ".gitignore", ".github/x.yml", "a.git/b"] {
        assert_eq!(check(allowed, false), Ok(()), "{allowed}");
    }
    assert_eq!(check(".git/objects", true), Ok(()));
    for refused in [
        ".git",
        ".GIT/config",
        ".git/config",
        ".git/hooks/pre-commit",
        ".git/objects/info/alternates",
        ".git/objects",
        ".git/refs/.git/x",
        ".git/new",
        ".hg/hgrc",
        "nested/.jj/x",
    ] {
        assert_eq!(check(refused, false), Err(Refusal::Repository), "{refused}");
    }
    for refused in [".git", ".git/hooks", ".git/index", ".hg"] {
        assert_eq!(check(refused, true), Err(Refusal::Repository), "{refused}");
    }
    // Ni por un nombre pedido, ni borrando lo que lo contiene.
    let git = places.resolve(&m.at("home/project"), &[".git".to_string()], true).unwrap();
    assert_eq!(places.child(&git, "config", false), Err(WalkError::Refused));
    assert_eq!(places.child(&git, "x.dll", false), Err(WalkError::Name));
    assert_eq!(places.child(&m.at("home/project"), "sub", false), Err(WalkError::TypeMismatch));
    assert_eq!(places.child(&m.at("home/project"), "new", true), Ok(m.at("home/project/new")));
    assert_eq!(places.removable(&m.at("home/project"), true), Err(WalkError::Refused));
    assert_eq!(places.removable(&m.at("home/project/sub"), false), Err(WalkError::NotEmpty));
    assert_eq!(places.removable(&m.at("home/project/sub"), true), Ok(()));
    assert_eq!(places.removable(&m.at("home/project/a.txt"), false), Ok(()));
}

/// Lo del sistema no se da: ni nombrado, ni por un enlace, ni subiendo con `..`.
#[cfg(unix)]
#[test]
fn the_system_is_not_given_however_it_is_reached() {
    use std::os::unix::fs::symlink;
    let m = Machine::new("system");
    let places = m.places();
    for dir in ["/etc", "/usr", "/usr/share", "/proc", "/proc/self", "/sys", "/dev", "/boot", "/lib", "/var/lib", "/var/log", "/run", "/opt", "/bin"] {
        if Path::new(dir).is_dir() {
            assert_eq!(places.pick(Path::new(dir), true), Err(Refusal::System), "{dir}");
        }
    }
    for file in ["/etc/passwd", "/proc/self/environ", "/usr/bin/env"] {
        assert_eq!(places.pick(Path::new(file), false), Err(Refusal::System), "{file}");
    }
    assert_eq!(places.pick(Path::new("/dev/null"), false), Err(Refusal::System));
    assert_eq!(places.pick_save(Path::new("/etc/sillar-nuevo")), Err(Refusal::System));
    // `/proc/self/root` es `/`, y `/proc/self/cwd` es donde este de verdad.
    assert_eq!(places.pick(Path::new("/proc/self/root"), true), Err(Refusal::DriveRoot));
    assert_eq!(places.pick(Path::new("/proc/self/root/etc/passwd"), false), Err(Refusal::System));
    for (link, target) in [("etc", PathBuf::from("/etc")), ("keys", m.at("home/.ssh")), ("up", PathBuf::from(".."))] {
        symlink(target, m.at("home/project").join(link)).unwrap();
    }
    assert_eq!(places.pick(&m.at("home/project/etc"), true), Err(Refusal::System));
    assert_eq!(places.pick(&m.at("home/project/etc/passwd"), false), Err(Refusal::System));
    assert_eq!(places.pick(&m.at("home/project/keys/id"), false), Err(Refusal::Credentials));
    assert_eq!(places.pick(&m.at("home/project/up"), true), Err(Refusal::WholeFolder), "la del usuario");
    // Con `..` no se acepta, vaya donde vaya: el selector no los da.
    assert_eq!(places.pick(&m.at("home/project/../.ssh"), true), Err(Refusal::Device));
    assert_eq!(places.pick(&m.at("home/project/sub/../../project/a.txt"), false), Err(Refusal::Device));
    assert!(places.pick_save(&m.at("home/project/../.ssh/authorized_keys")).is_err());
    assert!(places.pick_save(&m.at("home/project/keys/authorized_keys")).is_err());
    assert_eq!(places.pick_save(&m.at("home/project/etc/x")), Err(Refusal::System));
}

/// Dentro de lo elegido no se sigue ningun enlace, tampoco uno a una carpeta que solo se distingue
/// en las mayusculas.
#[cfg(unix)]
#[test]
fn a_link_inside_the_picked_folder_leads_nowhere() {
    use std::os::unix::fs::symlink;
    let m = Machine::new("link");
    let places = m.places();
    std::fs::create_dir_all(m.at("home/Project")).unwrap();
    std::fs::write(m.at("home/Project/other"), "x").unwrap();
    for (link, target) in [("link", m.at("home/.ssh")), ("file", m.at("home/.ssh/id")), ("twin", m.at("home/Project"))] {
        symlink(target, m.at("home/project").join(link)).unwrap();
    }
    let project = places.pick(&m.at("home/project"), true).unwrap();
    let listed: Vec<_> = places.list(&project).unwrap().into_iter().map(|e| e.name).collect();
    assert_eq!(listed, ["a.txt", "sub"]);
    let names = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    for (path, directory) in [(&["link"][..], true), (&["link", "id"], false), (&["file"], false), (&["twin", "other"], false)] {
        assert_eq!(places.resolve(&project, &names(path), directory), Err(WalkError::NotFound), "{path:?}");
    }
    assert_eq!(places.child(&project, "file", false), Err(WalkError::NotFound), "no se escribe a traves de el");
    assert_eq!(relative(&project, &m.at("home/Project/other")), None, "otra carpeta");
    assert_eq!(places.removable(&project, true), Ok(()));
    std::fs::remove_dir_all(&project).unwrap();
    assert!(m.at("home/.ssh/id").exists() && m.at("home/Project/other").exists());
}

/// La carpeta del usuario bajo lo del sistema no la pierde, las de XDG puestas fuera de las de punto
/// tampoco se dan, y sin saber cual es no se da nada.
#[cfg(unix)]
#[test]
fn the_folder_of_the_user_and_those_of_xdg() {
    let m = Machine::new("xdg");
    let allows = |places: &Places, path: &str| places.allows(&Key::new(Path::new(path)).unwrap());
    let at = |home: &'static str| Places::from_env(move |n| (n == "HOME").then(|| home.into()), &[], &[]);
    let root = at("/root");
    assert_eq!(allows(&root, "/root/proyecto/a"), Ok(()));
    assert_eq!(allows(&root, "/root/.ssh/id"), Err(Refusal::Credentials));
    assert_eq!(allows(&root, "/etc/passwd"), Err(Refusal::System));
    assert_eq!(allows(&root, "/run/user/1000/bus"), Err(Refusal::System));
    assert_eq!(allows(&root, "/run/media/u/disco/a"), Ok(()));
    assert_eq!(allows(&at("/var/home/u"), "/var/home/u/a"), Ok(()));
    assert_eq!(allows(&at("/var/home/u"), "/var/home/u/snap/firefox"), Err(Refusal::Credentials));
    assert_eq!(allows(&at("/var/home/u"), "/var/lib/a"), Err(Refusal::System));
    assert_eq!(allows(&at("/etc"), "/etc/passwd"), Err(Refusal::System));
    for none in [Places::from_env(|_| None, &[], &[]), at("relativa")] {
        assert_eq!(allows(&none, "/tmp/a"), Err(Refusal::System));
    }
    let home = m.at("home");
    let config = m.at("home/project/sub");
    let var = |name: &str| match name {
        "HOME" => Some(home.clone().into()),
        "XDG_CONFIG_HOME" => Some(config.clone().into()),
        // Puesta en la del usuario no la veta entera, ni una relativa cuenta.
        "XDG_DATA_HOME" => Some(home.clone().into()),
        "XDG_STATE_HOME" => Some("project".into()),
        _ => None,
    };
    let places = Places::from_env(var, &[], &[]);
    assert_eq!(places.pick(&config, true), Err(Refusal::System));
    assert!(places.pick(&m.at("home/project/a.txt"), false).is_ok());
}
