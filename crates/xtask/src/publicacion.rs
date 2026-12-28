//! `cargo x publicacion`: preparar, firmar, comprobar, renovar y detener el manifiesto de las
//! actualizaciones. Verifica con el mismo codigo que el navegador (`sillar-update`). Nada sale de
//! la maquina: subir el manifiesto es cosa de quien publica.

use std::path::Path;

use sillar_crypto::fachada;
use sillar_update::{
    Artifact, Authorization, MAX_ARTIFACT, Manifest, PRODUCT, STABLE, Seen, TRUST, Trust, Verified, Version, WINDOWS_X64, sign_manifest, verify,
};

use crate::claves::{Argumentos, Consola, Tipo, crear, desbloquear, hex, publica_de};
use crate::{proceso, toml};

/// Lo que vale un manifiesto desde que se emite; se renueva a la mitad.
const VALIDEZ: u64 = 60 * 24 * 3600;
const RAMPA_HORAS: u32 = 72;
/// Lo que puede ir adelantado el reloj de quien firmo respecto al de quien comprueba.
const HOLGURA: u64 = 24 * 3600;
/// El Windows mas viejo en el que se instala.
const WINDOWS_MIN: &str = "10.0.22000";
pub(crate) const REPOSITORIO: &str = "https://github.com/sillar-dev/Sillar";

const USO: &str = "cargo x publicacion preparar|firmar|comprobar|renovar|detener (ver `cargo x ayuda`)";

pub fn ejecutar(raiz: &Path, args: &[String], c: &mut dyn Consola, ahora: u64) -> Result<(), String> {
    let resto = args.get(1..).unwrap_or_default();
    match args.first().map(String::as_str) {
        Some("preparar") => preparar(raiz, resto, c, ahora),
        Some("firmar") => firmar(raiz, resto, c, ahora),
        Some("comprobar") => comprobar(resto, c, ahora),
        Some("renovar") => repetir(raiz, resto, c, ahora, false),
        Some("detener") => repetir(raiz, resto, c, ahora, true),
        _ => Err(USO.into()),
    }
}

/// En quien se confia: las publicas de `--raices <carpeta>` o las del programa.
fn confianza(a: &Argumentos) -> Result<Trust, String> {
    let Some(carpeta) = a.opcion("--raices") else {
        if TRUST.roots.iter().all(Option::is_none) {
            return Err("las raices estan sin definir en este programa: pasa --raices <carpeta con raiz-a.publica y raiz-b.publica>".into());
        }
        return Ok(TRUST);
    };
    let mut raices = [None, None];
    for (r, tipo) in raices.iter_mut().zip([Tipo::RaizA, Tipo::RaizB]) {
        let ruta = Path::new(carpeta).join(format!("{}.publica", tipo.nombre()));
        if ruta.exists() {
            *r = Some(publica_de(&ruta.to_string_lossy())?);
        }
    }
    if raices.iter().all(Option::is_none) {
        return Err(format!("{carpeta} no tiene raiz-a.publica ni raiz-b.publica"));
    }
    Ok(Trust { roots: raices, ..TRUST })
}

/// La version de `[workspace.package]`.
pub(crate) fn version_del_proyecto(raiz: &Path) -> Result<Version, String> {
    let texto = std::fs::read_to_string(raiz.join("Cargo.toml")).map_err(|e| format!("Cargo.toml: {e}"))?;
    toml::leer(&texto)
        .iter()
        .find(|e| e.tabla == ["workspace", "package"] && e.clave == ["version"])
        .and_then(|e| e.valor.cadena())
        .and_then(Version::parse)
        .ok_or_else(|| "Cargo.toml no tiene una version MAYOR.MENOR.PARCHE en [workspace.package]".into())
}

fn leer(ruta: &str) -> Result<Vec<u8>, String> {
    std::fs::read(ruta).map_err(|e| format!("{ruta}: {e}"))
}

/// Tamano y SHA-256 de lo que se va a descargar.
fn medir(ruta: &str) -> Result<(u64, [u8; 32]), String> {
    let tamano = std::fs::metadata(ruta).map_err(|e| format!("{ruta}: {e}"))?.len();
    if tamano == 0 || tamano > MAX_ARTIFACT {
        return Err(format!("{ruta}: {tamano} bytes; se admite de 1 a {MAX_ARTIFACT}"));
    }
    let datos = leer(ruta)?;
    Ok((datos.len() as u64, fachada::sha256(&datos)))
}

/// Comprueba las firmas de un manifiesto ya publicado, aunque haya caducado.
fn anterior(ruta: &str, trust: &Trust) -> Result<Verified, String> {
    verify(&leer(ruta)?, trust, STABLE, WINDOWS_X64, &Seen::default(), 0).map_err(|e| format!("{ruta}: {e}"))
}

/// La autorizacion con la que llega un manifiesto ya verificado: su segunda linea.
fn autorizacion_de(ruta: &str) -> Result<Authorization, String> {
    let datos = leer(ruta)?;
    let linea = datos.split(|&b| b == b'\n').nth(1).and_then(|l| std::str::from_utf8(l).ok()).ok_or_else(|| format!("{ruta}: sin autorizacion"))?;
    Authorization::parse_line(linea).map_err(|e| format!("{ruta}: {e}"))
}

/// Ano, mes y dia en UTC (el algoritmo civil de H. Hinnant).
pub(crate) fn civil(segundos: u64) -> (u64, u64, u64) {
    let dias = segundos / 86_400 + 719_468;
    let (era, d) = (dias / 146_097, dias % 146_097);
    let a = (d - d / 1_460 + d / 36_524 - d / 146_096) / 365;
    let del_ano = d - (365 * a + a / 4 - a / 100);
    let m = (5 * del_ano + 2) / 153;
    let dia = del_ano - (153 * m + 2) / 5 + 1;
    let mes = if m < 10 { m + 3 } else { m - 9 };
    let ano = era * 400 + a + u64::from(mes <= 2);
    (ano, mes, dia)
}

/// `AAAA-MM-DD HH:MM UTC`.
fn fecha(segundos: u64) -> String {
    let (ano, mes, dia) = civil(segundos);
    format!("{ano:04}-{mes:02}-{dia:02} {:02}:{:02} UTC", segundos / 3600 % 24, segundos / 60 % 60)
}

fn resumen(m: &Manifest, c: &mut dyn Consola) {
    c.decir(&format!("Version {} (serie {}), canal {}, producto {}", m.version, m.serial, m.channel, m.product));
    c.decir(&format!("Emitido {}; caduca {}; version publicada {}", fecha(m.issued), fecha(m.expires), fecha(m.published)));
    let urgente = if m.urgent { ", URGENTE" } else { "" };
    let detenido = if m.stopped { ", DETENIDO: no se distribuye" } else { "" };
    c.decir(&format!("Rampa de {} h{urgente}{detenido}; Windows {} o posterior; notas {}", m.rollout_hours, m.windows_min, m.notes));
    for a in &m.artifacts {
        c.decir(&format!("{}: {} bytes, sha256 {}\n  {}", a.platform, a.size, hex(&a.sha256), a.url));
    }
}

/// El commit de la etiqueta en este clon, para compararlo con el que se ha construido.
fn commit(raiz: &Path, v: Version) -> String {
    let mut git = proceso::programa("git");
    git.current_dir(raiz).args(["rev-parse", "--verify", "--quiet", "--short=12", &format!("v{v}^{{commit}}")]);
    let (bien, salida) = proceso::capturar(&mut git);
    if bien { salida.trim().to_string() } else { "la etiqueta no esta en este clon".into() }
}

fn preparar(raiz: &Path, args: &[String], c: &mut dyn Consola, ahora: u64) -> Result<(), String> {
    let con_valor = ["--artefacto", "--anterior", "--salida", "--notas", "--url", "--windows-min", "--rampa-horas", "--raices"];
    let a = Argumentos::leer(args, &con_valor, &["--primera", "--urgente"])?;
    let [etiqueta] = a.sueltos.as_slice() else { return Err("falta la etiqueta: cargo x publicacion preparar v<version> ...".into()) };
    let version = version_del_proyecto(raiz)?;
    if *etiqueta != format!("v{version}") {
        return Err(format!("la etiqueta {etiqueta} no es la version de Cargo.toml (v{version})"));
    }
    let artefacto = a.exige("--artefacto")?;
    let salida = Path::new(a.exige("--salida")?);
    let (serie, publicado) = match (a.opcion("--anterior"), a.bandera("--primera")) {
        (Some(ruta), false) => {
            let previo = anterior(ruta, &confianza(&a)?)?.manifest;
            if version < previo.version {
                return Err(format!("la version {version} es anterior a la publicada, {}", previo.version));
            }
            if ahora < previo.issued {
                return Err("el reloj va por detras del manifiesto anterior".into());
            }
            let serie = previo.serial.checked_add(1).ok_or("la serie no puede subir mas")?;
            (serie, if version == previo.version { previo.published } else { ahora })
        }
        (None, true) => (1, ahora),
        _ => return Err("hace falta --anterior <manifiesto publicado> (la serie sigue a la suya) o --primera, una de las dos".into()),
    };
    let nombre = Path::new(artefacto).file_name().and_then(|n| n.to_str()).ok_or("el artefacto no tiene nombre")?;
    let (tamano, sha256) = medir(artefacto)?;
    let urgente = a.bandera("--urgente");
    let rampa_horas = match a.opcion("--rampa-horas") {
        Some(t) => t.parse().map_err(|_| "--rampa-horas es un numero de horas")?,
        None if urgente => 0,
        None => RAMPA_HORAS,
    };
    let m = Manifest {
        product: PRODUCT.into(),
        channel: STABLE.into(),
        serial: serie,
        issued: ahora,
        expires: ahora + VALIDEZ,
        version,
        published: publicado,
        windows_min: Version::parse(a.opcion("--windows-min").unwrap_or(WINDOWS_MIN)).ok_or("--windows-min es MAYOR.MENOR.PARCHE")?,
        rollout_hours: rampa_horas,
        urgent: urgente,
        stopped: false,
        notes: a.opcion("--notas").map_or_else(|| format!("{REPOSITORIO}/releases/tag/{etiqueta}"), String::from),
        artifacts: vec![Artifact {
            platform: WINDOWS_X64.into(),
            size: tamano,
            sha256,
            url: a.opcion("--url").map_or_else(|| format!("{REPOSITORIO}/releases/download/{etiqueta}/{nombre}"), String::from),
        }],
    };
    let cuerpo = m.to_body();
    Manifest::parse(&cuerpo).map_err(|e| format!("lo preparado no es valido: {e}"))?;
    crear(salida, cuerpo.as_bytes())?;
    resumen(&m, c);
    c.decir(&format!("Cuerpo sin firmar: {}", salida.display()));
    Ok(())
}

/// Lo que hace falta para firmar, ya comprobado antes de pedir ninguna frase.
struct Firmante {
    autorizacion: Authorization,
    trust: Trust,
}

impl Firmante {
    fn leer(a: &Argumentos) -> Result<Firmante, String> {
        let ruta = a.exige("--autorizacion")?;
        let texto = String::from_utf8(leer(ruta)?).map_err(|_| format!("{ruta}: no es texto"))?;
        let autorizacion = Authorization::parse_line(texto.trim_end()).map_err(|e| format!("{ruta}: {e}"))?;
        let trust = confianza(a)?;
        let raiz = trust.roots[autorizacion.root as usize];
        if !raiz.is_some_and(|r| autorizacion.signed_by(&r)) {
            return Err(format!("{ruta}: no la firma la raiz {}", autorizacion.root.name()));
        }
        Ok(Firmante { autorizacion, trust })
    }

    /// Ensena lo que se va a firmar, lo confirma, pide la frase y escribe el manifiesto.
    fn firmar(&self, raiz: &Path, a: &Argumentos, cuerpo: &str, c: &mut dyn Consola, ahora: u64) -> Result<(), String> {
        let m = Manifest::parse(cuerpo).map_err(|e| e.to_string())?;
        // El analizador salta lo que no conoce; aqui no se firma nada que no se vaya a ensenar.
        if m.to_body() != cuerpo {
            return Err("el cuerpo no es como lo escribe `preparar` (lleva lineas de mas o en otro orden): no se firma lo que no se ensena".into());
        }
        let clave = a.exige("--clave")?;
        let salida = Path::new(a.exige("--salida")?);
        if salida.exists() {
            return Err(format!("{} ya existe", salida.display()));
        }
        resumen(&m, c);
        c.decir(&format!("Commit de v{}: {}", m.version, commit(raiz, m.version)));
        c.decir(&format!("Clave de publicacion {} (epoca {})", hex(&self.autorizacion.key), self.autorizacion.epoch));
        if c.respuesta(&format!("Escribe la version ({}) para firmar", m.version))? != m.version.to_string() {
            return Err("no se ha firmado nada".into());
        }
        let abierta = desbloquear(clave, c)?;
        if abierta.tipo != Tipo::Publicacion {
            return Err(format!("{clave} no es una clave de publicacion"));
        }
        let firmado = sign_manifest(cuerpo, &self.autorizacion, &abierta.semilla).map_err(|e| e.to_string())?;
        // Lo que no aceptaria el navegador no se escribe.
        verify(&firmado, &self.trust, STABLE, WINDOWS_X64, &Seen::default(), ahora).map_err(|e| format!("lo firmado no vale: {e}"))?;
        crear(salida, &firmado)?;
        c.decir(&format!("Manifiesto firmado: {}", salida.display()));
        Ok(())
    }
}

const OPCIONES_DE_FIRMA: [&str; 4] = ["--clave", "--autorizacion", "--salida", "--raices"];

fn firmar(raiz: &Path, args: &[String], c: &mut dyn Consola, ahora: u64) -> Result<(), String> {
    let a = Argumentos::leer(args, &OPCIONES_DE_FIRMA, &[])?;
    let [ruta] = a.sueltos.as_slice() else { return Err("falta el cuerpo: cargo x publicacion firmar <cuerpo> ...".into()) };
    let cuerpo = String::from_utf8(leer(ruta)?).map_err(|_| format!("{ruta}: no es texto"))?;
    Firmante::leer(&a)?.firmar(raiz, &a, &cuerpo, c, ahora)
}

/// `renovar` y `detener`: el mismo contenido con otra serie y otras fechas.
fn repetir(raiz: &Path, args: &[String], c: &mut dyn Consola, ahora: u64, detener: bool) -> Result<(), String> {
    let a = Argumentos::leer(args, &OPCIONES_DE_FIRMA, &[])?;
    let [ruta] = a.sueltos.as_slice() else { return Err("falta el manifiesto publicado".into()) };
    let firmante = Firmante::leer(&a)?;
    let previo = anterior(ruta, &firmante.trust)?;
    if firmante.autorizacion.epoch < previo.epoch {
        return Err(format!("la autorizacion es de la epoca {} y el manifiesto de la {}", firmante.autorizacion.epoch, previo.epoch));
    }
    // Una clave nueva solo sirve si deja fuera a la anterior: con la misma epoca valen las dos.
    let antes = autorizacion_de(ruta)?;
    let otra_clave = firmante.autorizacion.key != antes.key;
    if otra_clave && firmante.autorizacion.epoch == previo.epoch {
        return Err("la clave es otra y la epoca la misma: la anterior seguiria valiendo; autorizala con una epoca mayor".into());
    }
    // Lo firmado antes de cambiar de clave puede ser de quien la robo: no se vuelve a firmar tal
    // cual para que se distribuya. Detenerlo si.
    if !detener && (otra_clave || firmante.autorizacion.epoch != previo.epoch) {
        return Err(
            "no se renueva lo que firmo otra clave u otra epoca: prepara la version otra vez desde el instalador (preparar --anterior) y firmala".into()
        );
    }
    let mut m = previo.manifest;
    if ahora < m.issued {
        return Err("el reloj va por detras del manifiesto anterior".into());
    }
    m.serial = m.serial.checked_add(1).ok_or("la serie no puede subir mas")?;
    m.issued = ahora;
    m.expires = ahora + VALIDEZ;
    m.stopped |= detener;
    firmante.firmar(raiz, &a, &m.to_body(), c, ahora)
}

fn comprobar(args: &[String], c: &mut dyn Consola, ahora: u64) -> Result<(), String> {
    let a = Argumentos::leer(args, &["--artefacto", "--raices"], &[])?;
    let [ruta] = a.sueltos.as_slice() else { return Err("falta el manifiesto: cargo x publicacion comprobar <manifiesto>".into()) };
    let v = verify(&leer(ruta)?, &confianza(&a)?, STABLE, WINDOWS_X64, &Seen::default(), ahora).map_err(|e| format!("{ruta}: {e}"))?;
    resumen(&v.manifest, c);
    // El navegador toma lo emitido como la hora minima: un manifiesto fechado en el futuro dejaria
    // fuera a los que se firmen despues, hasta que llegue esa fecha.
    let ultima = v.manifest.issued.max(v.manifest.published);
    if ultima > ahora.saturating_add(HOLGURA) {
        return Err(format!("{ruta}: fechado en el futuro ({}); NO lo publiques: revisa el reloj del equipo que lo preparo o lo firmo", fecha(ultima)));
    }
    if let Some(artefacto) = a.opcion("--artefacto") {
        let (tamano, sha256) = medir(artefacto)?;
        if (tamano, sha256) != (v.artifact().size, v.artifact().sha256) {
            return Err(format!("{artefacto} no es el del manifiesto: {tamano} bytes, sha256 {}", hex(&sha256)));
        }
        c.decir(&format!("{artefacto} coincide en tamano y SHA-256"));
    }
    c.decir(&format!("Vale (epoca {}); le quedan {} dias", v.epoch, v.manifest.expires.saturating_sub(ahora) / 86_400));
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::claves::pruebas::{Carpeta, FRASE, Guion, nueva_de_prueba};
    use std::path::PathBuf;

    const HOY: u64 = 1_800_000_000;

    /// Las claves, un instalador de mentira y un proyecto con su version.
    fn montar(nombre: &str) -> (Carpeta, PathBuf) {
        let d = Carpeta::new(nombre);
        for tipo in ["raiz-a", "publicacion"] {
            nueva_de_prueba(&d, tipo);
        }
        let args = ["autorizar", "--raiz", &d.ruta("raiz-a.clave"), "--publica", &d.ruta("publicacion.publica"), "--epoca", "1", "--salida", &d.ruta("auth")];
        crate::claves::ejecutar(&proceso::raiz(), &args.map(String::from), &mut Guion::new(&[FRASE], &[])).unwrap();
        std::fs::write(d.ruta("sillar-setup.exe"), b"un instalador de prueba").unwrap();
        let proyecto = d.0.join("proyecto");
        std::fs::create_dir(&proyecto).unwrap();
        version(&proyecto, "0.3.0");
        (d, proyecto)
    }

    fn version(proyecto: &Path, v: &str) {
        std::fs::write(proyecto.join("Cargo.toml"), format!("[workspace]\n\n[workspace.package]\nversion = \"{v}\"\n")).unwrap();
    }

    /// Ejecuta una orden; `@x` es el archivo `x` de la carpeta.
    fn orden(d: &Carpeta, raiz: &Path, args: &str, frases: &[&str], respuestas: &[&str], ahora: u64) -> (Result<(), String>, String) {
        let args: Vec<String> = args.split(' ').map(|a| a.strip_prefix('@').map_or_else(|| a.to_string(), |f| d.ruta(f))).collect();
        let mut g = Guion::new(frases, respuestas);
        let r = ejecutar(raiz, &args, &mut g, ahora);
        (r, g.dicho)
    }

    const PREPARAR: &str = "preparar v0.3.0 --artefacto @sillar-setup.exe --primera --salida @cuerpo";
    const FIRMAR: &str = "firmar @cuerpo --clave @publicacion.clave --autorizacion @auth --raices @. --salida @m1";

    #[test]
    fn ida_y_vuelta_hasta_el_verificador() {
        let (d, p) = montar("vuelta");
        let (r, dicho) = orden(&d, &p, PREPARAR, &[], &[], HOY);
        r.unwrap();
        assert!(dicho.contains("releases/download/v0.3.0/sillar-setup.exe"), "{dicho}");
        let (r, dicho) = orden(&d, &p, FIRMAR, &[FRASE], &["0.3.0"], HOY);
        r.unwrap();
        assert!(dicho.contains("23 bytes") && dicho.contains("la etiqueta no esta en este clon"), "{dicho}");
        let (r, dicho) = orden(&d, &p, "comprobar @m1 --raices @. --artefacto @sillar-setup.exe", &[], &[], HOY + 86_400);
        r.unwrap();
        assert!(dicho.contains("le quedan 59 dias"), "{dicho}");
        // Y con el verificador del navegador y sus raices, que estan sin definir, no vale.
        let firmado = std::fs::read(d.ruta("m1")).unwrap();
        assert_eq!(verify(&firmado, &TRUST, STABLE, WINDOWS_X64, &Seen::default(), HOY), Err(sillar_update::Error::NoRoot));
        assert!(orden(&d, &p, "comprobar @m1", &[], &[], HOY).0.unwrap_err().contains("sin definir"));
        // Otro instalador, o ya caducado.
        std::fs::write(d.ruta("sillar-setup.exe"), b"un instalador cambiado.").unwrap();
        assert!(orden(&d, &p, "comprobar @m1 --raices @. --artefacto @sillar-setup.exe", &[], &[], HOY).0.unwrap_err().contains("no es el del manifiesto"));
        assert!(orden(&d, &p, "comprobar @m1 --raices @.", &[], &[], HOY + VALIDEZ + 1).0.unwrap_err().contains("expired"));
    }

    #[test]
    fn renovar_y_detener_suben_la_serie_y_guardan_la_fecha_de_publicacion() {
        let (d, p) = montar("renovar");
        orden(&d, &p, PREPARAR, &[], &[], HOY).0.unwrap();
        orden(&d, &p, FIRMAR, &[FRASE], &["0.3.0"], HOY).0.unwrap();
        let firma = "--clave @publicacion.clave --autorizacion @auth --raices @.";
        let leido = |f: &str| {
            let trust = confianza(&Argumentos::leer(&["--raices".into(), d.0.to_string_lossy().into_owned()], &["--raices"], &[]).unwrap()).unwrap();
            anterior(&d.ruta(f), &trust).unwrap().manifest
        };
        // Renovar despues de caducado.
        let tarde = HOY + VALIDEZ + 1000;
        orden(&d, &p, &format!("renovar @m1 {firma} --salida @m2"), &[FRASE], &["0.3.0"], tarde).0.unwrap();
        let (uno, dos) = (leido("m1"), leido("m2"));
        assert_eq!((dos.serial, dos.issued, dos.published, dos.stopped), (2, tarde, HOY, false));
        assert_eq!((dos.expires, dos.artifacts), (tarde + VALIDEZ, uno.artifacts));
        orden(&d, &p, &format!("detener @m2 {firma} --salida @m3"), &[FRASE], &["0.3.0"], tarde + 1).0.unwrap();
        assert_eq!((leido("m3").serial, leido("m3").stopped), (3, true));
        // La siguiente version sigue la serie y estrena fecha; una anterior no se prepara.
        version(&p, "0.4.0");
        let siguiente = "preparar v0.4.0 --artefacto @sillar-setup.exe --anterior @m3 --raices @. --urgente --salida @cuerpo4";
        orden(&d, &p, siguiente, &[], &[], tarde + 2).0.unwrap();
        let cuatro = Manifest::parse(&std::fs::read_to_string(d.ruta("cuerpo4")).unwrap()).unwrap();
        assert_eq!((cuatro.serial, cuatro.published, cuatro.stopped, cuatro.urgent, cuatro.rollout_hours), (4, tarde + 2, false, true, 0));
        version(&p, "0.2.0");
        let vieja = "preparar v0.2.0 --artefacto @sillar-setup.exe --anterior @m3 --raices @. --salida @cuerpo2";
        assert!(orden(&d, &p, vieja, &[], &[], tarde + 2).0.unwrap_err().contains("anterior a la publicada"));
        // Un manifiesto retocado no se renueva: no se firma lo que no se firmo.
        let retocado = std::fs::read_to_string(d.ruta("m1")).unwrap().replace("sillar-setup.exe", "otro-setup.exe");
        std::fs::write(d.ruta("malo"), retocado).unwrap();
        let (r, _) = orden(&d, &p, &format!("renovar @malo {firma} --salida @m9"), &[FRASE], &["0.3.0"], tarde);
        assert!(r.unwrap_err().contains("bad signature"));
        assert!(!Path::new(&d.ruta("m9")).exists());
    }

    #[test]
    fn no_se_firma_sin_confirmar_ni_con_la_frase_o_la_clave_que_no_son() {
        let (d, p) = montar("negativas");
        orden(&d, &p, PREPARAR, &[], &[], HOY).0.unwrap();
        let falla = |args: &str, frases: &[&str], respuestas: &[&str], con: &str| {
            let (r, dicho) = orden(&d, &p, args, frases, respuestas, HOY);
            let e = r.unwrap_err();
            assert!(e.contains(con), "{e}");
            assert!(!Path::new(&d.ruta("m1")).exists(), "{dicho}");
        };
        falla(FIRMAR, &[FRASE], &["si"], "no se ha firmado nada");
        falla(FIRMAR, &["otra frase distinta"], &["0.3.0"], "la frase no es");
        falla(&FIRMAR.replace("publicacion.clave", "raiz-a.clave"), &[FRASE], &["0.3.0"], "no es una clave de publicacion");
        // Una autorizacion de una raiz en la que no se confia.
        let otra = Carpeta::new("negativas-otra");
        nueva_de_prueba(&otra, "raiz-a");
        falla(&FIRMAR.replace("@.", &otra.0.to_string_lossy()), &[FRASE], &["0.3.0"], "no la firma la raiz");
        falla("firmar @cuerpo --clave @publicacion.clave --autorizacion @auth --salida @m1", &[FRASE], &["0.3.0"], "sin definir");
        falla(&PREPARAR.replace("v0.3.0", "v0.3.1"), &[], &[], "no es la version de Cargo.toml");
        falla(&PREPARAR.replace("--primera", "--primer"), &[], &[], "opcion desconocida");
        falla(&PREPARAR.replace("--primera ", ""), &[], &[], "--anterior");
    }

    #[test]
    fn un_manifiesto_fechado_en_el_futuro_no_pasa_la_comprobacion() {
        let (d, p) = montar("futuro");
        // El reloj del que prepara y firma va un ano adelantado.
        let adelantado = HOY + 365 * 86_400;
        orden(&d, &p, PREPARAR, &[], &[], adelantado).0.unwrap();
        orden(&d, &p, FIRMAR, &[FRASE], &["0.3.0"], adelantado).0.unwrap();
        let comprobar = "comprobar @m1 --raices @.";
        assert!(orden(&d, &p, comprobar, &[], &[], HOY).0.unwrap_err().contains("en el futuro"));
        // Un dia de diferencia entre dos relojes no es un error.
        orden(&d, &p, comprobar, &[], &[], adelantado - HOLGURA).0.unwrap();
    }

    #[test]
    fn con_otra_clave_no_se_renueva_lo_anterior() {
        let (d, p) = montar("rotar");
        orden(&d, &p, PREPARAR, &[], &[], HOY).0.unwrap();
        orden(&d, &p, FIRMAR, &[FRASE], &["0.3.0"], HOY).0.unwrap();
        // Otra clave de publicacion, autorizada con la epoca siguiente y con la misma.
        let nueva = d.0.join("nueva");
        std::fs::create_dir(&nueva).unwrap();
        crate::claves::ejecutar(
            &proceso::raiz(),
            &["nueva".into(), "publicacion".into(), nueva.to_string_lossy().into_owned()],
            &mut Guion::new(&[FRASE, FRASE], &[]),
        )
        .unwrap();
        for epoca in ["1", "2"] {
            let args = [
                "autorizar",
                "--raiz",
                &d.ruta("raiz-a.clave"),
                "--publica",
                &d.ruta("nueva/publicacion.publica"),
                "--epoca",
                epoca,
                "--salida",
                &d.ruta(&format!("auth-nueva-{epoca}")),
            ];
            crate::claves::ejecutar(&proceso::raiz(), &args.map(String::from), &mut Guion::new(&[FRASE], &[])).unwrap();
        }
        let con = |orden_: &str, auth: &str, salida: &str| {
            let linea = format!("{orden_} @m1 --clave @nueva/publicacion.clave --autorizacion @{auth} --raices @. --salida @{salida}");
            orden(&d, &p, &linea, &[FRASE], &["0.3.0"], HOY + 10).0
        };
        assert!(con("renovar", "auth-nueva-2", "m2").unwrap_err().contains("no se renueva"));
        assert!(con("renovar", "auth-nueva-1", "m2").unwrap_err().contains("epoca mayor"));
        assert!(con("detener", "auth-nueva-1", "m2").unwrap_err().contains("epoca mayor"));
        assert!(!Path::new(&d.ruta("m2")).exists());
        // Detenerlo con la clave nueva si: es lo que se hace tras un robo.
        con("detener", "auth-nueva-2", "m3").unwrap();
    }

    #[test]
    fn no_se_firma_nada_que_no_se_ensene() {
        let (d, p) = montar("oculto");
        orden(&d, &p, PREPARAR, &[], &[], HOY).0.unwrap();
        let bueno = std::fs::read_to_string(d.ruta("cuerpo")).unwrap();
        std::fs::write(d.ruta("cuerpo"), format!("{bueno}orden-nueva borrar-todo\n")).unwrap();
        let (r, _) = orden(&d, &p, FIRMAR, &[FRASE], &["0.3.0"], HOY);
        assert!(r.unwrap_err().contains("no se firma"));
        assert!(!Path::new(&d.ruta("m1")).exists());
        // Y la fecha de la que cuelga la rampa sale en pantalla.
        std::fs::write(d.ruta("cuerpo"), bueno).unwrap();
        let (r, dicho) = orden(&d, &p, FIRMAR, &[FRASE], &["0.3.0"], HOY);
        r.unwrap();
        assert!(dicho.contains("version publicada 2027-01-15"), "{dicho}");
    }

    #[test]
    fn las_fechas_se_leen() {
        assert_eq!(fecha(0), "1970-01-01 00:00 UTC");
        assert_eq!(fecha(951_827_696), "2000-02-29 12:34 UTC");
        assert_eq!(fecha(1_800_000_000), "2027-01-15 08:00 UTC");
    }
}
