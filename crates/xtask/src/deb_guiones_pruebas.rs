//! Los guiones del paquete (`packaging/linux/debian`) sobre un sistema de mentira: una carpeta
//! temporal como raiz (`DPKG_ROOT`) y, delante en el `PATH`, ordenes que solo apuntan lo que se les
//! pide. No tocan el sistema ni necesitan root.

use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use sillar_crypto::fachada;

const PERFIL: &str = "etc/apparmor.d/sillar";
const LOCAL: &str = "etc/apparmor.d/local/sillar";
/// El `conffile` de una version anterior: sin la marca.
const ANTIGUO: &str = "abi <abi/4.0>,\nprofile sillar /opt/sillar/sillar flags=(unconfined) {\n  userns,\n}\n";

/// `apparmor_parser`: el 3 no entiende `abi/4.0`; un `local/sillar` con «roto» estropea a quien lo
/// incluye. Lo que descarga llega por la entrada.
const PARSER: &str = r#"#!/bin/sh
echo "$*" >>"$DPKG_ROOT/parser.log"
if [ "$1" = -R ]; then cat >>"$DPKG_ROOT/descargado"; exit 0; fi
for archivo; do :; done
if [ "$(cat "$DPKG_ROOT/version")" = 3 ] && grep -q '^abi <abi/4.0>' "$archivo"; then exit 1; fi
if grep -q 'include.*<local/sillar>' "$archivo" && grep -qs roto "$DPKG_ROOT/etc/apparmor.d/local/sillar"; then exit 1; fi
exit 0
"#;
const DPKG_QUERY: &str = "#!/bin/sh\ncat \"$DPKG_ROOT/conffiles\" 2>/dev/null || true\n";
const ALTERNATIVES: &str = "#!/bin/sh\necho \"$*\" >>\"$DPKG_ROOT/alternatives.log\"\n";

struct Sistema(PathBuf);

impl Drop for Sistema {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn repositorio(ruta: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join(ruta)
}

fn perfil_nuevo() -> String {
    std::fs::read_to_string(repositorio("packaging/linux/apparmor.d/sillar")).unwrap()
}

impl Sistema {
    /// Recien desempaquetado, con AppArmor `version` en marcha.
    fn nuevo(nombre: &str, version: u32) -> Sistema {
        let raiz = std::env::temp_dir().join(format!("sillar-deb-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let s = Sistema(raiz);
        s.escribir("usr/share/sillar/apparmor/sillar", &perfil_nuevo());
        s.escribir("version", &version.to_string());
        for (orden, guion) in [("apparmor_parser", PARSER), ("dpkg-query", DPKG_QUERY), ("update-alternatives", ALTERNATIVES)] {
            s.escribir(&format!("ordenes/{orden}"), guion);
            std::fs::set_permissions(s.ruta(&format!("ordenes/{orden}")), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::create_dir_all(s.ruta("sys/kernel/security/apparmor")).unwrap();
        std::fs::create_dir_all(s.ruta("etc/apparmor.d")).unwrap();
        s
    }

    fn ruta(&self, r: &str) -> PathBuf {
        self.0.join(r)
    }

    fn escribir(&self, r: &str, texto: &str) {
        std::fs::create_dir_all(self.ruta(r).parent().unwrap()).unwrap();
        std::fs::write(self.ruta(r), texto).unwrap();
    }

    fn leer(&self, r: &str) -> Option<String> {
        std::fs::read_to_string(self.ruta(r)).ok()
    }

    /// Lo que deja en `dpkg` la version que instalaba `texto` como `conffile`.
    fn conffile_antiguo(&self, texto: &str) {
        let md5 = fachada::md5(&[texto.as_bytes()]).unwrap();
        let md5: String = md5.iter().map(|b| format!("{b:02x}")).collect();
        self.escribir("conffiles", &format!(" /etc/apparmor.d/sillar {md5} obsolete\n"));
        self.escribir(PERFIL, texto);
    }

    /// Corre el guion y devuelve lo que dice. Falla si no sale con 0.
    #[allow(clippy::disallowed_methods, reason = "prueba: no hay renderer que herede nada")]
    fn guion(&self, guion: &str, accion: &str) -> String {
        for registro in ["parser.log", "descargado", "alternatives.log"] {
            let _ = std::fs::remove_file(self.ruta(registro));
        }
        // Sin `/usr/sbin`: el `apparmor_parser` de verdad no se alcanza.
        let path = format!("{}:/usr/bin:/bin", self.ruta("ordenes").display());
        let salida = Command::new("/bin/sh")
            .arg(repositorio(&format!("packaging/linux/debian/{guion}")))
            .arg(accion)
            .env_clear()
            .env("PATH", path)
            .env("DPKG_ROOT", &self.0)
            .output()
            .unwrap();
        let dicho = String::from_utf8_lossy(&salida.stderr).into_owned();
        assert!(salida.status.success(), "{guion} {accion}: {dicho}");
        dicho
    }

    fn pidio(&self, orden: &str) -> bool {
        self.leer("parser.log").unwrap_or_default().lines().any(|l| l.starts_with(orden))
    }

    /// Lo que hay en `/etc/apparmor.d`.
    fn en_apparmor_d(&self) -> Vec<String> {
        let mut n: Vec<String> =
            std::fs::read_dir(self.ruta("etc/apparmor.d")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        n.sort();
        n
    }
}

#[test]
fn la_primera_instalacion_lo_pone_y_lo_carga() {
    let s = Sistema::nuevo("primera", 4);
    assert_eq!(s.guion("postinst", "configure"), "");
    assert_eq!(s.leer(PERFIL), Some(perfil_nuevo()));
    assert_eq!(std::fs::metadata(s.ruta(PERFIL)).unwrap().permissions().mode() & 0o777, 0o644);
    assert_eq!(s.en_apparmor_d(), ["sillar"], "sin restos del archivo temporal");
    let registro = s.leer("parser.log").unwrap();
    let ordenes: Vec<&str> = registro.lines().collect();
    assert_eq!(ordenes.len(), 2, "{registro}");
    // Primero se mira la copia de `/usr/share`.
    assert!(ordenes[0].starts_with("-Q -K ") && ordenes[0].ends_with("/usr/share/sillar/apparmor/sillar"), "{registro}");
    assert!(ordenes[1].starts_with("-r -T -W ") && ordenes[1].ends_with("/etc/apparmor.d/sillar"), "{registro}");
    assert_eq!(s.leer("alternatives.log").unwrap().lines().count(), 2);
    // Repetirlo (reinstalar) no cambia nada ni guarda copias.
    s.guion("postinst", "configure");
    assert_eq!(s.en_apparmor_d(), ["sillar"]);

    // En una imagen que se esta montando (sin AppArmor en marcha) y desactivado: puesto, sin cargar.
    let s = Sistema::nuevo("sin-nucleo", 4);
    std::fs::remove_dir_all(s.ruta("sys")).unwrap();
    s.guion("postinst", "configure");
    assert!(s.leer(PERFIL).is_some() && !s.pidio("-r"));
    let s = Sistema::nuevo("desactivado", 4);
    std::fs::create_dir_all(s.ruta("etc/apparmor.d/disable")).unwrap();
    symlink("../sillar", s.ruta("etc/apparmor.d/disable/sillar")).unwrap();
    s.guion("postinst", "configure");
    assert!(s.leer(PERFIL).is_some() && !s.pidio("-r"));
}

#[test]
fn donde_no_se_entiende_no_queda_nada_hasta_que_se_entienda() {
    let s = Sistema::nuevo("viejo", 3);
    s.escribir(LOCAL, "# suyo\n");
    assert!(s.guion("postinst", "configure").contains("cannot read"));
    assert_eq!(s.en_apparmor_d(), ["local"]);
    assert!(!s.pidio("-r") && !s.pidio("-R"));
    // Llega AppArmor 4: el disparador lo pone, sin volver a tocar las alternativas.
    s.escribir("version", "4");
    assert_eq!(s.guion("postinst", "triggered"), "");
    assert_eq!(s.leer(PERFIL), Some(perfil_nuevo()));
    assert!(s.pidio("-r") && s.leer("alternatives.log").is_none());
    // Y si vuelve el 3, se quita lo puesto, lo compilado y lo cargado.
    s.escribir("var/cache/apparmor/sillar", "x");
    s.escribir("var/cache/apparmor/abc.0/sillar", "x");
    s.escribir("version", "3");
    s.guion("postinst", "triggered");
    assert_eq!(s.en_apparmor_d(), ["local"]);
    assert_eq!(s.leer("descargado").as_deref(), Some("profile sillar {\n}\n"));
    assert!(s.leer("var/cache/apparmor/sillar").is_none() && s.leer("var/cache/apparmor/abc.0/sillar").is_none());
    assert_eq!(s.leer(LOCAL).as_deref(), Some("# suyo\n"));

    // Sin `apparmor_parser`: nada, y sin avisos.
    let s = Sistema::nuevo("sin-parser", 4);
    std::fs::remove_file(s.ruta("ordenes/apparmor_parser")).unwrap();
    assert_eq!(s.guion("postinst", "configure"), "");
    assert!(s.en_apparmor_d().is_empty());
}

#[test]
fn al_actualizar_desde_el_conffile() {
    // Sin cambios: se sustituye, o se quita donde no se entiende.
    let s = Sistema::nuevo("conffile", 4);
    s.conffile_antiguo(ANTIGUO);
    assert_eq!(s.guion("postinst", "configure"), "");
    assert_eq!(s.leer(PERFIL), Some(perfil_nuevo()));
    assert_eq!(s.en_apparmor_d(), ["sillar"]);
    let s = Sistema::nuevo("conffile-viejo", 3);
    s.conffile_antiguo(ANTIGUO);
    s.guion("postinst", "configure");
    assert!(s.en_apparmor_d().is_empty());

    // Cambiado por quien administra: se guarda aparte antes de poner el nuevo, y donde no se
    // entiende no se toca (puede ser su adaptacion a ese AppArmor).
    let cambiado = format!("{ANTIGUO}# mio\n");
    let s = Sistema::nuevo("cambiado", 4);
    s.conffile_antiguo(ANTIGUO);
    s.escribir(PERFIL, &cambiado);
    assert!(s.guion("postinst", "configure").contains("sillar.dpkg-bak"));
    assert_eq!(s.leer(PERFIL), Some(perfil_nuevo()));
    assert_eq!(s.leer("etc/apparmor.d/sillar.dpkg-bak"), Some(cambiado.clone()));
    let s = Sistema::nuevo("cambiado-viejo", 3);
    s.conffile_antiguo(ANTIGUO);
    s.escribir(PERFIL, &cambiado);
    s.guion("postinst", "configure");
    assert_eq!(s.leer(PERFIL), Some(cambiado));
    assert_eq!(s.en_apparmor_d(), ["sillar"]);
}

#[test]
fn un_error_en_el_archivo_local_no_quita_el_perfil() {
    let s = Sistema::nuevo("local-roto", 4);
    s.guion("postinst", "configure");
    s.escribir(LOCAL, "roto\n");
    s.guion("postinst", "configure");
    assert_eq!(s.leer(PERFIL), Some(perfil_nuevo()));
    assert!(!s.pidio("-R"));
}

#[test]
fn un_enlace_en_el_sitio_del_perfil_no_se_sigue() {
    let s = Sistema::nuevo("enlace", 4);
    s.escribir("victima", "intacta\n# sillar: puesto por el paquete\n");
    symlink(s.ruta("victima"), s.ruta(PERFIL)).unwrap();
    s.guion("postinst", "configure");
    assert_eq!(s.leer("victima").as_deref(), Some("intacta\n# sillar: puesto por el paquete\n"));
    assert!(!std::fs::symlink_metadata(s.ruta(PERFIL)).unwrap().is_symlink());
    assert_eq!(s.leer(PERFIL), Some(perfil_nuevo()));

    // Tampoco al quitar, ni donde no se entiende.
    for (version, guion, accion) in [(4, "postrm", "purge"), (3, "postinst", "configure")] {
        let s = Sistema::nuevo("enlace-quitar", version);
        s.escribir("victima", "intacta\n# sillar: puesto por el paquete\n");
        symlink(s.ruta("victima"), s.ruta(PERFIL)).unwrap();
        s.guion(guion, accion);
        assert!(s.leer("victima").is_some() && std::fs::symlink_metadata(s.ruta(PERFIL)).unwrap().is_symlink(), "{guion}");
    }
}

#[test]
fn quitar_y_purgar() {
    for accion in ["remove", "purge"] {
        let s = Sistema::nuevo(&format!("quitar-{accion}"), 4);
        s.guion("postinst", "configure");
        s.escribir(LOCAL, "# suyo\n");
        s.escribir("var/cache/apparmor/abc.0/sillar", "x");
        // Una actualizacion no quita nada.
        s.guion("postrm", "upgrade");
        assert!(s.leer(PERFIL).is_some() && !s.pidio("-R"));
        s.guion("postrm", accion);
        assert_eq!(s.en_apparmor_d(), ["local"], "{accion}");
        assert_eq!(s.leer("descargado").as_deref(), Some("profile sillar {\n}\n"));
        assert!(s.leer("var/cache/apparmor/abc.0/sillar").is_none());
        assert_eq!(s.leer(LOCAL).as_deref(), Some("# suyo\n"));
        // La copia de un `conffile` cambiado se queda al quitar y se va al purgar.
        s.escribir("etc/apparmor.d/sillar.dpkg-bak", "x");
        s.guion("postrm", "remove");
        assert_eq!(s.en_apparmor_d(), ["local", "sillar.dpkg-bak"]);
        s.guion("postrm", "purge");
        assert_eq!(s.en_apparmor_d(), ["local"]);
    }
    // Lo que no puso el paquete se queda.
    let s = Sistema::nuevo("ajeno", 4);
    s.escribir(PERFIL, "de otro\n");
    s.guion("postrm", "purge");
    assert_eq!(s.leer(PERFIL).as_deref(), Some("de otro\n"));
    assert!(!s.pidio("-R"));
}
