//! Herramientas del proyecto: `cargo x <orden>` (alias en `.cargo/config.toml`).
//!
//! Todo en Rust y sin codigo de terceros: comprobaciones, niveles de prueba, minimos de las suites
//! externas, vigilancia de los cambios en las pruebas, firma de las actualizaciones y paquete `.deb`.
//! Ver `crates/xtask/README.md`.

#![forbid(unsafe_code)]

mod alcance;
mod api;
mod archivos;
mod arm;
mod asignaciones;
mod autoridades;
mod capas;
mod claves;
mod codificaciones;
mod comprobar;
mod confianza;
mod confinamiento;
mod corredor;
mod deb;
mod deb_formatos;
#[cfg(all(test, target_os = "linux"))]
mod deb_guiones_pruebas;
mod diff;
mod ejecucion;
mod elf;
mod ensayo;
mod grafo;
mod guiones;
mod historial;
use sillar_codec::json;
mod minimos;
mod omitidas;
mod perfil;
mod presupuestos;
mod probar;
mod proceso;
mod protocolo;
mod publicacion;
mod puerta;
mod rust;
mod sistema;
mod suites;
mod tabla;
mod toml;
mod vigilar;

use std::process::ExitCode;

const AYUDA: &str = "\
cargo x <orden>

  comprobar [--sin-formato] [--sin-clippy]
      Formato, clippy -D warnings, unsafe solo en crates/sys y crates/arch, dependencias solo por ruta,
      datos privados, etiquetas del protocolo, licencias, avisos de terceros, fichas de crates y tamano
      de archivos.

  probar humo                 Compila todo y ejecuta las pruebas de pruebas/humo.txt (< 1 min en caliente).
  probar afectado [rutas...]  Prueba los crates tocados y los que dependen de ellos. Sin rutas, lee
         [--diff] [--mostrar] de la entrada estandar una lista de rutas o un diff unificado.
                              Con --mostrar solo dice que crates probaria.
  probar completo             cargo test --workspace.
  probar estres               sillar-js, la recoleccion y WebAssembly de sillar-webapi, recogiendo en cada punto seguro.
  probar nocturno [--exigir]  Completo, suites externas comparadas con pruebas/minimos.txt y estres
         [--sin-estres]       (en CI el estres va en un trabajo aparte).

  Opciones de probar:
    --paralelo N   Binarios de pruebas a la vez en el corredor propio (SILLAR_PRUEBAS_PARALELO).
    --cargo        Usa `cargo test` en vez del corredor propio.
    --repetir N    Ejecuta cada orden N veces (SILLAR_PRUEBAS_REPETIR).
    --procesos N   Las pruebas de los paquetes que lanzan procesos (detectados en sus tests/) van
                   aparte, con N hilos y tras tomar una ranura de la maquina (SILLAR_PRUEBAS_PROCESOS).
    --ranuras N    Copias del proyecto que pueden ejecutar esas pruebas a la vez (por omision 1;
                   SILLAR_PRUEBAS_RANURAS).
  En Linux, lo que nombra pruebas/linux.txt no se ejecuta y se dice (`OMITIDA`); con --cargo, todo.
  Lo que falla se repite a solas: 'FALLA SIEMPRE' o 'INESTABLE'. Una inestable sigue siendo
  un fallo. Salida: 0 bien, 1 fallo que se reproduce, 3 solo inestables.

  arm
      cargo check para aarch64-unknown-linux-gnu de los crates puros (los que no dependen de sys*), con sus
      pruebas. Pide el objetivo instalado (`rustup target add aarch64-unknown-linux-gnu`).

  suites [--solo <suite>] [--salida <archivo>] [--exigir]
      Ejecuta las suites externas disponibles (variables SILLAR_TEST262_DIR, SILLAR_WPT_DIR,
      SILLAR_HTML5LIB_DIR) y compara con los minimos. Con --exigir falla si falta alguna.
  tabla [--rapida] [--paralelo N] [--salida <archivo>]
      Toda la tabla de pruebas/minimos.txt en partes a la vez (4 por omision); la parte que baja se
      repite a solas y solo se dice lo que esta por debajo, inestable u omitido. Con --rapida, el
      subconjunto de menos de diez minutos (CSSOM, observadores, medios, wasm y pdf). Con --salida,
      escribe las cifras medidas. Mismas variables que `suites`.
  minimos comparar <resultados>
      Compara un archivo de resultados (`suite clave valor`) con pruebas/minimos.txt.

  compositor [--jaula <carpeta>] [--] <orden> [args...]
      Linux: ejecuta la orden con un compositor de Wayland sin pantalla y sus propias carpetas, para
      las pruebas que abren ventana: `cargo x compositor -- cargo x probar completo`. Con --jaula,
      desde una copia en esa carpeta, que lo lanzado hereda: la que tenga un perfil de AppArmor con
      `userns,` (Ubuntu 23.10 y posteriores).

  vigilar-pruebas <archivo-diff | ->
      Lee un diff unificado (`-`: de la entrada estandar, `git diff | cargo x vigilar-pruebas -`) y
      senala lo que puede debilitar las pruebas. Sale con 1 si encuentra algo.

  vigilar-alcance <archivo-diff | -> [--declarados <lista>] [--maximo N]
      Senala lo que se sale del alcance (RULES, regla 10): formato en archivos de
      pruebas/formato-pendiente.txt, archivos no declarados, borrados, vaciados, reducidos o
      reescritos, y mas de N archivos (60). Sale con 1 si encuentra algo.

  historial
      Tendencias del historial de pruebas: mas lentos, fallos e inestables recientes.

  presupuestos [--solo binario|ram] [--salida <archivo>]
      Tamano del ejecutable de release y por crate, y RAM en pruebas/paginas/, contra
      pruebas/presupuestos.txt. Falla si algo se pasa.

  api
      Reescribe api/<crate>.txt con la interfaz publica de cada crate (comprobar falla si no coincide).

  formato-pendiente [--crear]
      Quita de pruebas/formato-pendiente.txt los archivos que ya tienen formato.

  codificaciones <carpeta> [--comprobar]
      Genera los datos de sillar-encoding (crates/encoding/src/tables.rs y data/indices.bin) a partir de
      encodings.json e index-*.txt del Encoding Standard descargados en <carpeta>. Con --comprobar
      no escribe: falla si los del repositorio no coinciden.

  autoridades <certdata.txt> --fecha AAAA-MM-DD [--comprobar]
      Genera la lista de autoridades de sillar-crypto (crates/crypto/data/autoridades.bin y su AVISO.txt)
      a partir del certdata.txt de NSS. Con --comprobar no escribe: falla si no coinciden.

  deb [--exe <ejecutable>] [--salida <carpeta>] [--exigir]
      El paquete de Debian y Ubuntu (sillar_<version>_amd64.deb y su .sha256) a partir del ejecutable de
      release ya compilado (por omision, el de la carpeta de compilacion), en `<compilacion>/deb`. Las
      fechas son las de SOURCE_DATE_EPOCH o, sin ella, fijas: del mismo ejecutable sale el mismo archivo.
      Con --exigir falla si el ejecutable pide una glibc posterior a la minima (2.35).

  perfil --salida <archivo>
      El perfil para compilar el ejecutable publicado (`-Cprofile-use=<archivo>` en RUSTFLAGS): ejecuta
      los interpretes de JavaScript y WebAssembly instrumentados con sus programas de entrenamiento.
      Pide el componente llvm-tools (`rustup component add llvm-tools`).

  clave nueva raiz-a|raiz-b|publicacion <carpeta>
      Crea una clave de firma de las actualizaciones: la privada cifrada con una frase que se teclea
      sin eco, y la publica. La carpeta esta fuera de cualquier repositorio. Una raiz ensena su semilla para
      copiarla en papel.
  clave recuperar raiz-a|raiz-b <carpeta> [--publica <hex|archivo.publica>]
      De la copia en papel de una raiz a su archivo cifrado. Las lineas se teclean sin eco; la que
      tiene una letra mal copiada se vuelve a pedir, y la publica ha de coincidir.
  clave autorizar --raiz <raiz.clave> --publica <hex|archivo.publica> --epoca N --salida <archivo>
      Una raiz autoriza a publicar esa clave con la epoca N.
  ensayo-actualizacion [--sin-compilar] [--conservar] [--solo <camino,...>]
      Una actualizacion entera y sus malos caminos, con el navegador compilado para ensayar: claves de usar
      y tirar, servidor en 127.0.0.1 y carpetas temporales. No toca nada del usuario.
  publicacion preparar v<version> --artefacto <instalador> (--anterior <manifiesto> | --primera)
         --salida <cuerpo> [--urgente] [--rampa-horas N] [--windows-min V] [--url U] [--notas U]
      Mide el instalador y escribe el cuerpo sin firmar. La etiqueta es la version de Cargo.toml.
  publicacion firmar <cuerpo> --clave <publicacion.clave> --autorizacion <archivo> --salida <manifiesto>
  publicacion renovar <manifiesto> ...   El mismo contenido con otra serie y otras fechas.
  publicacion detener <manifiesto> ...   Lo mismo, marcado para que no se distribuya.
  publicacion comprobar <manifiesto> [--artefacto <instalador>]
      Con el mismo codigo que el navegador. Todas menos `nueva` y `autorizar` aceptan
      --raices <carpeta con raiz-a.publica y raiz-b.publica>; sin ella, las del programa (sin definir).
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let raiz = proceso::raiz();
    let tiene = |f: &str| args.iter().any(|a| a == f);
    let valor = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let ok = match args.first().map(String::as_str) {
        Some("comprobar") => comprobar::ejecutar(&raiz, &comprobar::Opciones { formato: !tiene("--sin-formato"), clippy: !tiene("--sin-clippy") }),
        Some("probar") => {
            let op = match ejecucion::Opciones::de_argumentos(&args) {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("{e}");
                    return ExitCode::FAILURE;
                }
            };
            let v = match args.get(1).map(String::as_str) {
                Some("humo") => probar::humo(&raiz, &op),
                Some("afectado") => probar::afectado(&raiz, &args[2..], &op),
                Some("completo") => probar::completo(&raiz, &op),
                Some("estres") => probar::estres(&raiz, &op),
                Some("nocturno") => probar::nocturno(&raiz, tiene("--exigir"), !tiene("--sin-presupuestos"), !tiene("--sin-estres"), &op),
                _ => {
                    eprint!("{AYUDA}");
                    return ExitCode::FAILURE;
                }
            };
            // En la CI (GitHub pone `CI=true`) y con `--exigir`, una omitida que no se esperaba es un fallo.
            let exigir = tiene("--exigir") || std::env::var("CI").is_ok_and(|v| !v.is_empty() && v != "false");
            let v = if omitidas::informar(&raiz, exigir) { v } else { ejecucion::Veredicto::Falla };
            // 0 bien, 1 fallo que se reproduce, 3 solo fallos inestables (que tambien hay que arreglar).
            return match v {
                ejecucion::Veredicto::Bien => ExitCode::SUCCESS,
                ejecucion::Veredicto::Falla => ExitCode::FAILURE,
                ejecucion::Veredicto::Inestable => ExitCode::from(3),
            };
        }
        Some("arm") => arm::ejecutar(&raiz),
        Some("tabla") => tabla::ejecutar(&raiz, tiene("--rapida"), valor("--paralelo").as_deref(), valor("--salida").as_deref()),
        Some("suites") => probar::suites(&raiz, valor("--solo").as_deref(), valor("--salida").as_deref(), tiene("--exigir")),
        Some("minimos") if args.get(1).map(String::as_str) == Some("comparar") => comparar_minimos(&raiz, args.get(2)),
        Some("compositor") => {
            let mut c = proceso::cargo(&raiz);
            c.args(["run", "--quiet", "-p", "sillar-compositor", "--features", "pruebas", "--"]).args(&args[1..]);
            proceso::ejecutar("compositor", &mut c).0
        }
        Some("vigilar-pruebas") => vigilar_pruebas(&raiz, args.get(1)),
        Some("vigilar-alcance") => vigilar_alcance(&raiz, &args[1..]),
        Some("api") => api::escribir(&raiz),
        Some("presupuestos") => presupuestos::ejecutar(&raiz, valor("--solo").as_deref(), valor("--salida").as_deref()),
        Some("historial") => {
            print!("{}", historial::informe(&historial::leer(&raiz)));
            true
        }
        Some("autoridades") => decir(autoridades::ejecutar(&raiz, &args[1..])),
        Some("deb") => decir(deb::ejecutar(&raiz, &args[1..])),
        Some("perfil") => decir(perfil::ejecutar(&raiz, &args[1..])),
        Some("codificaciones") => codificaciones::ejecutar(&raiz, args.get(1), tiene("--comprobar")),
        Some("formato-pendiente") => comprobar::formato_pendiente(&raiz, tiene("--crear")),
        Some("ensayo-actualizacion") => decir(ensayo::ejecutar(&raiz, &args[1..])),
        Some("clave") => decir(claves::ejecutar(&raiz, &args[1..], &mut claves::Terminal)),
        Some("publicacion") => {
            let ahora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            decir(publicacion::ejecutar(&raiz, &args[1..], &mut claves::Terminal, ahora))
        }
        Some("ayuda" | "--help" | "-h") => {
            print!("{AYUDA}");
            true
        }
        _ => {
            eprint!("{AYUDA}");
            false
        }
    };
    if ok { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// El error de una orden, a la salida de errores.
fn decir(r: Result<(), String>) -> bool {
    r.inspect_err(|e| eprintln!("{e}")).is_ok()
}

/// El archivo dado, o la entrada estandar solo si se pide con `-`. Sin argumento no se lee: quien
/// lanza la orden con una entrada que nadie cierra la dejaba esperando para siempre, sin gastar CPU
/// ni decir nada.
fn leer_entrada(archivo: Option<&String>) -> Result<String, String> {
    match archivo.map(String::as_str) {
        Some("-") => std::io::read_to_string(std::io::stdin()).map_err(|e| format!("entrada estandar: {e}")),
        Some(f) => std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}")),
        None => Err("falta el archivo; `-` lee de la entrada estandar (`git diff | cargo x vigilar-pruebas -`)".into()),
    }
}

fn vigilar_pruebas(raiz: &std::path::Path, archivo: Option<&String>) -> bool {
    let texto = match leer_entrada(archivo) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return false;
        }
    };
    let archivos = diff::leer(&texto);
    if archivos.is_empty() {
        println!("vigilar-pruebas: el diff no trae ningun archivo; no se ha mirado nada.");
        return true;
    }
    let h = vigilar::vigilar(&archivos, &|r| std::fs::read_to_string(raiz.join(r)).ok());
    print!("{}", vigilar::informe(&h));
    h.is_empty()
}

fn comparar_minimos(raiz: &std::path::Path, archivo: Option<&String>) -> bool {
    let r = leer_entrada(archivo).and_then(|t| minimos::leer(&t));
    let m = std::fs::read_to_string(raiz.join(minimos::ARCHIVO)).map_err(|e| e.to_string()).and_then(|t| minimos::leer(&t));
    match (m, r) {
        (Ok(mut m), Ok(r)) => {
            // Solo las suites que trae el archivo de resultados.
            m.retain(|(s, _), _| r.keys().any(|(rs, _)| rs == s));
            let c = minimos::comparar(&m, &r);
            print!("{}", c.informe());
            !c.falla()
        }
        (Err(e), _) | (_, Err(e)) => {
            eprintln!("{e}");
            false
        }
    }
}

fn vigilar_alcance(raiz: &std::path::Path, args: &[String]) -> bool {
    let mut archivo = None;
    let mut declarados = None;
    let mut maximo = alcance::MAXIMO_ARCHIVOS;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--declarados" => {
                let Some(f) = args.get(i + 1) else {
                    eprintln!("--declarados necesita un archivo");
                    return false;
                };
                match std::fs::read_to_string(f) {
                    Ok(t) => declarados = Some(t.lines().map(alcance::normalizar).filter(|l| !l.is_empty() && !l.starts_with('#')).collect()),
                    Err(e) => {
                        eprintln!("{f}: {e}");
                        return false;
                    }
                }
                i += 1;
            }
            "--maximo" => {
                match args.get(i + 1).and_then(|n| n.parse().ok()) {
                    Some(n) => maximo = n,
                    None => {
                        eprintln!("--maximo necesita un numero");
                        return false;
                    }
                }
                i += 1;
            }
            a => archivo = Some(a.to_string()),
        }
        i += 1;
    }
    let texto = match leer_entrada(archivo.as_ref()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return false;
        }
    };
    let archivos = diff::leer(&texto);
    if archivos.is_empty() {
        println!("vigilar-alcance: el diff no trae ningun archivo; no se ha mirado nada.");
        return true;
    }
    // La lista de pendientes de antes del cambio: la actual mas lo que el diff le quita.
    let mut pendientes = comprobar::leer_lista(&std::fs::read_to_string(raiz.join(comprobar::FORMATO_PENDIENTE)).unwrap_or_default());
    for a in archivos.iter().filter(|a| a.ruta() == comprobar::FORMATO_PENDIENTE) {
        pendientes.extend(
            a.lineas.iter().filter(|l| l.tipo == diff::Tipo::Quitada).map(|l| l.texto.trim().to_string()).filter(|l| !l.is_empty() && !l.starts_with('#')),
        );
    }
    let op = alcance::Opciones { declarados, maximo, pendientes };
    let leer = |r: &str| std::fs::read_to_string(raiz.join(r)).ok();
    let formateado = |r: &str| -> Option<bool> {
        let t = std::fs::read_to_string(raiz.join(r)).ok()?;
        Some(rustfmt_de_texto(raiz, &t)? == t)
    };
    let h = alcance::vigilar(&archivos, &op, &leer, &formateado);
    print!("{}", alcance::informe(&h));
    h.is_empty()
}

/// Formatea un texto con rustfmt por la entrada estandar (sin seguir sus `mod`).
fn rustfmt_de_texto(raiz: &std::path::Path, t: &str) -> Option<String> {
    use std::io::Write;
    use std::process::Stdio;
    let mut c = proceso::programa("rustfmt");
    c.current_dir(raiz).args(["--edition", "2024", "--emit", "stdout"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut hijo = c.spawn().ok()?;
    let mut entrada = hijo.stdin.take()?;
    let texto = t.to_string();
    let escritor = std::thread::spawn(move || entrada.write_all(texto.as_bytes()));
    let salida = hijo.wait_with_output().ok()?;
    let _ = escritor.join();
    salida.status.success().then(|| String::from_utf8_lossy(&salida.stdout).replace("\r\n", "\n"))
}

#[cfg(test)]
mod pruebas {
    #[test]
    fn sin_argumento_no_se_lee_la_entrada_estandar() {
        let e = super::leer_entrada(None).expect_err("sin archivo ni `-`");
        assert!(e.contains("`-`"), "{e}");
    }
}
