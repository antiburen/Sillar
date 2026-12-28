//! Todo en carpetas temporales y con un registro en memoria: nada del equipo se toca.

use super::*;
use crate::install::{ASIDE, LINK_NAME, TEXTS_MARK, appended};
use crate::plan::{Data, LIST_NAME, UNINSTALL_KEY, keys_to_delete, registration};
use sillar_strings as s;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Fake {
    values: BTreeMap<(String, String), Data>,
    notified: usize,
    /// Cuantas veces seguidas contesta que Sillar esta abierto.
    open: std::cell::Cell<usize>,
    profile_busy: bool,
    /// Escrituras que salen bien antes de que una falle.
    writes_left: Option<usize>,
}

impl Fake {
    fn write(&mut self) -> io::Result<()> {
        match &mut self.writes_left {
            Some(0) => Err(io::Error::other("fallo provocado")),
            Some(n) => {
                *n -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }
    fn get(&self, key: &str, name: &str) -> Option<&str> {
        match self.values.get(&(key.into(), name.into())) {
            Some(Data::Text(t)) => Some(t),
            _ => None,
        }
    }
}

impl System for Fake {
    fn set_string(&mut self, key: &str, name: &str, value: &str) -> io::Result<()> {
        self.write()?;
        self.values.insert((key.into(), name.into()), Data::Text(value.into()));
        Ok(())
    }
    fn set_dword(&mut self, key: &str, name: &str, value: u32) -> io::Result<()> {
        self.write()?;
        self.values.insert((key.into(), name.into()), Data::Number(value));
        Ok(())
    }
    fn string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
        Ok(self.get(key, name).map(String::from))
    }
    fn delete_value(&mut self, key: &str, name: &str) -> io::Result<()> {
        self.values.remove(&(key.into(), name.into()));
        Ok(())
    }
    fn delete_key(&mut self, key: &str) -> io::Result<()> {
        if self.values.keys().any(|(k, _)| k.strip_prefix(key).is_some_and(|r| r.starts_with('\\'))) {
            return Err(io::Error::other("tiene subclaves"));
        }
        self.values.retain(|(k, _), _| k != key);
        Ok(())
    }
    fn create_shortcut(&mut self, link: &Path, target: &Path, _: &str) -> io::Result<()> {
        self.write()?;
        fs::write(link, target.display().to_string())
    }
    fn associations_changed(&mut self) {
        self.notified += 1;
    }
    fn running(&self, _: &Path) -> bool {
        let left = self.open.get();
        self.open.set(left.saturating_sub(1));
        left > 0
    }
    fn profile_in_use(&self, _: &Path) -> bool {
        self.profile_busy
    }
}

/// Contesta lo que se le diga (y, agotado, lo de por omision) y apunta lo que se le dijo.
#[derive(Default)]
struct Answers {
    replies: Vec<bool>,
    said: Vec<(String, bool)>,
}

impl Ui for Answers {
    fn confirm(&mut self, text: &str, default_yes: bool) -> bool {
        self.said.push((text.into(), default_yes));
        if self.replies.is_empty() { default_yes } else { self.replies.remove(0) }
    }
    fn retry(&mut self, text: &str) -> bool {
        self.confirm(text, false)
    }
    fn info(&mut self, text: &str) {
        self.said.push((text.into(), false));
    }
    fn error(&mut self, text: &str) {
        self.said.push((text.into(), false));
    }
}

/// Un equipo de mentira: una carpeta temporal con la descarga, los programas, el menu, el escritorio y el perfil.
struct Machine {
    root: PathBuf,
    paths: Paths,
    sys: Fake,
}

impl Drop for Machine {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn machine() -> Machine {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("sillar-setup-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    for folder in ["descargas", "programas", "inicio", "escritorio", "temp", "datos"] {
        fs::create_dir_all(root.join(folder)).unwrap();
    }
    let paths = Paths {
        install: root.join("programas").join("Sillar"),
        start_menu: root.join("inicio"),
        desktop: root.join("escritorio"),
        temp: root.join("temp"),
        profile: Some(root.join("datos").join("Sillar").join("Perfil")),
        updates: Some(root.join("datos").join("Sillar").join("Actualizaciones")),
    };
    Machine { root, paths, sys: Fake::default() }
}

impl Machine {
    fn download(&self, version: &str) -> Package {
        let exe = self.root.join("descargas").join("sillar-setup.exe");
        fs::write(&exe, format!("programa {version}")).unwrap();
        fs::write(exe.with_file_name("LICENSE"), "licencia").unwrap();
        fs::write(exe.with_file_name("THIRD-PARTY-NOTICES.txt"), "avisos").unwrap();
        Package { exe, version: version.into() }
    }
    fn installed(&self, version: &str) -> Package {
        Package { exe: self.paths.exe(), version: version.into() }
    }
    fn run(&mut self, package: &Package, opts: &Options, ui: &mut Answers) -> Exit {
        let run = if opts.action == Action::Install { install } else { uninstall };
        run(&mut self.sys, ui, &self.paths, package, opts)
    }
    /// En silencio, que no puede decir nada.
    fn quiet(&mut self, package: &Package, args: &[&str]) -> Exit {
        let args: Vec<String> = args.iter().chain(&["--silent"]).map(|a| a.to_string()).collect();
        let opts = parse(&args, &package.exe).unwrap().unwrap();
        let mut ui = Answers::default();
        let exit = self.run(package, &opts, &mut ui);
        assert!(ui.said.is_empty(), "{:?}", ui.said);
        exit
    }
    fn program(&self) -> String {
        fs::read_to_string(self.paths.exe()).unwrap()
    }
    fn link(&self, folder: &Path) -> bool {
        folder.join(LINK_NAME).is_file()
    }
    fn profile(&self) -> PathBuf {
        let dir = self.paths.profile.clone().unwrap();
        fs::create_dir_all(dir.join("red")).unwrap();
        fs::write(dir.join("ajustes.bin"), "a").unwrap();
        fs::write(dir.join("red").join("cache"), "c").unwrap();
        dir
    }
    /// Todo lo que hay, para ver que algo no ha cambiado.
    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut pending = vec![self.root.clone()];
        while let Some(dir) = pending.pop() {
            for e in fs::read_dir(dir).unwrap().flatten() {
                if e.file_type().unwrap().is_dir() {
                    out.insert(e.path(), Vec::new());
                    pending.push(e.path());
                } else {
                    out.insert(e.path(), fs::read(e.path()).unwrap_or_default());
                }
            }
        }
        out
    }
}

/// Una union de carpetas, que no pide permisos (un enlace simbolico si).
fn junction(link: &Path, target: &Path) {
    #[allow(clippy::disallowed_methods)] // en una prueba sin procesos aislados
    let made = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).output().unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[test]
fn only_the_first_argument_or_the_file_name_ask_for_setup() {
    let of = |args: &[&str], exe: &str| parse(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), Path::new(exe));
    let browser = "C:\\p\\sillar.exe";
    for args in [&[][..], &["http://a.example/"], &["--incognito"], &["--single-argument", "--uninstall"], &["x", "--install"], &["--silent"]] {
        assert_eq!(of(args, browser), None, "{args:?}");
    }
    assert_eq!(of(&["--install"], browser), Some(Ok(Options::default())));
    let all = of(&["--uninstall", "--silent", "--delete-profile"], browser).unwrap().unwrap();
    assert_eq!(all, Options { action: Action::Uninstall, silent: true, delete_profile: true, ..Default::default() });
    for wrong in [&["--install", "--delete-profile"][..], &["--uninstall", "--desktop-shortcut"], &["--install", "http://a.example/"]] {
        assert!(of(wrong, browser).unwrap().is_err(), "{wrong:?}");
    }
    for name in ["C:\\d\\sillar-setup.exe", "C:\\d\\Sillar-Setup-v1-windows-x64 (1).exe"] {
        assert_eq!(of(&[], name), Some(Ok(Options::default())), "{name}");
        assert!(of(&["--silent", "--desktop-shortcut", "--lang=en"], name).unwrap().unwrap().desktop_shortcut);
        assert_eq!(of(&["--single-argument", "x"], name), None);
        assert!(of(&["--silent", "x"], name).unwrap().is_err());
    }
}

#[test]
fn a_fresh_install_puts_the_program_the_shortcut_and_the_registry() {
    let mut m = machine();
    let package = m.download("1.0.0");
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    assert_eq!(m.program(), "programa 1.0.0");
    assert_eq!(fs::read_to_string(m.paths.install.join("LICENSE")).unwrap(), "licencia");
    assert_eq!(fs::read_to_string(m.paths.install.join("THIRD-PARTY-NOTICES.txt")).unwrap(), "avisos");
    assert!(m.link(&m.paths.start_menu) && !m.link(&m.paths.desktop));
    let exe = m.paths.exe().display().to_string();
    let command = format!("\"{exe}\" --single-argument \"%1\"");
    for class in ["SillarHTML", "SillarPDF", "SillarURL"] {
        assert_eq!(m.sys.get(&format!(r"Software\Classes\{class}\shell\open\command"), ""), Some(command.as_str()), "{class}");
    }
    let capabilities = r"Software\Clients\StartMenuInternet\Sillar\Capabilities";
    assert_eq!(m.sys.get(r"Software\RegisteredApplications", "Sillar"), Some(capabilities));
    assert_eq!(m.sys.get(&format!(r"{capabilities}\URLAssociations"), "https"), Some("SillarURL"));
    assert_eq!(m.sys.get(&format!(r"{capabilities}\FileAssociations"), ".pdf"), Some("SillarPDF"));
    assert_eq!(m.sys.get(UNINSTALL_KEY, "DisplayVersion"), Some("1.0.0"));
    assert_eq!(m.sys.get(UNINSTALL_KEY, "UninstallString"), Some(format!("\"{exe}\" --uninstall").as_str()));
    // Nunca se intenta quedar como predeterminado.
    assert!(!m.sys.values.keys().any(|(k, _)| k.contains("UserChoice") || k.ends_with(r"\.html") || k.ends_with(r"\http")));
    assert_eq!(m.sys.notified, 1);
    assert!(!m.paths.profile.clone().unwrap().exists(), "el perfil no es cosa de la instalacion");
    let leftovers: Vec<_> = fs::read_dir(&m.paths.install).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(leftovers.len(), 4, "{leftovers:?}");
}

#[test]
fn the_user_is_asked_and_can_say_no() {
    let mut m = machine();
    let package = m.download("1.0.0");
    let before = m.snapshot();
    let mut ui = Answers { replies: vec![false], ..Default::default() };
    assert_eq!(m.run(&package, &Options::default(), &mut ui), Exit::Cancelled);
    assert!(m.snapshot() == before && m.sys.values.is_empty());
    let mut ui = Answers { replies: vec![true, true], ..Default::default() };
    assert_eq!(m.run(&package, &Options::default(), &mut ui), Exit::Done);
    assert!(m.link(&m.paths.desktop));
    let folder = m.paths.install.display().to_string();
    assert_eq!(ui.said[0], (s::setup_install("1.0.0", &folder), true));
    assert_eq!(ui.said[1], (s::SETUP_DESKTOP.to_string(), false), "el escritorio, solo si se marca");
    assert_eq!(ui.said[2].0, s::SETUP_INSTALLED.to_string());
}

#[test]
fn an_update_keeps_the_choices_and_the_profile() {
    let mut m = machine();
    let profile = m.profile();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install", "--desktop-shortcut"]), Exit::Done);
    let mut ui = Answers::default();
    assert_eq!(m.run(&m.download("1.1.0"), &Options::default(), &mut ui), Exit::Done);
    assert_eq!(ui.said, [(s::setup_update("1.0.0", "1.1.0"), true), (s::SETUP_UPDATED.to_string(), false)]);
    assert_eq!(m.program(), "programa 1.1.0");
    assert_eq!(m.sys.get(UNINSTALL_KEY, "DisplayVersion"), Some("1.1.0"));
    assert!(m.link(&m.paths.desktop));
    // Quien quito el del escritorio no lo quiere de vuelta.
    fs::remove_file(m.paths.desktop.join(LINK_NAME)).unwrap();
    assert_eq!(m.quiet(&m.download("1.2.0"), &["--install"]), Exit::Done);
    assert!(!m.link(&m.paths.desktop) && m.link(&m.paths.start_menu));
    assert_eq!(fs::read_to_string(profile.join("ajustes.bin")).unwrap(), "a");
    // Lanzado desde el instalado, lo repara sin copiarse sobre si mismo.
    fs::remove_file(m.paths.start_menu.join(LINK_NAME)).unwrap();
    assert_eq!(m.quiet(&m.installed("1.2.0"), &["--install"]), Exit::Done);
    assert!(m.link(&m.paths.start_menu));
    assert_eq!(m.program(), "programa 1.2.0");
    assert_eq!(fs::read_to_string(m.paths.install.join("LICENSE")).unwrap(), "licencia");
}

#[test]
fn the_same_version_is_offered_again_and_a_stray_license_is_not_taken() {
    let mut m = machine();
    let package = m.download("1.0.0");
    fs::remove_file(package.exe.with_file_name("THIRD-PARTY-NOTICES.txt")).unwrap();
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    assert!(!m.paths.install.join("LICENSE").exists(), "sin los avisos, ese LICENSE puede no ser el nuestro");
    let mut ui = Answers::default();
    assert_eq!(m.run(&package, &Options::default(), &mut ui), Exit::Done);
    assert_eq!(ui.said[0], (s::setup_reinstall("1.0.0"), true));
    assert_eq!(m.program(), "programa 1.0.0");
}

#[test]
fn an_older_version_is_not_installed_over_a_newer_one_without_asking() {
    let mut m = machine();
    assert_eq!(m.quiet(&m.download("1.10.0"), &["--install"]), Exit::Done);
    let old = m.download("1.9.0");
    assert_eq!(m.quiet(&old, &["--install"]), Exit::Newer);
    let mut ui = Answers::default();
    assert_eq!(m.run(&old, &Options::default(), &mut ui), Exit::Cancelled);
    assert_eq!(ui.said, [(s::setup_downgrade("1.10.0", "1.9.0"), false)]);
    assert_eq!(m.program(), "programa 1.10.0");
    assert_eq!(m.quiet(&old, &["--install", "--allow-downgrade"]), Exit::Done);
    assert_eq!(m.program(), "programa 1.9.0");
}

#[test]
fn an_open_sillar_is_not_closed_nor_replaced() {
    let mut m = machine();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install"]), Exit::Done);
    let (next, before) = (m.download("2.0.0"), m.sys.values.clone());
    for action in ["--install", "--uninstall"] {
        m.sys.open.set(1);
        assert_eq!(m.quiet(&next, &[action]), Exit::Running, "{action}");
        assert_eq!((m.program().as_str(), &m.sys.values), ("programa 1.0.0", &before), "{action}");
    }
    // Un programa en marcha no deja que se escriba en el, aunque no tenga ventanas.
    let held = OpenOptions::new().read(true).share_mode(1).open(m.paths.exe()).unwrap();
    assert_eq!(m.quiet(&next, &["--install"]), Exit::Running);
    assert_eq!(m.quiet(&next, &["--uninstall"]), Exit::Running);
    drop(held);
    assert_eq!(m.program(), "programa 1.0.0");
    // Con la ventana: se avisa, y al reintentar ya cerrado sigue.
    m.sys.open.set(1);
    let mut ui = Answers { replies: vec![true, true], ..Default::default() };
    assert_eq!(m.run(&next, &Options::default(), &mut ui), Exit::Done);
    assert_eq!(ui.said[1].0, s::SETUP_OPEN.to_string());
    assert_eq!(m.program(), "programa 2.0.0");
}

#[test]
fn a_fresh_install_that_fails_at_any_write_leaves_nothing() {
    for writes in 0.. {
        let mut m = machine();
        let package = m.download("1.0.0");
        let before = m.snapshot();
        m.sys.writes_left = Some(writes);
        let exit = m.quiet(&package, &["--install", "--desktop-shortcut"]);
        if exit == Exit::Done {
            assert!(writes > 40, "solo {writes} escrituras");
            break;
        }
        assert_eq!(exit, Exit::Failed, "{writes}");
        assert!(m.sys.values.is_empty(), "{writes}: {:?}", m.sys.values.keys());
        assert!(m.snapshot() == before, "{writes}: {:?}", m.snapshot().keys());
    }
}

#[test]
fn a_failed_update_leaves_a_working_version() {
    let mut m = machine();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install"]), Exit::Done);
    let next = m.download("2.0.0");
    // La licencia no se puede sustituir: el programa, que va al final, ni se toca.
    let held = OpenOptions::new().read(true).share_mode(1).open(m.paths.install.join("LICENSE")).unwrap();
    assert_eq!(m.quiet(&next, &["--install"]), Exit::Failed);
    drop(held);
    assert_eq!(m.program(), "programa 1.0.0");
    assert!(!m.paths.exe().with_file_name("sillar.exe.new").exists());
    // Falla el registro: queda el programa nuevo entero y se puede repetir o desinstalar.
    m.sys.writes_left = Some(3);
    let mut ui = Answers::default();
    assert_eq!(m.run(&next, &Options::default(), &mut ui), Exit::Failed);
    assert_eq!(ui.said.last().unwrap().0, s::setup_failed("fallo provocado"));
    assert_eq!(m.program(), "programa 2.0.0");
    m.sys.writes_left = None;
    assert_eq!(m.quiet(&next, &["--uninstall"]), Exit::Done);
    assert!(m.sys.values.is_empty() && !m.paths.install.exists());
}

#[test]
fn uninstalling_removes_only_what_was_put() {
    let mut m = machine();
    let profile = m.profile();
    m.sys.set_string(r"Software\RegisteredApplications", "Otro", "x").unwrap();
    m.sys.set_string(r"Software\Classes\.html\OpenWithProgids", "Otro.Html", "").unwrap();
    let foreign = m.sys.values.clone();
    let before = m.snapshot();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install", "--desktop-shortcut"]), Exit::Done);
    let mut ui = Answers { replies: vec![true], ..Default::default() };
    let opts = Options { action: Action::Uninstall, ..Default::default() };
    assert_eq!(m.run(&m.installed("1.0.0"), &opts, &mut ui), Exit::Done);
    assert_eq!(ui.said[0], (s::UNINSTALL_ASK.to_string(), false));
    assert_eq!(ui.said[1], (s::UNINSTALL_DATA.to_string(), false), "los datos, solo si se marca");
    assert_eq!(ui.said[2].0, s::UNINSTALL_DONE.to_string());
    assert_eq!(m.sys.values, foreign);
    assert!(!m.paths.install.exists() && !m.link(&m.paths.start_menu) && !m.link(&m.paths.desktop));
    assert!(profile.join("ajustes.bin").exists());
    // El programa en marcha sale de su carpeta a los temporales, y la siguiente instalacion lo limpia.
    let aside = |m: &Machine| fs::read_dir(&m.paths.temp).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(ASIDE)).count();
    assert_eq!(aside(&m), 1);
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install"]), Exit::Done);
    assert_eq!(aside(&m), 0);
    // Desde otro ejecutable se borra sin dejar nada.
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--uninstall"]), Exit::Done);
    assert_eq!(aside(&m), 0);
    fs::remove_dir_all(m.root.join("descargas")).unwrap();
    let mut before = before;
    before.retain(|p, _| !p.starts_with(m.root.join("descargas")));
    assert_eq!(m.snapshot(), before);
}

#[test]
fn what_others_put_in_the_folder_and_a_changed_list_are_respected() {
    let mut m = machine();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install"]), Exit::Done);
    fs::write(m.paths.install.join("mio.txt"), "m").unwrap();
    let outside = m.root.join("programas").join("ajeno.txt");
    fs::write(&outside, "a").unwrap();
    m.sys.set_string(r"Software\Otro", "v", "x").unwrap();
    let list = fs::read_to_string(m.paths.install.join(LIST_NAME)).unwrap();
    let changed = format!("{list}file\t..\\ajeno.txt\nfile\t{}\nfile\tmio.txt\nvalue\tSoftware\\Otro\tv\nrara\tx\n", outside.display());
    fs::write(m.paths.install.join(LIST_NAME), changed).unwrap();
    let mut ui = Answers { replies: vec![true], ..Default::default() };
    let opts = Options { action: Action::Uninstall, ..Default::default() };
    assert_eq!(m.run(&m.download("1.0.0"), &opts, &mut ui), Exit::Done);
    assert!(outside.exists() && m.paths.install.join("mio.txt").exists() && !m.paths.exe().exists());
    assert_eq!(m.sys.get(r"Software\Otro", "v"), Some("x"));
    assert_eq!(m.sys.values.len(), 1);
    assert_eq!(ui.said.last().unwrap().0, s::uninstall_left(&m.paths.install.display().to_string()));
}

#[test]
fn without_its_list_it_removes_what_it_always_puts() {
    let mut m = machine();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--install", "--desktop-shortcut"]), Exit::Done);
    fs::remove_file(m.paths.install.join(LIST_NAME)).unwrap();
    assert_eq!(m.quiet(&m.download("1.0.0"), &["--uninstall"]), Exit::Done);
    assert!(m.sys.values.is_empty() && !m.paths.install.exists() && !m.link(&m.paths.start_menu));
    assert!(m.link(&m.paths.desktop), "sin lista no se sabe de quien es");
}

#[test]
fn the_profile_goes_only_when_asked_and_only_if_it_is_one() {
    let mut m = machine();
    let profile = m.profile();
    let package = m.download("1.0.0");
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    m.sys.profile_busy = true;
    assert_eq!(m.quiet(&package, &["--uninstall", "--delete-profile"]), Exit::Running);
    assert!(profile.exists() && m.paths.exe().exists());
    m.sys.profile_busy = false;
    // Lo descargado dentro del perfil se conserva.
    fs::create_dir_all(profile.join("Descargas")).unwrap();
    fs::write(profile.join("Descargas").join("foto.png"), "f").unwrap();
    assert_eq!(m.quiet(&package, &["--uninstall", "--delete-profile"]), Exit::Done);
    assert!(!profile.join("ajustes.bin").exists() && !profile.join("red").exists());
    assert!(profile.join("Descargas").join("foto.png").exists());
    fs::remove_dir_all(profile.join("Descargas")).unwrap();
    // Una carpeta que no es un perfil no se toca.
    fs::write(profile.join("tesis.docx"), "t").unwrap();
    assert_eq!(m.quiet(&package, &["--uninstall", "--delete-profile"]), Exit::Done);
    assert!(profile.join("tesis.docx").exists());
    // Sin nada mas dentro, se va con su carpeta.
    m.profile();
    assert_eq!(m.quiet(&package, &["--uninstall", "--delete-profile"]), Exit::Done);
    assert!(!profile.parent().unwrap().exists());
}

#[test]
fn links_and_junctions_are_never_followed() {
    let mut m = machine();
    let precious = m.root.join("ajeno");
    fs::create_dir_all(&precious).unwrap();
    fs::write(precious.join("ajustes.bin"), "no").unwrap();
    let package = m.download("1.0.0");
    // La carpeta del programa es una union: ni se instala ni se desinstala a traves de ella.
    junction(&m.paths.install, &precious);
    for action in ["--install", "--uninstall"] {
        assert_eq!(m.quiet(&package, &[action]), Exit::Failed, "{action}");
        assert_eq!(fs::read_dir(&precious).unwrap().count(), 1);
        assert!(m.sys.values.is_empty());
    }
    fs::remove_dir(&m.paths.install).unwrap();
    // Una union dentro del perfil se quita sin vaciar lo que hay al otro lado.
    let profile = m.profile();
    junction(&profile.join("union"), &precious);
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    assert_eq!(m.quiet(&package, &["--uninstall", "--delete-profile"]), Exit::Done);
    assert!(!profile.exists() && precious.join("ajustes.bin").exists());
    // Y el perfil entero, o la carpeta que lo tiene, cambiados por una union.
    for link in [profile.clone(), profile.parent().unwrap().to_path_buf()] {
        let _ = fs::remove_dir(profile.parent().unwrap());
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        fs::create_dir_all(precious.join("Perfil")).unwrap();
        fs::write(precious.join("Perfil").join("ajustes.bin"), "no").unwrap();
        junction(&link, &precious);
        assert_eq!(m.quiet(&package, &["--uninstall", "--delete-profile"]), Exit::Done);
        assert!(precious.join("ajustes.bin").exists() && precious.join("Perfil").join("ajustes.bin").exists(), "{link:?}");
        fs::remove_dir(&link).unwrap();
    }
}

#[test]
fn uninstalling_takes_the_downloads_of_new_versions_by_name() {
    let mut m = machine();
    let package = m.download("1.0.0");
    let folder = m.paths.updates.clone().unwrap();
    let ours = [
        "estado",
        ".estado.0011223344556677.tmp",
        ".manifiesto.0011223344556677.tmp",
        ".descarga.0011223344556677.tmp",
        "manifiesto",
        "descarga",
        "cerrojo",
        "sillar-1.2.3.paquete",
        "sillar-1.2.3.parcial",
        "sillar-1.2.4.anterior",
    ];
    let others = ["notas.txt", "sillar-1.2.paquete", "sillar-a.b.c.paquete", "sillar-1.2.3.zip", "estado.copia"];
    let put = |names: &[&str]| {
        fs::create_dir_all(&folder).unwrap();
        names.iter().for_each(|name| fs::write(folder.join(name), "x").unwrap());
    };
    let gone = |m: &mut Machine| {
        assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
        assert_eq!(m.quiet(&package, &["--uninstall"]), Exit::Done);
    };
    put(&ours);
    put(&others);
    fs::create_dir(folder.join("sillar-9.9.9.paquete")).unwrap();
    gone(&mut m);
    assert!(ours.iter().all(|name| !folder.join(name).exists()));
    assert!(others.iter().all(|name| folder.join(name).exists()) && folder.join("sillar-9.9.9.paquete").is_dir());
    // Sin nada ajeno, tambien la carpeta.
    fs::remove_dir_all(&folder).unwrap();
    put(&ours);
    gone(&mut m);
    assert!(!folder.exists());
    // Ella o la de encima convertidas en union: no se toca lo de detras.
    for link in [folder.clone(), folder.parent().unwrap().to_path_buf()] {
        let precious = m.root.join("ajeno");
        for dir in [precious.clone(), precious.join("Actualizaciones")] {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("estado"), "mio").unwrap();
        }
        let _ = fs::remove_dir_all(&link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        junction(&link, &precious);
        gone(&mut m);
        assert!(precious.join("estado").exists() && precious.join("Actualizaciones").join("estado").exists(), "{link:?}");
        fs::remove_dir(&link).unwrap();
    }
}

#[test]
fn the_texts_appended_to_the_program_come_first() {
    let mut m = machine();
    let package = m.download("1.0.0");
    let mut data = b"MZ programa".to_vec();
    data.extend(b"la licencia");
    data.extend(b"los avisos");
    data.extend(11u32.to_le_bytes());
    data.extend(10u32.to_le_bytes());
    data.extend(TEXTS_MARK);
    fs::write(&package.exe, &data).unwrap();
    assert_eq!(appended(&data), Some((&b"la licencia"[..], &b"los avisos"[..])));
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    assert_eq!(fs::read(m.paths.exe()).unwrap(), data, "el programa se copia entero");
    assert_eq!(fs::read(m.paths.install.join("LICENSE")).unwrap(), b"la licencia");
    assert_eq!(fs::read(m.paths.install.join("THIRD-PARTY-NOTICES.txt")).unwrap(), b"los avisos");
    // Longitudes que no caben o sin marca: no hay textos.
    let mut huge = data.clone();
    let at = huge.len() - 16;
    huge[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    for wrong in [&huge[..], &data[..data.len() - 1], &TEXTS_MARK[..], b""] {
        assert_eq!(appended(wrong), None);
    }
    huge[at..at + 4].copy_from_slice(&1000u32.to_le_bytes());
    assert_eq!(appended(&huge), None);
}

#[test]
fn every_own_key_is_deleted_children_first_and_the_list_of_programs_last() {
    let values = registration(Path::new("C:\\p\\Sillar\\sillar.exe"), "1.0.0", 1);
    let keys = keys_to_delete(&values);
    for (i, key) in keys.iter().enumerate() {
        assert!(!keys[i + 1..].iter().any(|k| k.starts_with(&format!("{key}\\"))), "{key} antes que sus subclaves");
    }
    for v in &values {
        assert_eq!(keys.contains(&v.key), !v.shared(), "{}", v.key);
    }
    assert_eq!(keys.last().map(String::as_str), Some(UNINSTALL_KEY));
    for shared in [r"Software\Classes", r"Software\RegisteredApplications", r"Software\Clients\StartMenuInternet", r"Software"] {
        assert!(!keys.iter().any(|k| k == shared), "{shared}");
    }
}

const WAIT: &str = "SILLAR_SETUP_PRUEBA_ESPERA";

/// Espera a que le cierren la entrada. Sin la variable no hace nada.
#[test]
fn waiting_child() {
    if std::env::var_os(WAIT).is_some() {
        println!("listo");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

/// Con un programa de verdad en marcha: no se sustituye, y desinstalandose a si mismo se aparta.
#[test]
fn a_program_that_is_really_running() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    let mut m = machine();
    let package = m.download("1.0.0");
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    fs::copy(std::env::current_exe().unwrap(), m.paths.exe()).unwrap();
    let program = fs::read(m.paths.exe()).unwrap();
    #[allow(clippy::disallowed_methods)] // hace falta otro proceso, sin aislar
    let mut child = std::process::Command::new(m.paths.exe())
        .args(["tests::waiting_child", "--exact", "--nocapture", "-q"])
        .env(WAIT, "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.any(|l| l.unwrap().contains("listo")));
    let update = m.quiet(&package, &["--install"]);
    let other = m.quiet(&package, &["--uninstall"]);
    let untouched = fs::read(m.paths.exe()).unwrap() == program;
    let own = m.quiet(&m.installed("1.0.0"), &["--uninstall"]);
    let gone = !m.paths.install.exists();
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
    assert_eq!((update, other, untouched, own, gone), (Exit::Running, Exit::Running, true, Exit::Done, true));
}

/// Lo que deja un cambio de version, completo o cortado a medias, incluidos los temporales del estado.
fn leftovers(m: &Machine) -> Vec<PathBuf> {
    // Los cerrojos quedan si se va la luz mientras estan abiertos.
    let names =
        [NEW_NAME, PREVIOUS_NAME, STATE_NAME, LOCK_NAME, START_NAME, "sillar-nuevo.exe.new", "sillar-anterior.exe.new", ".cambio.estado.0011223344556677.tmp"];
    names
        .map(|n| {
            let path = m.paths.install.join(n);
            fs::write(&path, "resto").unwrap();
            path
        })
        .to_vec()
}

#[test]
fn leftovers_of_a_version_change_are_uninstalled_and_reset_by_a_new_install() {
    let mut m = machine();
    let package = m.download("1.0.0");
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    let list = fs::read_to_string(m.paths.install.join(LIST_NAME)).unwrap();
    for name in [NEW_NAME, PREVIOUS_NAME, STATE_NAME] {
        assert!(list.contains(&format!("file\t{name}\n")), "{name}: {list}");
    }
    // Instalar a mano empieza de cero.
    let left = leftovers(&m);
    let package = m.download("1.1.0");
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    assert!(left.iter().all(|p| !p.exists()), "{left:?}");

    // Desinstalar se lleva tambien lo de una instalacion cuya lista es de antes de los cambios de version,
    // o sin lista: la carpeta queda quitada.
    for list in [Some("sillar-install 1\nfile\tsillar.exe\nfile\tLICENSE\nfile\tTHIRD-PARTY-NOTICES.txt\n"), None] {
        let package = m.download("1.1.0");
        assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
        leftovers(&m);
        let file = m.paths.install.join(LIST_NAME);
        match list {
            Some(text) => fs::write(&file, text).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        let installed = m.installed("1.1.0");
        assert_eq!(m.quiet(&installed, &["--uninstall"]), Exit::Done);
        assert!(!m.paths.install.exists());
    }
}

#[test]
fn after_a_version_change_the_licences_and_the_registry_say_the_new_one() {
    let mut m = machine();
    let package = m.download("1.0.0");
    assert_eq!(m.quiet(&package, &["--install"]), Exit::Done);
    let mut program = b"programa 2.0.0".to_vec();
    program.extend_from_slice(b"licencia nuevaavisos nuevos");
    program.extend_from_slice(&14u32.to_le_bytes());
    program.extend_from_slice(&13u32.to_le_bytes());
    program.extend_from_slice(TEXTS_MARK);
    fs::write(m.paths.exe(), &program).unwrap();
    refresh(&mut m.sys, &m.paths, "2.0.0").unwrap();
    assert_eq!(registered_version(&m.sys).unwrap().as_deref(), Some("2.0.0"));
    assert_eq!(fs::read_to_string(m.paths.install.join("LICENSE")).unwrap(), "licencia nueva");
    assert_eq!(fs::read_to_string(m.paths.install.join("THIRD-PARTY-NOTICES.txt")).unwrap(), "avisos nuevos");
    // Sin instalacion registrada no se escribe en el registro.
    m.sys.values.clear();
    refresh(&mut m.sys, &m.paths, "2.0.0").unwrap();
    assert!(m.sys.values.is_empty());
}
