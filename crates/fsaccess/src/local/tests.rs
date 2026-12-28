use super::*;
use std::ffi::OsString;

/// Una carpeta propia con las descargas, los documentos y la temporal de un usuario inventado.
struct Disk {
    root: PathBuf,
}

impl Disk {
    fn new(name: &str) -> Disk {
        let root = std::env::temp_dir().join(format!("sillar-local-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["home/Downloads/sub", "home/Documents", "home/AppData/Local/Temp/zip", "home/AppData/Local/app", "home/.ssh", "win"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        for file in [
            "home/loose.png",
            "home/.ssh/key.png",
            "home/Downloads/a.png",
            "home/Downloads/a.js",
            "home/Downloads/A.CSS",
            "home/Downloads/page.html",
            "home/Downloads/secret.txt",
            "home/Downloads/secret.json",
            "home/Downloads/export.data",
            "home/Downloads/sub/b.png",
            "home/Documents/secret.png",
            "home/Documents/secret.js",
            "home/AppData/Local/Temp/zip/z.png",
            "home/AppData/Local/app/c.png",
            "win/w.png",
        ] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        Disk { root: std::fs::canonicalize(root).unwrap() }
    }

    fn places(&self) -> Places {
        let root = self.root.clone();
        let var = move |name: &str| -> Option<OsString> {
            let under = |p: &str| Some(p.split('/').fold(root.clone(), |a, n| a.join(n)).into());
            match name {
                "USERPROFILE" => under("home"),
                "LOCALAPPDATA" => under("home/AppData/Local"),
                "TEMP" => under("home/AppData/Local/Temp"),
                "SystemRoot" => under("win"),
                _ => None,
            }
        };
        Places::from_env(var, &[], &[])
    }

    fn at(&self, path: &str) -> PathBuf {
        path.split('/').fold(self.root.clone(), |p, n| p.join(n))
    }

    /// Lo que un documento de `folder` obtiene al pedir `path` (relativa a `folder`).
    fn ask(&self, folder: &str, path: &str, kind: Kind) -> Result<(), WalkError> {
        let places = self.places();
        let shown = self.at(folder);
        let given = places.local_folder(&shown).map_err(|_| WalkError::NotReadable)?;
        let wanted = path.split('/').fold(shown.clone(), |p, n| p.join(n));
        places.local_file(&given, &shown, &wanted, kind, false).map(drop)
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn a_document_reads_its_folder_and_below_and_nothing_else() {
    let d = Disk::new("folder");
    let folder = "home/Downloads";
    for (path, kind) in [("a.png", Kind::Image), ("a.js", Kind::Script), ("A.CSS", Kind::Style), ("sub/b.png", Kind::Image), ("page.html", Kind::Document)] {
        assert_eq!(d.ask(folder, path, kind), Ok(()), "{path}");
    }
    // Fuera: por el nombre, con `..` o nombrando otra carpeta.
    for path in ["../Documents/secret.png", "sub/../../Documents/secret.png", "../../home/Documents/secret.png", ".."] {
        assert!(d.ask(folder, path, Kind::Image).is_err(), "{path}");
    }
    let places = d.places();
    let given = places.local_folder(&d.at(folder)).unwrap();
    for outside in [d.at("home/Documents/secret.png"), d.at("home/Downloadsx/a.png"), PathBuf::from("relativa.png")] {
        assert_eq!(places.local_file(&given, &d.at(folder), &outside, Kind::Image, false), Err(WalkError::Refused), "{outside:?}");
    }
}

/// En una carpeta cuyo nombre no es texto se lee como en otra; un nombre de debajo que no lo es no
/// se cambia por el archivo que si lo es.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_text_is_never_taken_for_one_that_is() {
    use std::os::unix::ffi::OsStrExt;
    let d = Disk::new("bytes");
    let shown = d.at("home").join(std::ffi::OsStr::from_bytes(b"d\xff"));
    std::fs::create_dir_all(&shown).unwrap();
    for name in ["i.png", "\u{fffd}.png"] {
        std::fs::write(shown.join(name), b"x").unwrap();
    }
    let places = d.places();
    let folder = places.local_folder(&shown).unwrap();
    let ask = |name: &[u8]| places.local_file(&folder, &shown, &shown.join(std::ffi::OsStr::from_bytes(name)), Kind::Image, false).map(drop);
    assert_eq!((ask(b"i.png"), ask("\u{fffd}.png".as_bytes()), ask(b"\xff.png")), (Ok(()), Ok(()), Err(WalkError::Refused)));
}

#[test]
fn only_what_is_used_as_what_is_asked() {
    let d = Disk::new("kinds");
    let folder = "home/Downloads";
    for file in ["secret.txt", "secret.json", "export.data", "page.html"] {
        for kind in [Kind::Script, Kind::Style, Kind::Image, Kind::Font, Kind::Media] {
            assert_eq!(d.ask(folder, file, kind), Err(WalkError::Refused), "{file} {kind:?}");
        }
    }
    assert_eq!(d.ask(folder, "a.js", Kind::Image), Err(WalkError::Refused));
    assert_eq!(d.ask(folder, "a.png", Kind::Script), Err(WalkError::Refused));
    // Una pestana o un marco si ensenan texto, que quien lo pide no puede leer.
    assert_eq!(d.ask(folder, "secret.txt", Kind::Document), Ok(()));
    assert_eq!(d.ask(folder, "export.data", Kind::Document), Err(WalkError::Refused));
}

#[test]
fn names_that_windows_reads_otherwise_are_refused() {
    let d = Disk::new("names");
    for path in ["a.png::$DATA", "a.png:otro", "CON", "NUL.png", "com1.png", "a.png.", "a.png ", "...", "a|.png"] {
        assert!(d.ask("home/Downloads", path, Kind::Image).is_err(), "{path}");
    }
    let places = d.places();
    let unc = places.local_folder(Path::new("\\\\servidor\\recurso\\carpeta"));
    if cfg!(windows) {
        assert_eq!(unc, Err(Refusal::Network));
        for device in ["\\\\.\\pipe\\x", "\\\\?\\Volume{0}\\x", "\\\\.\\C:\\x"] {
            assert_eq!(places.local_folder(Path::new(device)), Err(Refusal::Device), "{device}");
        }
    }
}

#[test]
fn the_root_of_the_user_gives_only_its_files_and_the_vetoes_stand() {
    let d = Disk::new("broad");
    assert_eq!(d.ask("home", "loose.png", Kind::Image), Ok(()));
    for path in ["Documents/secret.png", "Downloads/a.png", ".ssh/key.png"] {
        assert_eq!(d.ask("home", path, Kind::Image), Err(WalkError::Refused), "{path}");
    }
    let places = d.places();
    for folder in ["win", "home/AppData/Local/app", "home/AppData/Local", "home/.ssh"] {
        assert!(places.local_folder(&d.at(folder)).is_err(), "{folder}");
    }
    // La temporal: un comprimido abierto desde el explorador lee lo suyo.
    assert_eq!(d.ask("home/AppData/Local/Temp/zip", "z.png", Kind::Image), Ok(()));
    assert!(places.local_folder(&d.at("home/AppData/Local/Temp")).is_err(), "la temporal entera, no");
}

/// Una union (o un enlace) dentro de la carpeta no lleva a ninguna parte.
#[test]
fn a_junction_inside_the_folder_leads_nowhere() {
    let d = Disk::new("junction");
    let (link, target) = (d.at("home/Downloads/link"), d.at("home/Documents"));
    #[cfg(unix)]
    std::os::unix::fs::symlink(&target, &link).unwrap();
    #[cfg(windows)]
    {
        let plain = |p: &Path| p.to_string_lossy().trim_start_matches("\\\\?\\").to_string();
        #[allow(clippy::disallowed_methods, reason = "prueba: mklink crea la union; no hay renderer que herede nada")]
        let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain(&link), &plain(&target)]).output().unwrap();
        assert!(made.status.success(), "{made:?}");
    }
    assert!(link.join("secret.png").exists(), "la union lleva a los documentos");
    assert_eq!(d.ask("home/Downloads", "link/secret.png", Kind::Image), Err(WalkError::NotFound));
    let _ = std::fs::remove_dir(&link);
}

/// Lo que da «todo el disco» a un documento de `folder` que pide `wanted`; `own`: si las unidades
/// son de este equipo.
fn ask_disk(d: &Disk, places: &Places, folder: &str, wanted: &Path, kind: Kind, own: bool) -> Result<PathBuf, WalkError> {
    let shown = d.at(folder);
    let given = places.folder_of(&shown).unwrap();
    // Como llega de la URL: sin el prefijo `\\?\` de una ruta resuelta.
    let plain = |p: &Path| PathBuf::from(p.to_string_lossy().trim_start_matches("\\\\?\\"));
    places.disk_file(&given, &plain(&shown), &plain(wanted), kind, false, |_| own)
}

#[test]
fn with_the_whole_disk_a_document_reads_other_folders_but_not_the_browser_data() {
    let d = Disk::new("disk");
    std::fs::create_dir_all(d.at("home/AppData/Local/Sillar/Perfil")).unwrap();
    std::fs::write(d.at("home/AppData/Local/Sillar/Perfil/p.png"), "x").unwrap();
    std::fs::write(d.at("home/AppData/Local/Sillar/Perfil/p.js"), "x").unwrap();
    let places = d.places().with_data(&[d.at("home/AppData/Local/Sillar")]);
    let folder = "home/Downloads";
    for (path, kind) in [
        ("home/Downloads/a.png", Kind::Image),
        ("home/Downloads/sub/b.png", Kind::Image),
        ("home/Documents/secret.png", Kind::Image),
        ("home/Documents/secret.js", Kind::Script),
        ("home/loose.png", Kind::Image),
        // Tambien los sitios que sin el ajuste estan vetados.
        ("home/AppData/Local/app/c.png", Kind::Image),
        ("home/.ssh/key.png", Kind::Image),
        ("win/w.png", Kind::Image),
    ] {
        assert!(ask_disk(&d, &places, folder, &d.at(path), kind, true).is_ok(), "{path}");
    }
    // Los datos del navegador, nunca: ni por su nombre, ni con otras mayusculas, ni con `..`.
    // Con otras mayusculas, en Windows es el mismo archivo; en Linux, otro que no existe.
    let odd_case = if cfg!(windows) { WalkError::Refused } else { WalkError::NotFound };
    for (path, why) in [("home/AppData/Local/Sillar/Perfil/p.png", WalkError::Refused), ("home/APPDATA/local/SILLAR/perfil/p.png", odd_case)] {
        assert_eq!(ask_disk(&d, &places, folder, &d.at(path), Kind::Image, true), Err(why), "{path}");
    }
    assert_eq!(ask_disk(&d, &places, folder, &d.at("home/AppData/Local/Sillar/Perfil/p.js"), Kind::Script, true), Err(WalkError::Refused));
    // Tampoco desde un documento que este dentro de ellos, ni sin el ajuste.
    let inside = "home/AppData/Local/Sillar/Perfil";
    assert_eq!(ask_disk(&d, &places, inside, &d.at("home/AppData/Local/Sillar/Perfil/p.png"), Kind::Image, true), Err(WalkError::Refused));
    let shown = d.at(inside);
    let given = places.folder_of(&shown).unwrap();
    assert_eq!(places.local_file(&given, &shown, &shown.join("p.png"), Kind::Image, false), Err(WalkError::Refused));
    // Cada uso, con sus extensiones.
    for (path, kind) in [("home/Documents/secret.js", Kind::Image), ("home/Downloads/secret.txt", Kind::Script), ("home/Downloads/secret.json", Kind::Style)] {
        assert_eq!(ask_disk(&d, &places, folder, &d.at(path), kind, true), Err(WalkError::Refused), "{path}");
    }
    // La unidad del documento vale sin preguntar de que tipo es.
    assert!(ask_disk(&d, &places, folder, &d.at("home/Documents/secret.png"), Kind::Image, false).is_ok());
}

#[test]
fn the_whole_disk_still_refuses_network_devices_streams_and_links() {
    let d = Disk::new("diskno");
    let places = d.places();
    let folder = "home/Downloads";
    let docs = |p: &str| d.at("home/Documents").join(p);
    for name in ["secret.png::$DATA", "secret.png:otro", "secret.png.", "secret.png ", "CON", "NUL.png", "com1.png", "secret|.png", "..."] {
        assert!(ask_disk(&d, &places, folder, &docs(name), Kind::Image, true).is_err(), "{name}");
    }
    let shown = d.at(folder);
    let given = places.folder_of(&shown).unwrap();
    let asked = std::cell::Cell::new(0);
    let own = |_: &Path| {
        asked.set(asked.get() + 1);
        false
    };
    let mut refused = vec![PathBuf::from("relativa.png")];
    if cfg!(windows) {
        refused.extend(
            ["\\\\servidor\\recurso\\a.png", "\\\\127.0.0.1\\c$\\a.png", "\\\\.\\pipe\\x.png", "\\\\?\\Volume{0}\\x.png", "\\\\.\\C:\\x.png", "C:relativa.png"]
                .map(PathBuf::from),
        );
    }
    for path in &refused {
        assert_eq!(places.disk_file(&given, &shown, path, Kind::Image, false, own), Err(WalkError::Refused), "{path:?}");
    }
    assert_eq!(asked.get(), 0, "una ruta de red o de dispositivo no se pregunta siquiera");
    if cfg!(windows) {
        // Otra unidad que no sea un disco de este equipo (de red, extraible): ni se mira.
        let other = if d.root.to_string_lossy().contains("Z:") { "Y:\\a.png" } else { "Z:\\a.png" };
        assert_eq!(places.disk_file(&given, &shown, Path::new(other), Kind::Image, false, own), Err(WalkError::Refused));
        assert_eq!(asked.get(), 1);
    }
}

#[cfg(windows)]
#[test]
fn the_whole_disk_does_not_follow_junctions() {
    let d = Disk::new("diskjunction");
    let (link, target) = (d.at("home/enlace"), d.at("home/Documents"));
    let plain = |p: &Path| p.to_string_lossy().trim_start_matches("\\\\?\\").to_string();
    #[allow(clippy::disallowed_methods, reason = "prueba: mklink crea la union; no hay renderer que herede nada")]
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain(&link), &plain(&target)]).output().unwrap();
    assert!(made.status.success(), "{made:?}");
    let places = d.places();
    assert_eq!(ask_disk(&d, &places, "home/Downloads", &link.join("secret.png"), Kind::Image, true), Err(WalkError::NotFound));
    let _ = std::fs::remove_dir(&link);
}

/// Se nombre como se nombre, un archivo es el mismo y ningun otro da lo que da el; una carpeta,
/// un flujo o la red no son ninguno.
#[test]
fn a_document_is_recognized_by_its_real_path() {
    use super::storage_key;
    let d = Disk::new("identity");
    let plain = |p: &Path| PathBuf::from(p.to_string_lossy().trim_start_matches("\\\\?\\"));
    let downloads = plain(&d.at("home/Downloads"));
    std::fs::create_dir_all(downloads.join("sub")).unwrap();
    for name in ["c#1%25.html", "sub/page.html"] {
        std::fs::write(downloads.join(name), "x").unwrap();
    }
    let page = downloads.join("page.html");
    let key = storage_key(&page).expect("un archivo");
    assert!(key.starts_with("file://") && key.ends_with("/page.html") && !key.contains('\\'), "{key}");
    let odd = storage_key(&downloads.join("c#1%25.html")).expect("un archivo");
    assert!(odd.ends_with("/c%231%2525.html"), "{odd}");
    for other in [downloads.join("sub").join("page.html"), downloads.join("a.js"), downloads.join("c#1%25.html")] {
        assert!(storage_key(&other).is_some_and(|k| k != key), "{other:?}");
    }
    let mut none = vec![downloads.clone(), downloads.join("no-esta.html"), PathBuf::from("relativa.html")];
    // Con `..` no llega (la URL ya lo resolvio): si llegara, ninguno.
    none.push(downloads.join("sub").join("..").join("page.html"));
    if cfg!(windows) {
        assert_eq!(storage_key(&downloads.join("PAGE.HTML")), Some(key.clone()), "mayusculas");
        none.extend(["\\\\servidor\\recurso\\a.html", "\\\\.\\pipe\\x", "\\\\127.0.0.1\\c$\\a.html"].map(PathBuf::from));
        none.push(PathBuf::from(format!("{}::$DATA", page.display())));
    }
    for path in none {
        assert_eq!(storage_key(&path), None, "{path:?}");
    }
    // La de una ruta que no es texto no existe: no se puede confundir con otra.
    #[cfg(windows)]
    {
        use super::key_of;
        use std::os::windows::ffi::OsStringExt;
        let odd = std::ffi::OsString::from_wide(&[u16::from(b'C'), u16::from(b':'), 0x5C, 0xD800]);
        assert_eq!(key_of(Path::new(&odd)), None);
    }
}

/// Un archivo que es un enlace a otra carpeta no esta donde se nombra; uno que apunta a su vecino,
/// o que esta bajo una carpeta enlazada, si. Windows no deja crear enlaces a archivos sin permiso.
#[cfg(unix)]
#[test]
fn a_link_to_another_folder_does_not_live_where_it_is_named() {
    use std::os::unix::fs::symlink;
    let d = Disk::new("enlazado");
    symlink(d.at("home/Documents/secret.js"), d.at("home/Downloads/fuera.js")).unwrap();
    symlink(d.at("home/Downloads/a.js"), d.at("home/Downloads/vecino.js")).unwrap();
    symlink(d.at("home/Documents"), d.at("home/Downloads/carpeta")).unwrap();
    assert!(!lives_where_named(&d.at("home/Downloads/fuera.js")));
    for here in ["home/Downloads/a.js", "home/Downloads/vecino.js", "home/Downloads/carpeta/secret.js"] {
        assert!(lives_where_named(&d.at(here)), "{here}");
    }
    assert!(!lives_where_named(&d.at("home/Downloads/no.js")));
}
