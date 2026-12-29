//! El cambio de version entero con procesos de verdad y programas de mentira, en carpetas temporales:
//! este mismo binario, copiado como `sillar.exe` con su version y su manera de portarse pegadas detras.
//! El registro es un archivo de la carpeta; del equipo no se toca nada.
//!
//! Cada copia esta en `<raiz>/programas/Sillar`; en `<raiz>` estan el reloj, el apunte de lo que pasa
//! (`log`) y lo que las pruebas quieren provocar (`abierto`, `corte`, `plazo`).
#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used)]

/// Fuera de Windows el crate queda vacio (el programa llega con el gestor de paquetes). Sin el arnes,
/// hay que dar el resumen que el daria de un binario sin pruebas.
#[cfg(not(windows))]
fn main() {
    if std::env::args().any(|a| a == "--list") {
        return;
    }
    eprintln!("OMITIDA cambio: sin actualizaciones propias fuera de Windows");
    println!("running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out");
}

#[cfg(windows)]
fn main() {
    windows::main();
}

#[cfg(windows)]
#[allow(clippy::disallowed_methods, reason = "prueba: programas de mentira y mklink; no hay renderer que herede nada")]
mod windows {
    use sillar_setup::{Paths, System};
    use sillar_sys::system::SingleInstance;
    use sillar_update::{Artifact, Authorization, Manifest, Root, Sha256, Trust, Version, WINDOWS_X64};
    use sillar_upgrade::{Env, Keeper, Notice, Phase, Refused, Startup, State, Step, Trial};
    use std::ffi::OsString;
    use std::fs::{self, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const SEEDS: [[u8; 32]; 3] = [[1; 32], [2; 32], [3; 32]];
    const NOW: u64 = 1_800_000_000;
    const DAY: u64 = 86_400;
    const MARK: &[u8] = b"\nmentira ";
    const NO_WINDOW: u32 = 0x0800_0000;

    pub fn main() {
        let me = std::env::current_exe().unwrap();
        if let Some((version, mode)) = identity(&fs::read(&me).unwrap()) {
            program(&me, &version, &mode);
        }
        let tests: [(&str, fn()); 21] = [
            ("actualiza_y_a_los_siete_dias_borra_la_anterior", updates),
            ("la_nueva_muere_se_cuelga_o_el_sistema_la_bloquea", trials),
            ("nadie_la_cambia_entre_comprobar_y_lanzar", tamper),
            ("cuando_no_se_instala_nada", refusals),
            ("otra_copia_en_marcha_impide_el_cambio", another_running),
            ("enlaces_uniones_y_nombres_ocupados", occupied),
            ("tres_arranques_malos_y_vuelve_la_anterior", rollback),
            ("corte_en_cada_paso", cuts),
            ("corte_al_volver", cuts_going_back),
            ("dos_sesiones_de_windows_no_cambian_a_la_vez", sessions),
            ("un_estado_que_no_se_puede_leer_no_olvida_las_malas", unreadable),
            ("la_anterior_ocupada_un_momento_no_se_pierde", previous_busy),
            ("varias_pulsaciones_mientras_arranca_no_son_arranques_fallidos", clicks),
            ("una_activacion_que_nunca_acaba_no_se_repite_siempre", unfinished),
            ("bloqueada_o_sin_sitio_esperan_siete_dias_y_no_se_condenan", put_off),
            ("al_tercer_arranque_se_abre_sin_la_sesion", third_start),
            ("una_vuelta_que_no_se_consigue_en_tres_dias_se_abandona", given_up),
            ("hasta_tres_arranques_buenos_no_se_pone_otra", three_good),
            ("lo_ya_descargado_se_pone_al_arrancar", keeper_installs),
            ("reiniciar_pone_la_nueva_y_si_no_puede_vuelve_a_abrir", keeper_relaunches),
            ("bien_al_minuto_o_al_cerrar_con_la_ventana_pintada", keeper_confirms),
        ];
        let mut filter: Vec<String> = Vec::new();
        let mut args = std::env::args().skip(1);
        while let Some(a) = args.next() {
            // Su valor va aparte y no es un filtro (`--format terse`).
            if ["--format", "--test-threads", "--color"].contains(&a.as_str()) {
                args.next();
            } else if !a.starts_with('-') {
                filter.push(a);
            }
        }
        let chosen: Vec<_> = tests.iter().filter(|t| filter.is_empty() || filter.iter().any(|f| t.0.contains(f.as_str()))).collect();
        if std::env::args().any(|a| a == "--list") {
            chosen.iter().for_each(|t| println!("{}: test", t.0));
            return;
        }
        println!("\nrunning {} tests", chosen.len());
        let mut failed = 0;
        for (name, test) in &chosen {
            let ok = std::panic::catch_unwind(*test).is_ok();
            println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
            failed += usize::from(!ok);
        }
        let verdict = if failed == 0 { "ok" } else { "FAILED" };
        println!("\ntest result: {verdict}. {} passed; {failed} failed; 0 ignored", chosen.len() - failed);
        std::process::exit(i32::from(failed > 0));
    }

    // ------------------------------------------------------------- el programa de mentira

    fn identity(program: &[u8]) -> Option<(String, String)> {
        let tail = &program[program.len().saturating_sub(600)..];
        let at = tail.windows(MARK.len()).rposition(|w| w == MARK)?;
        let line = tail[at + MARK.len()..].split(|&b| b == b'\n').next()?;
        let (version, mode) = std::str::from_utf8(line).ok()?.split_once(' ')?;
        Some((version.into(), mode.into()))
    }

    /// Los bytes de un programa de mentira: el instalador que se publica, con sus licencias detras.
    fn build(version: &str, mode: &str) -> Vec<u8> {
        let mut out = if mode == "bloqueada" { b"esto no es un programa".to_vec() } else { fs::read(std::env::current_exe().unwrap()).unwrap() };
        out.extend_from_slice(MARK);
        out.extend_from_slice(format!("{version} {mode}\n").as_bytes());
        let (license, notices) = (format!("licencia {version}"), format!("avisos {version}"));
        out.extend_from_slice(license.as_bytes());
        out.extend_from_slice(notices.as_bytes());
        out.extend_from_slice(&(license.len() as u32).to_le_bytes());
        out.extend_from_slice(&(notices.len() as u32).to_le_bytes());
        out.extend_from_slice(b"SILLARL1");
        out
    }

    fn log(root: &Path, line: &str) {
        let mut file = OpenOptions::new().create(true).append(true).open(root.join("log")).unwrap();
        writeln!(file, "{line}").unwrap();
    }

    fn program(me: &Path, version: &str, mode: &str) -> ! {
        let root = me.ancestors().nth(3).unwrap().to_path_buf();
        let args: Vec<OsString> = std::env::args_os().skip(1).collect();
        let text: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let mut env = env(&root, me, version);
        match text.first().map(String::as_str) {
            Some("--ensayo") => {
                log(&root, &format!("ensayo {version}"));
                if mode == "ensayo-cuelga" {
                    std::thread::sleep(Duration::from_secs(120));
                }
                if mode == "ensayo-lleno" {
                    std::process::exit(112);
                }
                std::process::exit(i32::from(mode == "ensayo-muere"));
            }
            Some("--activar") => {
                log(&root, &format!("activar {version}"));
                std::process::exit(sillar_upgrade::activate(&mut env, &args[1..]));
            }
            // La vieja pidiendo el cambio: comprueba, ensaya, entrega y sale sin soltar nada.
            Some("--actualizar") => match sillar_upgrade::prepare(&mut env).and_then(|p| p.hand_over(&mut env, &args[1..])) {
                Ok(_handover) => std::process::exit(0),
                Err(why) => {
                    log(&root, &format!("rechazado {why:?}"));
                    std::process::exit(1);
                }
            },
            // Como el navegador: todo pasa por `Keeper`.
            Some("--keeper") => {
                let Some(mut keeper) = Keeper::with(env, &args) else { std::process::exit(0) };
                log(&root, &format!("abierto {version} {}", text.join("|")));
                let _ = io::stdin().read_to_end(&mut Vec::new());
                if fs::remove_file(root.join("reiniciar")).is_ok() {
                    keeper.refresh();
                    log(&root, &format!("lista {:?}", keeper.ready()));
                    assert!(keeper.ask_restart(false) && keeper.restarting());
                    keeper.relaunch();
                } else {
                    keeper.closing(true);
                }
                std::process::exit(0);
            }
            _ => {
                log(&root, &format!("arranca {version} {}", text.join("|")));
                if let Startup::Leave(_handover) = sillar_upgrade::startup(&mut env, &args) {
                    log(&root, "vuelve");
                    std::process::exit(0);
                }
                match env.notice {
                    Some(Notice::Returned(v)) => log(&root, &format!("aviso vuelta {v}")),
                    Some(Notice::Blocked(v)) => log(&root, &format!("aviso bloqueada {v}")),
                    None => {}
                }
                if text.first().is_some_and(|a| a == "--sigue") {
                    log(&root, "sigue");
                    let _ = io::stdin().read_to_end(&mut Vec::new());
                    std::process::exit(0);
                }
                if mode == "muere" {
                    std::process::exit(3);
                }
                sillar_upgrade::started_well(&mut env);
                log(&root, &format!("bien {version}"));
                std::process::exit(0);
            }
        }
    }

    // ------------------------------------------------------------- el equipo de mentira

    struct Fake(PathBuf);

    impl Fake {
        fn read(&self) -> Vec<(String, String, String)> {
            let text = fs::read_to_string(self.0.join("registro")).unwrap_or_default();
            text.lines().filter_map(|l| l.split('\t').map(String::from).collect::<Vec<_>>().try_into().ok()).map(|[k, n, v]: [String; 3]| (k, n, v)).collect()
        }
    }

    impl System for Fake {
        fn set_string(&mut self, key: &str, name: &str, value: &str) -> io::Result<()> {
            let mut all = self.read();
            all.retain(|v| !(v.0 == key && v.1 == name));
            all.push((key.into(), name.into(), value.into()));
            fs::write(self.0.join("registro"), all.iter().map(|v| format!("{}\t{}\t{}\n", v.0, v.1, v.2)).collect::<String>())
        }
        fn set_dword(&mut self, key: &str, name: &str, value: u32) -> io::Result<()> {
            self.set_string(key, name, &value.to_string())
        }
        fn string(&self, key: &str, name: &str) -> io::Result<Option<String>> {
            Ok(self.read().into_iter().find(|v| v.0 == key && v.1 == name).map(|v| v.2))
        }
        fn delete_value(&mut self, _: &str, _: &str) -> io::Result<()> {
            unreachable!("un cambio de version no borra del registro")
        }
        fn delete_key(&mut self, _: &str) -> io::Result<()> {
            unreachable!()
        }
        fn create_shortcut(&mut self, _: &Path, _: &Path, _: &str) -> io::Result<()> {
            unreachable!("los accesos directos no cambian")
        }
        fn associations_changed(&mut self) {}
        fn running(&self, _: &Path) -> bool {
            self.0.join("abierto").exists()
        }
        fn profile_in_use(&self, _: &Path) -> bool {
            false
        }
    }

    const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Sillar";

    fn trust() -> Trust {
        let public = |seed: &[u8; 32]| Some(sillar_crypto::eddsa::public_key(seed).unwrap());
        Trust { roots: [public(&SEEDS[0]), public(&SEEDS[1])], min_epoch: 1 }
    }

    fn number(root: &Path, file: &str, default: u64) -> u64 {
        fs::read_to_string(root.join(file)).ok().and_then(|t| t.parse().ok()).unwrap_or(default)
    }

    fn env(root: &Path, me: &Path, version: &str) -> Env {
        let install = root.join("programas").join("Sillar");
        let folder = root.to_path_buf();
        Env {
            paths: Paths { install, start_menu: root.join("inicio"), desktop: root.join("escritorio"), temp: root.join("temp"), profile: None, updates: None },
            system: Box::new(Fake(root.into())),
            updates: root.join("actualizaciones"),
            me: me.into(),
            trust: trust(),
            current: Version::parse(version).unwrap(),
            os: Version { major: 10, minor: 0, patch: 26_000 },
            now: number(root, "reloj", NOW),
            lock: root.file_name().unwrap().to_string_lossy().into_owned(),
            trial: Duration::from_millis(number(root, "plazo", 60_000)),
            patience: Duration::from_millis(number(root, "paciencia", 30_000)),
            cut: Box::new(move |step: Step| {
                if fs::read_to_string(folder.join("corte")).is_ok_and(|s| s == format!("{step:?}")) {
                    fs::remove_file(folder.join("corte")).unwrap();
                    log(&folder, &format!("corte {step:?}"));
                    // Como si se fuera la luz: sin destructores ni limpieza.
                    std::process::exit(99);
                }
            }),
            starting: None,
            free: {
                let folder = root.to_path_buf();
                Box::new(move |_| Some(number(&folder, "libre", u64::MAX)))
            },
            skip_session: false,
            notice: None,
        }
    }

    struct Machine {
        root: PathBuf,
        serial: std::cell::Cell<u64>,
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            // Lo lanzado puede tardar un instante en soltar su archivo.
            let started = Instant::now();
            while fs::remove_dir_all(&self.root).is_err() && self.root.exists() && started.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    impl Machine {
        /// Con la version 0.1.0 instalada.
        fn new(name: &str) -> Machine {
            let root = std::env::temp_dir().join(format!("sillar-upgrade-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            for folder in ["programas/Sillar", "actualizaciones", "inicio", "escritorio", "temp"] {
                fs::create_dir_all(root.join(folder)).unwrap();
            }
            let m = Machine { root, serial: 1.into() };
            fs::write(m.exe(), build("0.1.0", "bien")).unwrap();
            fs::write(m.at("install.list"), "sillar-install 1\nfile\tsillar.exe\n").unwrap();
            Fake(m.root.clone()).set_string(UNINSTALL, "DisplayVersion", "0.1.0").unwrap();
            m
        }

        fn at(&self, name: &str) -> PathBuf {
            self.root.join("programas").join("Sillar").join(name)
        }
        fn exe(&self) -> PathBuf {
            self.at("sillar.exe")
        }
        fn set(&self, file: &str, value: &str) {
            fs::write(self.root.join(file), value).unwrap();
        }
        fn days(&self, days: u64) {
            self.set("reloj", &(number(&self.root, "reloj", NOW) + days * DAY).to_string());
        }

        /// Deja descargada y anunciada una version, como lo deja la descarga de verdad.
        fn publish(&self, version: &str, mode: &str) -> Vec<u8> {
            let package = build(version, mode);
            self.serial.set(self.serial.get() + 1);
            self.announce(version, &package, self.serial.get());
            package
        }

        fn announce(&self, version: &str, package: &[u8], serial: u64) {
            let dir = self.root.join("actualizaciones");
            let manifest = Manifest {
                product: sillar_update::PRODUCT.into(),
                channel: sillar_update::STABLE.into(),
                serial,
                issued: NOW,
                expires: NOW + 60 * DAY,
                version: Version::parse(version).unwrap(),
                published: NOW - 10 * DAY,
                windows_min: Version::parse("10.0.22000").unwrap(),
                rollout_hours: 0,
                urgent: false,
                stopped: false,
                notes: "https://example.test/notas".into(),
                artifacts: vec![Artifact {
                    platform: WINDOWS_X64.into(),
                    size: package.len() as u64,
                    sha256: Sha256::digest(package),
                    url: "https://example.test/sillar-setup.exe".into(),
                }],
            };
            let key = sillar_crypto::eddsa::public_key(&SEEDS[2]).unwrap();
            let authorization = Authorization::sign(Root::A, &SEEDS[0], 1, key).unwrap();
            let signed = sillar_update::sign_manifest(&manifest.to_body(), &authorization, &SEEDS[2]).unwrap();
            fs::write(dir.join("manifiesto"), &signed).unwrap();
            fs::write(dir.join(format!("sillar-{version}.paquete")), package).unwrap();
            let mut state = match fs::read(dir.join("estado")).map(|d| sillar_update::State::decode(&d)) {
                Ok(sillar_update::Stored::State(s)) => *s,
                _ => sillar_update::State::default(),
            };
            // Un manifiesto viejo no pasa: queda lo visto y el archivo del atacante.
            if let Ok(found) = sillar_update::verify(&signed, &trust(), sillar_update::STABLE, WINDOWS_X64, &state.seen, NOW) {
                sillar_update::record(&mut state, NOW, Some(&found), 0, true);
                fs::write(dir.join("estado"), state.encode()).unwrap();
            }
        }

        /// Lanza `program` y espera a que acaben el y todo lo que lance (heredan la salida).
        fn launch(&self, program: &Path, args: &[&str]) -> i32 {
            let out = Command::new(program).args(args).stdin(Stdio::null()).creation_flags(NO_WINDOW).output().unwrap();
            out.status.code().unwrap_or(-1)
        }
        fn start(&self) -> i32 {
            self.launch(&self.exe(), &[])
        }
        fn update(&self) -> i32 {
            self.launch(&self.exe(), &["--actualizar", "una pagina", "--single-argument", "a b \"c\""])
        }

        fn log(&self) -> String {
            fs::read_to_string(self.root.join("log")).unwrap_or_default()
        }
        /// Lo apuntado desde la ultima vez.
        fn said(&self) -> String {
            let text = self.log();
            let _ = fs::remove_file(self.root.join("log"));
            text
        }
        fn state(&self) -> State {
            fs::read(self.at("cambio.estado")).ok().map(|d| State::decode(&d).unwrap()).unwrap_or_default()
        }
        fn registered(&self) -> String {
            Fake(self.root.clone()).string(UNINSTALL, "DisplayVersion").unwrap().unwrap()
        }
        fn running(&self) -> String {
            identity(&fs::read(self.exe()).unwrap()).unwrap().0
        }
        /// `sillar.exe` es, entera, una de las dos.
        fn whole(&self, builds: &[&[u8]]) {
            let found = fs::read(self.exe()).unwrap();
            assert!(builds.iter().any(|b| *b == found), "sillar.exe no es ninguno de los dos, {} bytes", found.len());
        }
        /// Lo mismo que [`Machine::env`], desde este proceso.
        fn env(&self) -> Env {
            env(&self.root, &self.exe(), "0.1.0")
        }
        fn nothing_changed(&self) {
            assert_eq!((self.running().as_str(), self.registered().as_str()), ("0.1.0", "0.1.0"));
            assert!(!self.at("sillar-nuevo.exe").exists() && !self.at("sillar-anterior.exe").exists());
        }
    }

    fn wait_for(what: impl Fn() -> bool) {
        let started = Instant::now();
        while !what() {
            assert!(started.elapsed() < Duration::from_secs(30), "no llega");
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    // ------------------------------------------------------------- las pruebas

    fn updates() {
        let m = Machine::new("actualiza");
        let old = fs::read(m.exe()).unwrap();
        let new = m.publish("0.2.0", "bien");
        assert_eq!(sillar_upgrade::ready(&m.env()), Version::parse("0.2.0"));
        assert_eq!(m.update(), 0);
        let said = m.said();
        assert_eq!(said, "ensayo 0.2.0\nactivar 0.2.0\narranca 0.2.0 una pagina|--single-argument|a b \"c\"\nbien 0.2.0\n");
        assert!(fs::read(m.exe()).unwrap() == new && fs::read(m.at("sillar-anterior.exe")).unwrap() == old);
        assert!(!m.at("sillar-nuevo.exe").exists());
        assert_eq!(m.registered(), "0.2.0");
        assert_eq!(fs::read_to_string(m.at("LICENSE")).unwrap(), "licencia 0.2.0");
        let list = fs::read_to_string(m.at("install.list")).unwrap();
        for name in ["sillar.exe", "LICENSE", "sillar-nuevo.exe", "sillar-anterior.exe", "cambio.estado"] {
            assert!(list.contains(&format!("file\t{name}\n")), "{name}: {list}");
        }
        let state = m.state();
        assert_eq!((state.phase, state.tries, state.good), (Phase::Trial, 0, 1));
        // Con tres arranques buenos pero antes de los siete dias, la anterior sigue.
        for _ in 0..3 {
            assert_eq!(m.start(), 0);
        }
        assert!(m.at("sillar-anterior.exe").exists());
        m.days(8);
        assert_eq!(m.start(), 0);
        assert_eq!(m.state().phase, Phase::Idle);
        assert!(!m.at("sillar-anterior.exe").exists());
        // Lo ya puesto no se vuelve a poner.
        assert_eq!(sillar_upgrade::prepare(&mut env(&m.root, &m.exe(), "0.2.0")).err(), Some(Refused::Nothing));
    }

    fn trials() {
        for (mode, why) in [("ensayo-muere", Trial::Died), ("ensayo-cuelga", Trial::Hung)] {
            let m = Machine::new(mode);
            if mode == "ensayo-cuelga" {
                m.set("plazo", "4000");
            }
            m.publish("0.2.0", mode);
            for attempt in 0..3 {
                assert_eq!(m.update(), 1);
                assert!(m.said().contains(&format!("rechazado Trial({why:?})")), "{mode} {attempt}");
                m.nothing_changed();
                // Ni en el acto ni, a la tercera, nunca mas.
                assert_eq!(m.update(), 1);
                let again = if attempt == 2 { Refused::Bad } else { Refused::NotYet };
                assert!(m.said().contains(&format!("rechazado {again:?}")), "{mode} {attempt}");
                m.days(2);
            }
            assert_eq!(m.state().bad, [Version::parse("0.2.0").unwrap()]);
            assert_eq!(sillar_upgrade::ready(&m.env()), None);
            assert_eq!(m.start(), 0);
        }
    }

    fn tamper() {
        let m = Machine::new("manipular");
        let old = fs::read(m.exe()).unwrap();
        let new = m.publish("0.2.0", "bien");
        let mut env = m.env();
        let prepared = sillar_upgrade::prepare(&mut env).unwrap();
        let untouchable = || {
            let path = m.at("sillar-nuevo.exe");
            assert!(OpenOptions::new().write(true).open(&path).is_err(), "escribir");
            assert!(fs::write(&path, "otra").is_err(), "sustituir el contenido");
            assert!(fs::remove_file(&path).is_err(), "borrar");
            assert!(fs::rename(&path, m.at("aparte")).is_err(), "apartar");
            assert!(fs::rename(m.exe(), &path).is_err(), "poner otra encima");
            assert!(fs::rename(m.root.join("programas").join("Sillar"), m.root.join("programas").join("Otra")).is_err(), "mover la carpeta");
            assert!(fs::read(&path).unwrap() == new);
        };
        untouchable();
        let handover = prepared.hand_over(&mut env, &[]).unwrap();
        wait_for(|| m.log().contains("activar 0.2.0"));
        untouchable();
        assert_eq!(m.running(), "0.1.0", "no cambia mientras este no suelte");
        drop(handover);
        wait_for(|| m.log().contains("bien 0.2.0"));
        assert!(fs::read(m.exe()).unwrap() == new);

        // Cambiada despues de soltarla y antes de activar: el que activa no la pone.
        let m = Machine::new("manipular2");
        m.publish("0.2.0", "bien");
        m.set("corte", "Marked");
        assert_eq!(m.update(), 99);
        let mut evil = build("0.2.0", "bien");
        evil.insert(evil.len() - 8, 0);
        fs::write(m.at("sillar-nuevo.exe"), build("0.6.6", "bien")).unwrap();
        m.said();
        assert_eq!(m.launch(&m.at("sillar-nuevo.exe"), &["--activar"]), 1);
        assert!(fs::read(m.exe()).unwrap() == old, "sillar.exe no se toca");
        assert!(m.said().contains("bien 0.1.0"), "y se abre el que habia");
        assert!(!m.at("sillar-nuevo.exe").exists());
    }

    fn refusals() {
        let m = Machine::new("negativas");
        let refused = |env: &mut Env, why: Refused| {
            assert_eq!(sillar_upgrade::prepare(env).err(), Some(why));
            m.nothing_changed();
            assert_eq!(m.said(), "", "no se ha lanzado nada");
        };
        refused(&mut m.env(), Refused::Nothing);
        let package = m.publish("0.2.0", "bien");
        let mut env = m.env();
        env.trust = sillar_update::TRUST;
        refused(&mut env, Refused::Off);
        // La copia suelta, y la carpeta sin lista del instalador.
        let mut env = m.env();
        env.me = m.root.join("descargas").join("sillar.exe");
        refused(&mut env, Refused::NotInstalled);
        fs::rename(m.at("install.list"), m.at("otra")).unwrap();
        refused(&mut m.env(), Refused::NotInstalled);
        fs::rename(m.at("otra"), m.at("install.list")).unwrap();
        // Otra copia abierta; un instalador u otro cambio en marcha.
        m.set("abierto", "");
        refused(&mut m.env(), Refused::Busy);
        fs::remove_file(m.root.join("abierto")).unwrap();
        let other = SingleInstance::acquire(&m.env().lock).unwrap().unwrap();
        refused(&mut m.env(), Refused::Busy);
        drop(other);
        // Lo descargado no es lo firmado: un byte, de mas o de menos.
        let file = m.root.join("actualizaciones").join("sillar-0.2.0.paquete");
        let mut flipped = package.clone();
        flipped[100] ^= 1;
        for bytes in [flipped, [package.clone(), vec![0]].concat(), package[..package.len() - 1].to_vec()] {
            fs::write(&file, bytes).unwrap();
            refused(&mut m.env(), Refused::Altered);
        }
        fs::remove_file(&file).unwrap();
        refused(&mut m.env(), Refused::Disk(io::ErrorKind::NotFound));
        // Apagado por el usuario.
        let state = m.root.join("actualizaciones").join("estado");
        let on = fs::read_to_string(&state).unwrap();
        fs::write(&state, on.replace("activado si", "activado no")).unwrap();
        refused(&mut m.env(), Refused::Nothing);
        fs::write(&state, on).unwrap();
        // La red no hace bajar de version ni repetirla, ni vale un manifiesto anterior al visto.
        for version in ["0.0.9", "0.1.0"] {
            m.publish(version, "bien");
            refused(&mut m.env(), Refused::Nothing);
        }
        m.announce("0.9.0", &package, 1);
        refused(&mut m.env(), Refused::Nothing);
        // Otra copia abierta entre comprobar y entregar.
        m.publish("0.2.0", "bien");
        let mut env = m.env();
        let prepared = sillar_upgrade::prepare(&mut env).unwrap();
        m.set("abierto", "");
        assert_eq!(prepared.hand_over(&mut env, &[]).err(), Some(Refused::Busy));
        m.nothing_changed();
        assert_eq!(m.said(), "ensayo 0.2.0\n");
    }

    fn another_running() {
        let m = Machine::new("abierta");
        m.set("paciencia", "1500");
        let old = fs::read(m.exe()).unwrap();
        let new = m.publish("0.2.0", "bien");
        // Una copia en marcha que la comprobacion no ve (abierta despues): Windows no deja renombrar.
        let mut other = Command::new(m.exe()).arg("--sigue").stdin(Stdio::piped()).stdout(Stdio::null()).creation_flags(NO_WINDOW).spawn().unwrap();
        wait_for(|| m.log().contains("sigue"));
        m.said();
        m.update();
        let said = m.said();
        assert_eq!(said.matches("activar").count(), 1, "sin bucle: {said}");
        assert!(said.contains("bien 0.1.0"), "{said}");
        m.whole(&[&old]);
        let state = m.state();
        assert!(state.phase == Phase::Idle && state.bad.is_empty() && !state.may_try(Version::parse("0.2.0").unwrap(), NOW));
        assert!(!m.at("sillar-anterior.exe").exists());
        drop(other.stdin.take());
        other.wait().unwrap();
        // Cerrada, y pasada la espera, entra.
        m.set("reloj", &(NOW + 3601).to_string());
        assert_eq!(m.update(), 0);
        m.whole(&[&new]);
    }

    fn junction(link: &Path, target: &Path) {
        let done = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(target).creation_flags(NO_WINDOW).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    }

    fn occupied() {
        // Un enlace fisico a otro archivo con el nombre de la nueva o de la anterior: se quita el nombre.
        let m = Machine::new("ocupados");
        let new = m.publish("0.2.0", "bien");
        let victim = m.root.join("victima");
        fs::write(&victim, "mio").unwrap();
        for name in ["sillar-nuevo.exe", "sillar-anterior.exe"] {
            fs::hard_link(&victim, m.at(name)).unwrap();
        }
        assert_eq!(m.update(), 0);
        m.whole(&[&new]);
        assert_eq!(fs::read_to_string(&victim).unwrap(), "mio");

        // Una carpeta o una union en su sitio: no se cambia nada ni se toca lo de dentro.
        for (name, joined) in [("sillar-nuevo.exe", false), ("sillar-nuevo.exe", true), ("sillar-anterior.exe", false), ("sillar-anterior.exe", true)] {
            let m = Machine::new(&format!("ocupado-{name}-{joined}"));
            m.publish("0.2.0", "bien");
            let elsewhere = m.root.join("ajeno");
            fs::create_dir_all(&elsewhere).unwrap();
            fs::write(elsewhere.join("dato"), "mio").unwrap();
            if joined {
                junction(&m.at(name), &elsewhere);
            } else {
                fs::create_dir(m.at(name)).unwrap();
            }
            assert_eq!(m.update(), 1);
            assert!(m.said().contains("rechazado Disk"), "{name}");
            assert_eq!((m.running().as_str(), m.state().phase), ("0.1.0", Phase::Idle));
            assert_eq!(fs::read_to_string(elsewhere.join("dato")).unwrap(), "mio");
            fs::remove_dir(m.at(name)).unwrap();
        }

        // Sin poder escribir la anterior nueva, la que habia se queda entera y se puede volver.
        let m = Machine::new("sin-sitio");
        m.publish("0.2.0", "bien");
        assert_eq!(m.update(), 0);
        let kept = fs::read(m.at("sillar-anterior.exe")).unwrap();
        m.publish("0.3.0", "bien");
        // Hacen falta tres arranques buenos.
        assert_eq!((m.start(), m.start()), (0, 0));
        fs::create_dir(m.at("sillar-anterior.exe.new")).unwrap();
        m.said();
        assert_eq!(m.launch(&m.exe(), &["--actualizar"]), 1);
        assert!(m.said().contains("rechazado Disk"));
        // Y no se vuelve a ensayar en cada arranque.
        assert_eq!(m.launch(&m.exe(), &["--actualizar"]), 1);
        let again = m.said();
        assert!(again.contains("rechazado NotYet") && !again.contains("ensayo"), "{again}");
        assert!(fs::read(m.at("sillar-anterior.exe")).unwrap() == kept);
        assert_eq!((m.running().as_str(), m.state().phase), ("0.2.0", Phase::Trial));
        fs::remove_dir(m.at("sillar-anterior.exe.new")).unwrap();
        // Restos de un corte a media copia.
        fs::write(m.at("sillar-anterior.exe.new"), "a medias").unwrap();
        assert_eq!(m.start(), 0);
        assert!(!m.at("sillar-anterior.exe.new").exists() && !m.at("sillar-nuevo.exe").exists());

        // La carpeta del programa o la de las descargas convertidas en union.
        for parts in [&["programas", "Sillar"][..], &["actualizaciones"][..]] {
            let folder = parts.join("-");
            let m = Machine::new(&format!("union-{folder}"));
            m.publish("0.2.0", "bien");
            let link = parts.iter().fold(m.root.clone(), |p, part| p.join(part));
            let real = m.root.join("de-verdad");
            fs::rename(&link, &real).unwrap();
            junction(&link, &real);
            let why = sillar_upgrade::prepare(&mut m.env()).err().unwrap();
            assert!(matches!(why, Refused::Disk(_) | Refused::Nothing), "{folder}: {why:?}");
            assert!(!real.join("sillar-nuevo.exe").exists() && !m.at("sillar-nuevo.exe").exists());
            fs::remove_dir(&link).unwrap();
        }
    }

    /// Instala la 0.2.0, que pasa el ensayo y muere al arrancar, y la arranca hasta las tres veces.
    fn broken(name: &str) -> (Machine, Vec<u8>, Vec<u8>) {
        let m = Machine::new(name);
        let old = fs::read(m.exe()).unwrap();
        let new = m.publish("0.2.0", "muere");
        m.update();
        assert_eq!(m.running(), "0.2.0");
        // Con otra copia abierta un arranque no cuenta.
        m.set("abierto", "");
        for _ in 0..3 {
            assert_eq!(m.start(), 3);
        }
        fs::remove_file(m.root.join("abierto")).unwrap();
        assert_eq!(m.state().tries, 1);
        for tries in [2, 3] {
            assert_eq!(m.start(), 3);
            assert_eq!((m.state().tries, m.state().phase), (tries, Phase::Trial));
        }
        m.said();
        (m, old, new)
    }

    fn rollback() {
        let (m, old, _) = broken("volver");
        assert_eq!(m.start(), 0);
        assert_eq!(m.said(), "arranca 0.2.0 \nvuelve\nactivar 0.1.0\narranca 0.1.0 \naviso vuelta 0.2.0\nbien 0.1.0\n");
        // Se cuenta una vez.
        assert_eq!(m.state().notice, None);
        m.whole(&[&old]);
        assert_eq!((m.registered().as_str(), m.state().phase), ("0.1.0", Phase::Idle));
        assert_eq!(m.state().bad, [Version::parse("0.2.0").unwrap()]);
        assert_eq!(fs::read_to_string(m.at("LICENSE")).unwrap(), "licencia 0.1.0");
        assert!(!m.at("sillar-anterior.exe").exists());
        // La mala no se reintenta, tampoco anunciada otra vez con un numero mayor.
        for _ in 0..2 {
            assert_eq!(m.update(), 1);
            assert!(m.said().contains("rechazado Bad"));
            m.publish("0.2.0", "muere");
            m.days(3);
        }
        // Una version posterior si.
        let fixed = m.publish("0.3.0", "bien");
        assert_eq!(m.update(), 0);
        m.whole(&[&fixed]);
    }

    fn cuts() {
        use Step::*;
        for step in [Copied, Tried, Saved, Marked, Launched, Waited, Renamed, Recorded, Registered] {
            let m = Machine::new(&format!("corte-{step:?}"));
            let old = fs::read(m.exe()).unwrap();
            let new = m.publish("0.2.0", "bien");
            m.set("corte", &format!("{step:?}"));
            m.update();
            assert!(m.said().contains(&format!("corte {step:?}")), "no se ha cortado en {step:?}");
            m.whole(&[&old, &new]);
            assert_eq!(m.start(), 0, "{step:?}");
            let version = m.running();
            assert!(m.said().contains(&format!("bien {version}")), "{step:?}");
            assert_eq!(m.registered(), version, "{step:?}");
            assert!(!m.at("sillar-nuevo.exe").exists(), "{step:?}");
            if version == "0.1.0" {
                assert_eq!(m.state().phase, Phase::Idle, "{step:?}");
                m.days(1);
                assert_eq!(m.update(), 0, "{step:?}: {}", m.log());
            }
            m.whole(&[&new]);
            let state = m.state();
            assert_eq!((state.phase, state.tries, m.registered().as_str()), (Phase::Trial, 0, "0.2.0"), "{step:?}");
            assert!(fs::read(m.at("sillar-anterior.exe")).unwrap() == old, "{step:?}");
        }
    }

    fn cuts_going_back() {
        use Step::*;
        for step in [Marked, Launched, Waited, Renamed, Recorded, Registered] {
            let (m, old, new) = broken(&format!("vuelta-{step:?}"));
            m.set("corte", &format!("{step:?}"));
            m.start();
            let first = m.said();
            assert!(first.contains(&format!("corte {step:?}")), "no se ha cortado en {step:?}");
            m.whole(&[&old, &new]);
            // Como mucho un arranque mas lo termina.
            m.start();
            m.whole(&[&old]);
            assert_eq!(m.start(), 0, "{step:?}");
            assert_eq!((m.registered().as_str(), m.state().phase), ("0.1.0", Phase::Idle), "{step:?}");
            assert_eq!(m.state().bad, [Version::parse("0.2.0").unwrap()], "{step:?}");
            // El aviso llega, se corte donde se corte.
            let all = first + &m.log();
            assert!(all.contains("aviso vuelta 0.2.0"), "{step:?}: {all}");
        }
        // La que vuelve tampoco llega nunca: la mala sigue abriendose en vez de dar vueltas.
        let (m, _, new) = broken("vuelta-imposible");
        for _ in 0..3 {
            m.set("corte", "Waited");
            m.start();
        }
        m.said();
        assert_eq!(m.start(), 3);
        assert_eq!(m.said(), "arranca 0.2.0 \n");
        m.whole(&[&new]);
    }

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    /// Lo abre sin dejar que nadie mas lo abra, como puede hacer un antivirus.
    fn grab(path: &Path) -> fs::File {
        OpenOptions::new().read(true).share_mode(0).open(path).unwrap()
    }

    fn sessions() {
        let m = Machine::new("sesiones");
        m.publish("0.2.0", "bien");
        // El cerrojo con nombre de otra sesion de Windows no se ve desde esta.
        let (mut here, mut there) = (m.env(), m.env());
        there.lock.push_str("-otra");
        let prepared = sillar_upgrade::prepare(&mut here).unwrap();
        assert_eq!(sillar_upgrade::prepare(&mut there).err(), Some(Refused::Busy));
        drop(prepared);
        assert!(sillar_upgrade::prepare(&mut there).is_ok());
    }

    fn unreadable() {
        let m = Machine::new("ilegible");
        m.publish("0.2.0", "bien");
        let mut state = State::default();
        state.condemn(version("0.2.0"));
        fs::write(m.at("cambio.estado"), state.encode()).unwrap();
        let held = grab(&m.at("cambio.estado"));
        assert_eq!(sillar_upgrade::ready(&m.env()), None);
        let why = sillar_upgrade::prepare(&mut m.env()).err();
        assert!(matches!(why, Some(Refused::Disk(_))), "{why:?}");
        drop(held);
        assert_eq!(sillar_upgrade::prepare(&mut m.env()).err(), Some(Refused::Bad));
    }

    fn previous_busy() {
        let (m, old, new) = broken("anterior-ocupada");
        m.set("corte", "Marked");
        assert_eq!(m.start(), 99);
        let held = grab(&m.at("sillar-anterior.exe"));
        assert_eq!(m.start(), 3);
        assert_eq!(m.state().phase, Phase::Returning);
        m.whole(&[&new]);
        drop(held);
        m.start();
        m.whole(&[&old]);
    }

    fn clicks() {
        let m = Machine::new("pulsaciones");
        m.publish("0.2.0", "bien");
        assert_eq!(m.update(), 0);
        // El icono pulsado otra vez antes de que salga la primera ventana.
        let click = |after: u64| {
            let mut env = env(&m.root, &m.exe(), "0.2.0");
            env.now = NOW + after;
            assert!(matches!(sillar_upgrade::startup(&mut env, &[]), Startup::Run), "vuelve atras tras {after} s");
            env
        };
        let first = click(0);
        for _ in 0..4 {
            click(1);
        }
        assert_eq!(m.state().tries, 1);
        // La primera sigue sin ventana pasados unos minutos: esta colgada y el siguiente si cuenta.
        click(180);
        assert_eq!(m.state().tries, 2);
        drop(first);
        let mut third = click(181);
        assert_eq!(m.state().tries, 3);
        // Decir dos veces que arranco bien cuenta una.
        let good = m.state().good;
        sillar_upgrade::started_well(&mut third);
        sillar_upgrade::started_well(&mut third);
        assert_eq!((m.state().tries, m.state().good), (0, good + 1));
    }

    fn unfinished() {
        let m = Machine::new("sin-acabar");
        let old = fs::read(m.exe()).unwrap();
        m.publish("0.2.0", "bien");
        // El que activa muere cada vez antes de decir nada.
        for n in 1..=3 {
            m.set("corte", "Waited");
            m.update();
            assert!(m.said().contains("corte Waited"), "{n}");
            assert_eq!(m.start(), 0);
            m.set("reloj", &(NOW + n * 3601).to_string());
        }
        assert_eq!(m.state().bad, [version("0.2.0")]);
        assert_eq!(m.update(), 1);
        assert!(m.said().contains("rechazado Bad"));
        m.whole(&[&old]);
    }

    fn put_off() {
        for (name, mode, free, why) in [
            ("bloqueo", "bloqueada", u64::MAX, Trial::Blocked),
            ("lleno", "ensayo-lleno", u64::MAX, Trial::NoSpace),
            ("sin-libre", "ensayo-muere", 0, Trial::NoSpace),
        ] {
            let m = Machine::new(name);
            m.set("libre", &free.to_string());
            m.publish("0.2.0", mode);
            // Mas veces de las que harian falta para condenar una que muere.
            for attempt in 0..4 {
                assert_eq!(m.update(), 1);
                assert!(m.said().contains(&format!("rechazado Trial({why:?})")), "{name} {attempt}");
                m.nothing_changed();
                m.days(6);
                assert_eq!(m.update(), 1);
                assert!(m.said().contains("rechazado NotYet"), "{name} {attempt}");
                m.days(1);
            }
            let state = m.state();
            assert!(state.bad.is_empty(), "{name}");
            let told = (why == Trial::Blocked).then(|| Notice::Blocked(version("0.2.0")));
            assert_eq!(state.notice, told, "{name}");
            // El arranque siguiente lo cuenta, una vez.
            assert_eq!(m.start(), 0);
            assert_eq!(m.said().contains("aviso bloqueada 0.2.0"), told.is_some(), "{name}");
            assert_eq!(m.state().notice, None);
        }
    }

    fn third_start() {
        let m = Machine::new("sin-sesion");
        m.publish("0.2.0", "bien");
        assert_eq!(m.update(), 0);
        let skips = |after: u64| {
            let mut env = env(&m.root, &m.exe(), "0.2.0");
            env.now = NOW + after;
            assert!(matches!(sillar_upgrade::startup(&mut env, &[]), Startup::Run));
            env.skip_session
        };
        // Dos que no llegan, y el tercero sin sesion.
        assert_eq!((skips(1000), skips(2000), skips(3000)), (false, false, true));
        assert_eq!(m.state().tries, 3);
    }

    fn given_up() {
        let (m, old, _) = broken("abandono");
        m.set("corte", "Marked");
        assert_eq!(m.start(), 99);
        assert_eq!(m.state().phase, Phase::Returning);
        // Algo sujeta la anterior y la vuelta no se consigue.
        let held = grab(&m.at("sillar-anterior.exe"));
        m.days(2);
        assert_eq!(m.start(), 3);
        assert_eq!(m.state().phase, Phase::Returning);
        m.days(1);
        assert_eq!(m.start(), 3);
        assert_eq!((m.state().phase, m.state().bad), (Phase::Idle, vec![version("0.2.0")]));
        drop(held);
        assert_eq!(m.start(), 3);
        assert!(m.at("sillar-anterior.exe").exists(), "es la unica que se sabe que arranca");
        // Entra una posterior; si tampoco arranca, se vuelve a la buena, no a la rota.
        m.publish("0.3.0", "muere");
        m.update();
        assert_eq!(m.running(), "0.3.0");
        assert!(fs::read(m.at("sillar-anterior.exe")).unwrap() == old);
        for _ in 0..2 {
            m.days(1);
            m.start();
        }
        m.days(1);
        assert_eq!(m.start(), 0);
        m.whole(&[&old]);
        assert_eq!(m.state().bad, [version("0.2.0"), version("0.3.0")]);
    }

    fn three_good() {
        let m = Machine::new("tres-buenos");
        m.publish("0.2.0", "bien");
        assert_eq!(m.update(), 0);
        m.publish("0.3.0", "bien");
        let env = || env(&m.root, &m.exe(), "0.2.0");
        for good in 1..3 {
            assert_eq!(m.state().good, good);
            assert_eq!(sillar_upgrade::ready(&env()), None, "{good}");
            assert_eq!(sillar_upgrade::prepare(&mut env()).err(), Some(Refused::NotYet), "{good}");
            assert_eq!(m.start(), 0);
        }
        assert_eq!(sillar_upgrade::ready(&env()), Some(version("0.3.0")));
    }

    fn keeper_installs() {
        let m = Machine::new("al-arrancar");
        // Sin claves raiz y sin cambio apuntado no se toca ni el registro.
        Fake(m.root.clone()).set_string(UNINSTALL, "DisplayVersion", "0.0.1").unwrap();
        let mut keyless = m.env();
        keyless.trust = sillar_update::TRUST;
        assert!(Keeper::with(keyless, &[]).is_some());
        assert_eq!((m.registered().as_str(), m.at("cambio.estado").exists()), ("0.0.1", false));
        Fake(m.root.clone()).set_string(UNINSTALL, "DisplayVersion", "0.1.0").unwrap();
        let new = m.publish("0.2.0", "bien");
        // Apagado, nada.
        let state = m.root.join("actualizaciones").join("estado");
        let on = fs::read_to_string(&state).unwrap();
        fs::write(&state, on.replace("activado si", "activado no")).unwrap();
        assert_eq!(m.launch(&m.exe(), &["--keeper"]), 0);
        assert_eq!(m.said(), "abierto 0.1.0 --keeper\n");
        fs::write(&state, on).unwrap();
        // Con otra copia abierta tampoco.
        m.set("abierto", "");
        assert_eq!(m.launch(&m.exe(), &["--keeper"]), 0);
        assert_eq!(m.said(), "abierto 0.1.0 --keeper\n");
        fs::remove_file(m.root.join("abierto")).unwrap();
        // Antes de abrir nada se cambia, y la nueva abre con lo mismo que se pidio.
        assert_eq!(m.launch(&m.exe(), &["--keeper", "una pagina"]), 0);
        assert_eq!(m.said(), "ensayo 0.2.0\nactivar 0.2.0\nabierto 0.2.0 --keeper|una pagina\n");
        m.whole(&[&new]);
        assert_eq!((m.state().tries, m.state().good), (0, 1));
    }

    fn keeper_relaunches() {
        for (name, mode, opens) in [("reinicia", "bien", "0.2.0"), ("reinicia-mal", "ensayo-muere", "0.1.0")] {
            let m = Machine::new(name);
            let mut first = Command::new(m.exe());
            first.args(["--keeper", "--incognito", "una pagina"]).stdin(Stdio::piped()).stdout(Stdio::null()).creation_flags(NO_WINDOW);
            let mut first = first.spawn().unwrap();
            wait_for(|| m.log().contains("abierto"));
            m.said();
            // Llega mientras esta abierto.
            m.publish("0.2.0", mode);
            m.set("reiniciar", "");
            drop(first.stdin.take());
            first.wait().unwrap();
            // Sin las direcciones ni incognito: lo abierto vuelve con la sesion.
            let reopened = format!("abierto {opens} --keeper\n");
            wait_for(|| m.log().contains(&reopened));
            let said = m.said();
            assert!(said.starts_with("lista Some(\"0.2.0\")\nensayo 0.2.0\n") && said.ends_with(&reopened), "{name}: {said}");
            assert_eq!(said.matches("abierto").count(), 1, "{said}");
            assert_eq!(m.running(), opens);
        }
    }

    fn keeper_confirms() {
        let m = Machine::new("al-minuto");
        m.publish("0.2.0", "bien");
        assert_eq!(m.update(), 0);
        let open = |after: u64| {
            let mut env = env(&m.root, &m.exe(), "0.2.0");
            env.now = NOW + after;
            Keeper::with(env, &[]).unwrap()
        };
        let counted = || (m.state().tries, m.state().good);
        let mut keeper = open(1000);
        assert!(!keeper.tick(None) && !keeper.tick(Some(Duration::from_secs(59))));
        // Cerrado sin ventana pintada no dice nada.
        keeper.closing(false);
        assert_eq!(counted(), (1, 1));
        assert!(keeper.tick(Some(Duration::from_secs(60))));
        assert_eq!(counted(), (0, 2));
        assert!(!keeper.tick(Some(Duration::from_secs(90))));
        keeper.closing(true);
        assert_eq!(counted(), (0, 2));
        drop(keeper);
        // Cerrado antes del minuto con la ventana ya pintada: cuenta como bueno.
        let mut keeper = open(2000);
        keeper.closing(true);
        assert_eq!(counted(), (0, 3));
    }
}
