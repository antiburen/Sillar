//! `cargo x deb`: el paquete de Debian y Ubuntu a partir del ejecutable de release. Formato
//! `deb(5)` con los miembros comprimidos con gzip, que admiten todos los `dpkg`.
//!
//! El programa va a `/opt/sillar`: la FHS deja `/opt` para el software que no es de la distribucion,
//! como este paquete. El perfil de AppArmor vale solo para esa ruta (`packaging/linux/apparmor.d`) y
//! va en `/usr/share`: `postinst` lo pone en `/etc` solo donde el AppArmor del sistema lo entienda.

use std::path::{Path, PathBuf};

use sillar_crypto::fachada;

use crate::deb_formatos::{self as formatos, Arbol, Nodo};
use crate::elf;
use crate::publicacion::{civil, version_del_proyecto};

/// Donde queda el programa. El texto del navegador y el perfil de AppArmor nombran esta ruta.
const CARPETA: &str = "opt/sillar";
const PERFIL: &str = "usr/share/sillar/apparmor/sillar";
const PORTADA: &str = "https://sillar.dev";
const METAINFO: &str = "io.github.sillar_dev.Sillar.metainfo.xml";
/// La glibc mas antigua que se admite: la de Ubuntu 22.04 (Debian 12 trae la 2.36).
const GLIBC_MINIMA: (u32, u32) = (2, 35);
/// La fecha de todo lo del paquete sin `SOURCE_DATE_EPOCH`: 2026-01-01 00:00 UTC.
const FECHA_FIJA: u64 = 1_767_225_600;
/// Los tamanos del icono del repositorio que tienen carpeta propia en el tema `hicolor`.
const TAMANOS: [u32; 6] = [16, 24, 32, 48, 64, 256];
/// Lo que el programa lee del sistema sin enlazarlo: las raices de TLS y las zonas horarias.
const DATOS: &str = "ca-certificates, tzdata";
/// Sin esto arranca, con peor aspecto o menos teclado: la configuracion y las fuentes que busca, las
/// secuencias de las teclas muertas y el tema que guarda el icono.
const RECOMIENDA: &str = "fontconfig-config, fonts-dejavu-core, fonts-liberation, fonts-noto-color-emoji, hicolor-icon-theme, libx11-data";
const SUGIERE: &str = "fonts-noto-cjk";

pub fn ejecutar(raiz: &Path, args: &[String]) -> Result<(), String> {
    let (mut exe, mut salida, mut exigir) = (None, None, false);
    let mut resto = args.iter();
    while let Some(a) = resto.next() {
        let mut valor = || resto.next().map(PathBuf::from).ok_or_else(|| format!("{a} necesita un valor"));
        match a.as_str() {
            "--exe" => exe = Some(valor()?),
            "--salida" => salida = Some(valor()?),
            "--exigir" => exigir = true,
            _ => return Err(format!("argumento desconocido: {a}")),
        }
    }
    let compilacion = raiz.join(std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from));
    let exe = exe.unwrap_or_else(|| compilacion.join("release").join("sillar"));
    let binario = std::fs::read(&exe).map_err(|e| format!("{}: {e} (antes, `cargo build --release -p sillar`)", exe.display()))?;
    let casa = std::env::var("HOME").unwrap_or_default();
    revisar(&binario, &[&casa, &raiz.to_string_lossy()])?;
    let fecha = match std::env::var("SOURCE_DATE_EPOCH") {
        Ok(t) => t.parse().map_err(|_| format!("SOURCE_DATE_EPOCH no es un numero de segundos: {t:?}"))?,
        Err(std::env::VarError::NotPresent) => FECHA_FIJA,
        Err(e) => return Err(format!("SOURCE_DATE_EPOCH: {e}")),
    };
    let simbolos = elf::leer(&binario)?.simbolos;
    let p = paquete(raiz, binario, fecha)?;
    let mut avisos = Vec::new();
    if p.glibc > GLIBC_MINIMA {
        let pide = format!("el ejecutable pide glibc {}.{}, posterior a la {}.{} minima", p.glibc.0, p.glibc.1, GLIBC_MINIMA.0, GLIBC_MINIMA.1);
        avisos.push(format!("{pide}: el paquete no se instala en los sistemas mas antiguos"));
    }
    if simbolos {
        avisos.push("el ejecutable lleva la tabla de simbolos: compila con CARGO_PROFILE_RELEASE_STRIP=symbols".into());
    }
    if exigir && !avisos.is_empty() {
        return Err(avisos.join("; "));
    }
    for aviso in avisos {
        eprintln!("AVISO: {aviso}");
    }
    let salida = salida.unwrap_or_else(|| compilacion.join("deb"));
    let destino = salida.join(&p.nombre);
    let suma = fachada::sha256(&p.bytes).iter().map(|b| format!("{b:02x}")).collect::<String>();
    std::fs::create_dir_all(&salida)
        .and_then(|()| std::fs::write(&destino, &p.bytes))
        .and_then(|()| std::fs::write(salida.join(format!("{}.sha256", p.nombre)), format!("{suma}  {}\n", p.nombre)))
        .map_err(|e| format!("{}: {e}", destino.display()))?;
    println!("{} ({} bytes)\nSHA-256: {suma}", destino.display(), p.bytes.len());
    Ok(())
}

/// Lo que no puede salir de la maquina que compila ni llegar a quien instala: sus rutas (se compila
/// con `--remap-path-prefix`) y los ganchos de las pruebas.
fn revisar(binario: &[u8], rutas: &[&str]) -> Result<(), String> {
    let contiene = |s: &str| binario.windows(s.len()).any(|v| v == s.as_bytes());
    // Una ruta de menos de cuatro bytes (`/`) esta en cualquier ejecutable.
    if let Some(r) = rutas.iter().find(|r| r.len() >= 4 && contiene(&format!("{r}/"))) {
        return Err(format!("el ejecutable lleva la ruta {r}: compila con --remap-path-prefix"));
    }
    if contiene("SILLAR_CRIPTO") {
        return Err("el ejecutable lleva ganchos de prueba: contiene SILLAR_CRIPTO".into());
    }
    Ok(())
}

fn version_de(nombre: &str, prefijo: &str) -> Option<Result<(u32, u32), String>> {
    let numeros = nombre.strip_prefix(prefijo)?;
    let mut partes = numeros.split('.').map(str::parse::<u32>);
    Some(match (partes.next(), partes.next()) {
        (Some(Ok(a)), Some(Ok(b))) => Ok((a, b)),
        _ => Err(format!("version de simbolos que no se sabe traducir a una dependencia: {nombre}")),
    })
}

/// La linea `Depends` y la glibc que pide el ejecutable. Una biblioteca o una version que no esten
/// aqui son un error: quien las anada tiene que decir de que paquete salen.
fn dependencias(pide: &elf::Pide) -> Result<(String, (u32, u32)), String> {
    let (mut glibc, mut gcc) = ((0, 0), None::<(u32, u32)>);
    for v in &pide.versiones {
        if let Some(n) = version_de(v, "GLIBC_") {
            glibc = glibc.max(n?);
        } else if let Some(n) = version_de(v, "GCC_") {
            gcc = gcc.max(Some(n?));
        } else {
            return Err(format!("version de simbolos sin dependencia conocida: {v}"));
        }
    }
    let mut con_gcc = false;
    for b in &pide.bibliotecas {
        match b.as_str() {
            "libc.so.6" | "libm.so.6" | "ld-linux-x86-64.so.2" => {}
            "libgcc_s.so.1" => con_gcc = true,
            _ => return Err(format!("biblioteca sin paquete conocido: {b}")),
        }
    }
    let (a, b) = glibc.max(GLIBC_MINIMA);
    let mut linea = format!("libc6 (>= {a}.{b})");
    if con_gcc {
        linea += &gcc.map_or_else(|| ", libgcc-s1".to_string(), |(a, b)| format!(", libgcc-s1 (>= {a}.{b})"));
    }
    Ok((format!("{linea}, {DATOS}"), glibc))
}

/// `AAAA-MM-DD` y la fecha de RFC 5322 del registro de cambios.
fn fechas(segundos: u64) -> (String, String) {
    const DIAS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MESES: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (ano, mes, dia) = civil(segundos);
    let semana = DIAS[(segundos / 86_400 % 7) as usize];
    let (h, m, s) = (segundos / 3600 % 24, segundos / 60 % 60, segundos % 60);
    (format!("{ano:04}-{mes:02}-{dia:02}"), format!("{semana}, {dia:02} {} {ano:04} {h:02}:{m:02}:{s:02} +0000", MESES[mes as usize - 1]))
}

/// Las imagenes de `TAMANOS` del `.ico`, como PNG. Las que ya lo son se copian; las demas son mapas
/// de 32 bits (BGRA, de abajo arriba, seguidos de su mascara, que con canal alfa sobra).
fn iconos(ico: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, String> {
    let trozo = |desde: usize, n: usize| desde.checked_add(n).and_then(|f| ico.get(desde..f)).ok_or("sillar.ico cortado");
    let numero = |desde: usize, n: usize| trozo(desde, n).map(|t| t.iter().rev().fold(0usize, |v, &b| v << 8 | usize::from(b)));
    let mut vistos = Vec::new();
    for i in 0..numero(4, 2)? {
        let entrada = 6 + 16 * i;
        let lado = match numero(entrada, 1)? {
            0 => 256,
            n => n as u32,
        };
        if !TAMANOS.contains(&lado) {
            continue;
        }
        let imagen = trozo(numero(entrada + 12, 4)?, numero(entrada + 8, 4)?)?;
        let png = if imagen.starts_with(b"\x89PNG") {
            // El ancho y el alto de `IHDR`.
            if imagen.get(16..24) != Some(&[lado.to_be_bytes(), lado.to_be_bytes()].concat()[..]) {
                return Err(format!("el PNG de {lado} de sillar.ico no mide eso"));
            }
            imagen.to_vec()
        } else {
            let n = lado as usize;
            let campo = |d: usize, n: usize| imagen.get(d..d + n).map(|t| t.iter().rev().fold(0usize, |v, &b| v << 8 | usize::from(b)));
            let formato = (campo(0, 4), campo(4, 4), campo(8, 4), campo(14, 2), campo(16, 4));
            let bgra = imagen.get(40..40 + n * n * 4);
            let (true, Some(bgra)) = (formato == (Some(40), Some(n), Some(2 * n), Some(32), Some(0)), bgra) else {
                return Err(format!("la imagen de {lado} de sillar.ico no es un mapa de 32 bits sin comprimir"));
            };
            let rgba: Vec<u8> = bgra.chunks_exact(n * 4).rev().flat_map(|fila| fila.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], p[3]])).collect();
            formatos::png(lado, &rgba)
        };
        vistos.push((lado, png));
    }
    let mut lados: Vec<u32> = vistos.iter().map(|v| v.0).collect();
    lados.sort_unstable();
    if lados != TAMANOS {
        return Err(format!("sillar.ico tiene los tamanos {lados:?} y hacen falta {TAMANOS:?}"));
    }
    Ok(vistos)
}

struct Paquete {
    nombre: String,
    bytes: Vec<u8>,
    glibc: (u32, u32),
}

/// Todo el paquete: del ejecutable, de la fecha y de lo que hay en el repositorio.
fn paquete(raiz: &Path, binario: Vec<u8>, fecha: u64) -> Result<Paquete, String> {
    let leer = |ruta: &str| std::fs::read(raiz.join(ruta)).map_err(|e| format!("{ruta}: {e}"));
    let texto = |ruta: &str| std::fs::read_to_string(raiz.join(ruta)).map_err(|e| format!("{ruta}: {e}"));
    let version = version_del_proyecto(raiz)?;
    let (depende, glibc) = dependencias(&elf::leer(&binario)?)?;
    let (dia, dia_largo) = fechas(fecha);

    let mut datos = Arbol::default();
    datos.ejecutable(&format!("{CARPETA}/sillar"), binario)?;
    datos.poner("usr/bin/sillar", Nodo::Enlace(format!("/{CARPETA}/sillar")))?;
    datos.archivo(PERFIL, leer("packaging/linux/apparmor.d/sillar")?)?;
    datos.archivo("usr/share/applications/sillar.desktop", leer("packaging/linux/sillar.desktop")?)?;
    let ficha = texto(&format!("packaging/linux/{METAINFO}"))?.replace("@VERSION@", &version.to_string()).replace("@FECHA@", &dia);
    datos.archivo(&format!("usr/share/metainfo/{METAINFO}"), ficha.into_bytes())?;
    for (lado, png) in iconos(&leer("crates/browser/sillar.ico")?)? {
        datos.archivo(&format!("usr/share/icons/hicolor/{lado}x{lado}/apps/sillar.png"), png)?;
    }
    let documentos = "usr/share/doc/sillar";
    datos.archivo(&format!("{documentos}/copyright"), leer("packaging/linux/debian/copyright")?)?;
    datos.archivo(&format!("{documentos}/THIRD-PARTY-NOTICES.txt"), leer("THIRD-PARTY-NOTICES.txt")?)?;
    // La version no lleva revision de Debian: es un paquete nativo y el registro se llama asi.
    let cambios = format!("sillar ({version}) stable; urgency=medium\n\n  * Sillar {version}.\n\n -- sillar-dev <support@sillar.dev>  {dia_largo}\n");
    datos.archivo(&format!("{documentos}/changelog.gz"), formatos::gzip(cambios.as_bytes()))?;
    let manual = texto("packaging/linux/sillar.1")?.replace("@VERSION@", &version.to_string()).replace("@FECHA@", &dia);
    datos.archivo("usr/share/man/man1/sillar.1.gz", formatos::gzip(manual.as_bytes()))?;

    let control = format!(
        "Package: sillar\nVersion: {version}\nArchitecture: amd64\nMaintainer: sillar-dev <support@sillar.dev>\nInstalled-Size: {}\n\
         Depends: {depende}\nRecommends: {RECOMIENDA}\nSuggests: {SUGIERE}\nProvides: www-browser\nSection: web\n\
         Priority: optional\nHomepage: {PORTADA}\nDescription: web browser written from scratch\n \
         Sillar is a web browser written from scratch in Rust, with no third-party crates.\n .\n \
         Early development software: not ready for daily use and without a security audit.\n",
        datos.tamano_instalado()
    );
    // Las sumas que mira `dpkg --verify`. El formato fija MD5. No hay archivos de configuracion.
    let mut sumas = String::new();
    for (ruta, nodo) in &datos.0 {
        if let Nodo::Archivo { datos, .. } = nodo {
            let md5 = fachada::md5(&[datos]).map_err(|e| format!("md5: {e:?}"))?;
            sumas.extend(md5.iter().map(|b| format!("{b:02x}")));
            sumas.push_str(&format!("  {ruta}\n"));
        }
    }
    let mut mandos = Arbol::default();
    mandos.archivo("control", control.into_bytes())?;
    mandos.archivo("md5sums", sumas.into_bytes())?;
    mandos.archivo("triggers", leer("packaging/linux/debian/triggers")?)?;
    for guion in ["postinst", "prerm", "postrm"] {
        mandos.ejecutable(guion, leer(&format!("packaging/linux/debian/{guion}"))?)?;
    }

    let control = formatos::gzip(&mandos.tar(fecha)?);
    let data = formatos::gzip(&datos.tar(fecha)?);
    let bytes = formatos::ar(&[("debian-binary", b"2.0\n"), ("control.tar.gz", &control), ("data.tar.gz", &data)], fecha)?;
    Ok(Paquete { nombre: format!("sillar_{version}_amd64.deb"), bytes, glibc })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::deb_formatos::pruebas::{Leida, leer_ar, leer_tar};
    use crate::elf::pruebas::fabricar;

    fn raiz() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    fn texto_de(ruta: &str) -> String {
        std::fs::read_to_string(raiz().join(ruta)).unwrap()
    }

    fn ejecutable() -> Vec<u8> {
        fabricar(&["libgcc_s.so.1", "libm.so.6", "libc.so.6"], &["GCC_3.0", "GCC_4.2.0", "GLIBC_2.2.5", "GLIBC_2.34"])
    }

    fn abrir(p: &[u8]) -> (Vec<Leida>, Vec<Leida>) {
        let miembros = leer_ar(p);
        let nombres: Vec<&str> = miembros.iter().map(|m| m.0.as_str()).collect();
        assert_eq!(nombres, ["debian-binary", "control.tar.gz", "data.tar.gz"]);
        assert_eq!(miembros[0].2, b"2.0\n");
        let tar = |m: &(String, u64, Vec<u8>)| leer_tar(&sillar_codec::gzip_decompress(&m.2, 1 << 26).unwrap());
        (tar(&miembros[1]), tar(&miembros[2]))
    }

    fn de<'a>(t: &'a [Leida], nombre: &str) -> &'a Leida {
        t.iter().find(|e| e.nombre == nombre).unwrap_or_else(|| panic!("falta {nombre}"))
    }

    #[test]
    fn el_mismo_ejecutable_da_el_mismo_archivo() {
        let a = paquete(&raiz(), ejecutable(), 100).unwrap();
        assert_eq!(a.bytes, paquete(&raiz(), ejecutable(), 100).unwrap().bytes);
        assert_ne!(a.bytes, paquete(&raiz(), ejecutable(), 101).unwrap().bytes);
        assert!(leer_ar(&a.bytes).iter().all(|m| m.1 == 100));
        let (control, datos) = abrir(&a.bytes);
        assert!(control.iter().chain(&datos).all(|e| e.fecha == 100));
    }

    #[test]
    fn el_contenido_es_el_que_promete() {
        let p = paquete(&raiz(), ejecutable(), FECHA_FIJA).unwrap();
        let version = version_del_proyecto(&raiz()).unwrap();
        assert_eq!(p.nombre, format!("sillar_{version}_amd64.deb"));
        let (control, datos) = abrir(&p.bytes);
        let archivos: Vec<&str> = datos.iter().filter(|e| e.tipo != b'5').map(|e| e.nombre.as_str()).collect();
        let mut esperados = vec![
            "./opt/sillar/sillar".to_string(),
            "./usr/bin/sillar".into(),
            "./usr/share/applications/sillar.desktop".into(),
            "./usr/share/doc/sillar/THIRD-PARTY-NOTICES.txt".into(),
            "./usr/share/doc/sillar/changelog.gz".into(),
            "./usr/share/doc/sillar/copyright".into(),
        ];
        esperados.extend(["16x16", "24x24", "256x256", "32x32", "48x48", "64x64"].map(|t| format!("./usr/share/icons/hicolor/{t}/apps/sillar.png")));
        esperados.push("./usr/share/man/man1/sillar.1.gz".into());
        esperados.push(format!("./usr/share/metainfo/{METAINFO}"));
        esperados.push(format!("./{PERFIL}"));
        assert_eq!(archivos, esperados);
        assert!(datos.iter().all(|e| !e.nombre.starts_with("./etc")), "nada en /etc: lo pone `postinst`");
        assert_eq!(de(&datos, "./opt/sillar/sillar").modo, 0o755);
        assert_eq!(de(&datos, "./usr/bin/sillar").destino, "/opt/sillar/sillar");

        let mandos = |n: &str| String::from_utf8(de(&control, n).datos.clone()).unwrap();
        let ficha = mandos("./control");
        assert!(ficha.contains(&format!("\nVersion: {version}\n")), "{ficha}");
        assert!(ficha.contains("\nDepends: libc6 (>= 2.35), libgcc-s1 (>= 4.2), ca-certificates, tzdata\n"), "{ficha}");
        assert!(control.iter().all(|e| e.nombre != "./conffiles"));
        assert!(mandos("./triggers").contains("\ninterest-noawait /usr/sbin/apparmor_parser\n"));
        assert!(ficha.contains("\nHomepage: https://sillar.dev\n"), "{ficha}");
        for guion in ["./postinst", "./prerm", "./postrm"] {
            assert_eq!(de(&control, guion).modo, 0o755);
            assert!(mandos(guion).starts_with("#!/bin/sh\n") && mandos(guion).contains("\nset -e\n"), "{guion}");
        }
        // Una suma por cada archivo.
        let sumas = mandos("./md5sums");
        let sumados: Vec<String> = sumas.lines().map(|l| format!("./{}", &l[34..])).collect();
        let regulares: Vec<&str> = datos.iter().filter(|e| e.tipo == b'0').map(|e| e.nombre.as_str()).collect();
        assert_eq!(sumados, regulares);
        let ficha = String::from_utf8(de(&datos, &format!("./usr/share/metainfo/{METAINFO}")).datos.clone()).unwrap();
        assert!(ficha.contains(&format!("<release version=\"{version}\" date=\"2026-01-01\"/>")), "{ficha}");
        assert!(ficha.contains("<url type=\"homepage\">https://sillar.dev</url>"), "{ficha}");
        let cambios = sillar_codec::gzip_decompress(&de(&datos, "./usr/share/doc/sillar/changelog.gz").datos, 1 << 16).unwrap();
        assert!(String::from_utf8(cambios).unwrap().ends_with("Thu, 01 Jan 2026 00:00:00 +0000\n"));
    }

    /// La ruta instalada y el `app_id` se escriben tambien fuera de aqui: si cambian, se cambian juntos.
    #[test]
    fn lo_que_dicen_el_programa_y_el_perfil_es_donde_instala_el_paquete() {
        let perfil = texto_de("packaging/linux/apparmor.d/sillar");
        assert!(perfil.contains(&format!("profile sillar /{CARPETA}/sillar flags=(unconfined) {{\n  userns,\n")), "{perfil}");
        // Sin las pruebas de ese archivo, que repiten la orden.
        let textos = texto_de("crates/browser/src/strings.rs");
        let textos = textos.split("mod isolation_tests").next().unwrap_or_default();
        assert_eq!(textos.matches(&format!("/{CARPETA} ")).count(), 2, "el aviso en los dos idiomas");
        assert_eq!(textos.matches("sudo apparmor_parser -r /etc/apparmor.d/sillar\"").count(), 2);
        // La marca por la que los guiones reconocen lo que pusieron.
        let marca = "# sillar: puesto por el paquete";
        assert!(perfil.lines().any(|l| l == marca), "{perfil}");
        for guion in ["postinst", "postrm"] {
            let guion = texto_de(&format!("packaging/linux/debian/{guion}"));
            assert!(guion.contains(&format!("MARCA='{marca}'\n")), "{guion}");
        }
        assert!(texto_de("crates/desktop/src/window/linux.rs").contains("const APP_ID: &str = \"sillar\";"));
        let escritorio = texto_de("packaging/linux/sillar.desktop");
        for linea in ["StartupWMClass=sillar", "Exec=sillar --single-argument %U", "MimeType=text/html;x-scheme-handler/http;x-scheme-handler/https;"] {
            assert!(escritorio.lines().any(|l| l == linea), "{linea}");
        }
    }

    /// El manual nombra cada opcion publica de la linea de ordenes, y ninguna de las de pruebas.
    #[test]
    fn el_manual_tiene_las_opciones_publicas() {
        let ordenes = texto_de("crates/browser/src/cmdline.rs");
        let lista = |nombre: &str| -> Vec<String> {
            let desde = ordenes.split(&format!("const {nombre}: [&str; ")).nth(1).unwrap();
            let lista = desde.split_once("] =").unwrap().1.split_once("];").unwrap().0;
            lista.split('"').skip(1).step_by(2).map(str::to_string).collect()
        };
        let de_pruebas = lista("FOR_TESTS");
        let manual = texto_de("packaging/linux/sillar.1").replace("\\-", "-");
        let nombradas: Vec<&str> = manual
            .lines()
            .filter_map(|l| l.strip_prefix(".B ").or_else(|| l.strip_prefix(".BI ")).or_else(|| l.strip_prefix(".BR ")))
            .filter_map(|l| l.split([' ', '=']).next().filter(|o| o.starts_with("--")))
            .collect();
        let mut publicas: Vec<String> = [lista("WITH_VALUE"), lista("ALONE"), vec!["--single-argument".into()]].concat();
        publicas.retain(|o| !de_pruebas.contains(o));
        publicas.sort_unstable();
        let mut dichas: Vec<String> = nombradas.iter().map(|o| o.to_string()).collect();
        dichas.sort_unstable();
        assert_eq!(dichas, publicas);
        assert!(de_pruebas.iter().all(|o| !manual.contains(o.as_str())), "{manual}");
    }

    #[test]
    fn las_dependencias_salen_del_ejecutable_y_lo_desconocido_es_un_error() {
        let pide = |b: &[&str], v: &[&str]| dependencias(&elf::leer(&fabricar(b, v)).unwrap());
        assert_eq!(pide(&["libc.so.6"], &["GLIBC_2.17"]).unwrap(), ("libc6 (>= 2.35), ca-certificates, tzdata".into(), (2, 17)));
        let (linea, glibc) = pide(&["libc.so.6"], &["GLIBC_2.39", "GLIBC_2.4"]).unwrap();
        assert!(linea.starts_with("libc6 (>= 2.39), ") && glibc == (2, 39), "{linea}");
        assert!(pide(&["libssl.so.3"], &[]).unwrap_err().contains("libssl.so.3"));
        assert!(pide(&["libc.so.6"], &["GLIBC_ABI_DT_RELR"]).is_err());
        assert!(pide(&["libc.so.6"], &["OTRA_1.0"]).is_err());
    }

    #[test]
    fn un_ejecutable_con_rutas_de_quien_compila_o_ganchos_de_prueba_no_se_empaqueta() {
        let rutas = ["/sitio/obra", "/"];
        assert_eq!(revisar(b"nada /rustc/abc/ /sitio/obrador/x", &rutas), Ok(()));
        assert!(revisar(b"antes /sitio/obra/src/a.rs", &rutas).unwrap_err().contains("/sitio/obra"));
        assert!(revisar(b"x SILLAR_CRIPTO x", &rutas).is_err());
    }

    #[test]
    fn las_fechas_de_los_dos_formatos() {
        assert_eq!(fechas(0), ("1970-01-01".into(), "Thu, 01 Jan 1970 00:00:00 +0000".into()));
        assert_eq!(fechas(951_827_696), ("2000-02-29".into(), "Tue, 29 Feb 2000 12:34:56 +0000".into()));
    }

    #[test]
    fn un_icono_cortado_es_un_error() {
        let ico = std::fs::read(raiz().join("crates/browser/sillar.ico")).unwrap();
        let todos = iconos(&ico).unwrap();
        assert!(todos.iter().all(|(_, png)| png.starts_with(b"\x89PNG")));
        for n in [0, 3, 6, 100, ico.len() / 2, ico.len() - 1] {
            assert!(iconos(&ico[..n]).is_err(), "cortado en {n}");
        }
    }
}
