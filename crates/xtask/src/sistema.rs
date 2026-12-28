//! Pruebas que en Linux no se pueden ejecutar: falta una pieza del sistema o de la maquina.
//!
//! `pruebas/linux.txt` las nombra una a una o por archivo de pruebas, con el motivo. El corredor propio
//! y `probar humo` no las ejecutan y escriben `OMITIDA <prueba>: <motivo>` por cada una. En otros
//! sistemas no se omite nada; con `--cargo`, tampoco.

use crate::proceso;
use std::path::Path;

pub const ARCHIVO: &str = "pruebas/linux.txt";

/// Lo que puede faltar para una prueba.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Falta {
    Siempre,
    Compositor,
    Userns,
}

/// `<paquete> <objetivo> | <prueba> | <falta> | <motivo>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrada {
    pub paquete: String,
    /// Como en el corredor: `--lib`, `--bin x` o `--test x`.
    pub objetivo: Vec<String>,
    /// Nombre de la prueba; `*` vale por cualquier trozo.
    pub prueba: String,
    pub faltan: Vec<Falta>,
    pub motivo: String,
}

/// Los archivos de pruebas del navegador que no dicen en `ARCHIVO` lo que necesitan, como (ruta, mensaje). Los
/// que abren su ventana (`app::run`) necesitan compositor y espacios de usuario; los que solo arrancan sus
/// procesos (`child_main`, `child_entry`), espacios de usuario: sin decirlo, donde falten fallan en vez de
/// omitirse. Los de `#![cfg(target_os = "linux")]` traen su compositor y fallan a proposito; los de Windows no se
/// compilan aqui. `pruebas` es (ruta, texto) de los archivos de pruebas del repositorio.
pub fn sin_declarar(lista: &[Entrada], pruebas: &[(String, String)]) -> Vec<(String, String)> {
    const CARPETA: &str = "crates/browser/tests/";
    let fuente = |n: String| pruebas.iter().find(|p| p.0.strip_prefix(CARPETA) == Some(n.as_str())).map(|p| p.1.as_str());
    let mut out = Vec::new();
    for (ruta, texto) in pruebas {
        let Some(nombre) = ruta.strip_prefix(CARPETA).and_then(|r| r.strip_suffix(".rs")).filter(|n| !n.contains('/')) else { continue };
        if texto.lines().any(|l| l == "#![cfg(windows)]" || l == "#![cfg(target_os = \"linux\")]") {
            continue;
        }
        // Lo suyo y los modulos que declara, por si la ventana la abre una ayuda comun.
        let modulos = texto.lines().filter_map(|l| l.trim().strip_prefix("mod ")?.strip_suffix(';'));
        let ayudas = modulos.flat_map(|m| [fuente(format!("{m}.rs")), fuente(format!("{m}/mod.rs"))]).flatten();
        let todo: Vec<&str> = std::iter::once(texto.as_str()).chain(ayudas).collect();
        let usa = |que: &str| todo.iter().any(|t| t.contains(que));
        let (faltan, campo): (&[Falta], _) = if usa("app::run") {
            (&[Falta::Compositor, Falta::Userns], "compositor userns")
        } else if usa("::child_main(") || usa("::child_entry") {
            (&[Falta::Userns], "userns")
        } else {
            continue;
        };
        let dicho = |e: &Entrada| e.paquete == "sillar" && e.objetivo == ["--test", nombre] && faltan.iter().all(|f| e.faltan.contains(f));
        if !lista.iter().any(dicho) {
            out.push((ruta.clone(), format!("arranca el navegador y {ARCHIVO} no lo dice: `sillar --test {nombre} | * | {campo} | <motivo>`")));
        }
    }
    out
}

/// Lo que hay en esta maquina.
#[derive(Debug, Clone, Copy)]
pub struct Entorno {
    pub compositor: bool,
    pub userns: bool,
}

pub fn leer(texto: &str) -> Result<Vec<Entrada>, String> {
    let mut out = Vec::new();
    for (n, l) in texto.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let mal = || format!("{ARCHIVO}:{}: se espera `paquete objetivo | prueba | falta | motivo`", n + 1);
        let campos: Vec<&str> = l.split('|').map(str::trim).collect();
        let [donde, prueba, falta, motivo] = campos[..] else { return Err(mal()) };
        let mut donde = donde.split_whitespace().map(str::to_string);
        let paquete = donde.next().ok_or_else(mal)?;
        let objetivo: Vec<String> = donde.collect();
        let faltan = falta
            .split_whitespace()
            .map(|f| match f {
                "siempre" => Ok(Falta::Siempre),
                "compositor" => Ok(Falta::Compositor),
                "userns" => Ok(Falta::Userns),
                _ => Err(mal()),
            })
            .collect::<Result<Vec<_>, _>>()?;
        if objetivo.is_empty() || prueba.is_empty() || faltan.is_empty() || motivo.is_empty() {
            return Err(mal());
        }
        out.push(Entrada { paquete, objetivo, prueba: prueba.into(), faltan, motivo: motivo.into() });
    }
    Ok(out)
}

/// Las entradas a las que les falta algo en `e`.
pub fn aplicables(lista: Vec<Entrada>, e: Entorno) -> Vec<Entrada> {
    let falta = |f: &Falta| match f {
        Falta::Siempre => true,
        Falta::Compositor => !e.compositor,
        Falta::Userns => !e.userns,
    };
    lista.into_iter().filter(|x| x.faltan.iter().any(falta)).collect()
}

/// El socket de Wayland que buscaria el navegador, y si los programas pueden crear espacios de usuario.
fn entorno() -> Entorno {
    let nombre = std::env::var_os("WAYLAND_DISPLAY").filter(|v| !v.is_empty()).unwrap_or_else(|| "wayland-0".into());
    // Una ruta absoluta sustituye a la carpeta.
    let socket = Path::new(&std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default()).join(nombre);
    let compositor = socket.is_absolute() && socket.exists();
    let userns = proceso::capturar(proceso::programa("unshare").args(["-U", "-r", "true"])).0;
    Entorno { compositor, userns }
}

/// Lo que no se ejecuta en esta maquina. Vacio fuera de Linux.
pub fn cargar(raiz: &Path) -> Result<Vec<Entrada>, String> {
    if !cfg!(target_os = "linux") {
        return Ok(Vec::new());
    }
    let texto = std::fs::read_to_string(raiz.join(ARCHIVO)).map_err(|e| format!("{ARCHIVO}: {e}"))?;
    Ok(aplicables(leer(&texto)?, entorno()))
}

fn casa(patron: &str, nombre: &str) -> bool {
    let trozos: Vec<&str> = patron.split('*').collect();
    let [primero, medio @ .., ultimo] = &trozos[..] else { return patron == nombre };
    let Some(mut resto) = nombre.strip_prefix(primero) else { return false };
    for t in medio {
        let Some(i) = resto.find(t) else { return false };
        resto = &resto[i + t.len()..];
    }
    resto.ends_with(ultimo)
}

/// Las pruebas de un binario que no se ejecutan, con su motivo, y las entradas suyas que no casan con
/// ninguna de las que declara.
pub fn de_binario(lista: &[Entrada], paquete: &str, objetivo: &[String], declaradas: &[String]) -> (Vec<(String, String)>, Vec<String>) {
    let mut omitir: Vec<(String, String)> = Vec::new();
    let mut sin_prueba = Vec::new();
    for e in lista.iter().filter(|e| e.paquete == paquete && e.objetivo == objetivo) {
        let mut casan = 0;
        for n in declaradas.iter().filter(|n| casa(&e.prueba, n)) {
            casan += 1;
            if !omitir.iter().any(|(o, _)| o == n) {
                omitir.push((n.clone(), e.motivo.clone()));
            }
        }
        if casan == 0 {
            sin_prueba.push(format!("{ARCHIVO}: `{} {} | {}` no casa con ninguna prueba", e.paquete, e.objetivo.join(" "), e.prueba));
        }
    }
    (omitir, sin_prueba)
}

/// Los nombres de una salida de `--list --format terse`.
pub fn nombres(salida: &str) -> Vec<String> {
    salida.lines().filter_map(|l| l.strip_suffix(": test")).map(str::to_string).collect()
}

/// Argumentos del arnes para no ejecutar esas pruebas.
pub fn argumentos(omitir: &[(String, String)]) -> Vec<String> {
    let mut v = Vec::new();
    if !omitir.is_empty() {
        v.push("--exact".to_string());
        v.extend(omitir.iter().flat_map(|(n, _)| ["--skip".to_string(), n.clone()]));
    }
    v
}

pub fn decir(omitir: &[(String, String)]) {
    for (n, m) in omitir {
        eprintln!("OMITIDA {n}: {m}");
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn lista() -> Vec<Entrada> {
        leer(
            "# c\n\np --lib | a::* | siempre | sin a\np --test t | * | compositor userns | sin ventana\np --test t | b | userns | sin espacios\np --test u | c | userns | x\n",
        )
        .unwrap()
    }

    fn textos(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn se_omite_solo_lo_que_le_falta_algo() {
        let todo = Entorno { compositor: true, userns: true };
        assert_eq!(aplicables(lista(), todo).len(), 1);
        assert_eq!(aplicables(lista(), Entorno { compositor: false, ..todo }).len(), 2);
        assert_eq!(aplicables(lista(), Entorno { userns: false, ..todo }).len(), 4);
    }

    #[test]
    fn solo_las_del_binario_y_se_dice_la_entrada_sin_prueba() {
        let declaradas = textos(&["a::uno", "a::dos", "otra_a::no"]);
        let (o, s) = de_binario(&lista(), "p", &textos(&["--lib"]), &declaradas);
        assert_eq!(o.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["a::uno", "a::dos"]);
        assert!(s.is_empty());
        assert_eq!(argumentos(&o[..1]), ["--exact", "--skip", "a::uno"]);
        assert!(argumentos(&[]).is_empty());
        let (o, s) = de_binario(&lista(), "p", &textos(&["--test", "u"]), &declaradas);
        assert!(o.is_empty());
        assert_eq!(s.len(), 1, "{s:?}");
        assert!(de_binario(&lista(), "q", &textos(&["--lib"]), &declaradas).0.is_empty());
    }

    #[test]
    fn el_asterisco_vale_por_cualquier_trozo() {
        assert!(casa("*", "x::y") && casa("*::userns_*", "m::userns_a") && casa("a*b", "ab"));
        assert!(!casa("*::userns_*", "m::other") && !casa("ab", "abc") && !casa("a*b", "a") && !casa("ab*ba", "aba"));
        assert_eq!(nombres("a: test\nb::c: test\n\n2 tests, 0 benchmarks\n"), ["a", "b::c"]);
    }

    #[test]
    fn una_linea_incompleta_es_un_error() {
        for mala in ["p --lib | a | siempre", "p | a | siempre | m", "p --lib | a | nunca | m", "p --lib | a |  | m", "p --lib |  | siempre | m"] {
            assert!(leer(mala).is_err(), "{mala}");
        }
    }

    /// La lista del repositorio se lee y nombra paquetes y archivos de pruebas que existen.
    #[test]
    fn la_lista_del_repositorio_esta_bien_escrita() {
        let raiz = proceso::raiz();
        let g = crate::grafo::Grafo::leer(&raiz).unwrap();
        let lista = leer(&std::fs::read_to_string(raiz.join(ARCHIVO)).unwrap()).unwrap();
        assert!(!lista.is_empty());
        for e in lista {
            let c = g.crates.get(&e.paquete).unwrap_or_else(|| panic!("{} no es del workspace", e.paquete));
            if e.objetivo[0] == "--test" {
                assert!(raiz.join(&c.dir).join("tests").join(format!("{}.rs", e.objetivo[1])).is_file(), "{e:?}");
            }
        }
    }

    #[test]
    fn toda_prueba_que_abre_el_navegador_dice_lo_que_necesita() {
        let archivo = |n: &str, t: &str| (format!("crates/browser/tests/{n}"), t.to_string());
        let pruebas = [
            archivo("ventana.rs", "fn f() { sillar::app::run(o, t); }"),
            archivo("procesos.rs", "fn f() { sillar::renderer::child_main(e); }"),
            archivo("con_ayuda.rs", "mod ayuda;\n"),
            archivo("ayuda/mod.rs", "pub fn abre() { sillar::app::run(o, t); }"),
            archivo("sin_nada.rs", "fn f() {}"),
            archivo("solo_windows.rs", "#![cfg(windows)]\nfn f() { sillar::app::run(o, t); }"),
            archivo("linux_propia.rs", "#![cfg(target_os = \"linux\")]\nfn f() { sillar::app::run(o, t); }"),
        ];
        let malas = |lista: &str| sin_declarar(&leer(lista).unwrap(), &pruebas).into_iter().map(|p| p.0).collect::<Vec<_>>();
        let ruta = |n: &str| format!("crates/browser/tests/{n}.rs");
        assert_eq!(malas(""), [ruta("ventana"), ruta("procesos"), ruta("con_ayuda")]);
        // Con la mitad de lo que necesita no basta.
        assert_eq!(malas("sillar --test ventana | * | userns | m\nsillar --test procesos | una | userns | m"), [ruta("ventana"), ruta("con_ayuda")]);
        assert!(malas("sillar --test ventana | * | compositor userns | m\nsillar --test procesos | * | userns | m\nsillar --test con_ayuda | * | compositor userns | m").is_empty());
    }

    /// Sin el compositor, la CI omitiria en verde casi todas las pruebas del navegador.
    #[test]
    fn la_ci_de_linux_prueba_bajo_el_compositor() {
        let ruta = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.github/workflows/ci.yml");
        let ci = std::fs::read_to_string(ruta).unwrap().replace("\r\n", "\n");
        let linux = ci.split_once("\n  linux:\n").expect("el trabajo linux").1;
        assert!(linux.contains("run: cargo x compositor -- cargo x probar completo"), "{linux}");
    }
}
