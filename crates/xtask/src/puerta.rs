//! La puerta del cifrado: los demas crates lo piden a `sillar-crypto`, que es el unico que habla con
//! `sillar_sys::crypto`; y lo que en las pruebas aparta el cifrado del sistema no llega al ejecutable que se publica.

use crate::comprobar::{Problema, error};
use crate::rust;

/// Los dos crates que nombran `sillar_sys::crypto`: quien lo tiene y la puerta.
const DUENOS: [&str; 2] = ["crates/sys/", "crates/crypto/"];

/// Lineas de `codigo` (sin comentarios ni cadenas) que llegan a `sillar_sys::crypto`: por su ruta, en un grupo de
/// `use`, o dandole a `sillar_sys` otro nombre o importandolo entero.
fn saltos(codigo: &str) -> Vec<usize> {
    let mut out = Vec::new();
    for p in rust::palabras(codigo, "sillar_sys") {
        let resto = codigo[p + "sillar_sys".len()..].trim_start();
        let llega = match resto.strip_prefix("::") {
            Some(r) => {
                let r = r.trim_start();
                r.starts_with('*') || empieza_por(r, "crypto") || r.strip_prefix('{').is_some_and(en_el_grupo)
            }
            None => empieza_por(resto, "as"),
        };
        if llega {
            out.push(rust::linea_de(codigo, p));
        }
    }
    out
}

fn empieza_por(texto: &str, palabra: &str) -> bool {
    texto.strip_prefix(palabra).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
}

/// Si el grupo de `use` abierto (lo que sigue a `{`) trae `crypto`, todo (`*`) o `self` con otro nombre.
fn en_el_grupo(grupo: &str) -> bool {
    let mut hondo = 0usize;
    let mut entrada = 0;
    for (i, c) in grupo.char_indices() {
        match c {
            '{' => hondo += 1,
            '}' | ',' if hondo == 0 => {
                let e = grupo[entrada..i].trim();
                let otro_nombre = e.strip_prefix("self").is_some_and(|r| empieza_por(r.trim_start(), "as"));
                if empieza_por(e, "crypto") || e.starts_with('*') || otro_nombre {
                    return true;
                }
                if c == '}' {
                    return false;
                }
                entrada = i + 1;
            }
            '}' => hondo -= 1,
            _ => {}
        }
    }
    false
}

/// La puerta en un `.rs`: `codigo` ya sin comentarios ni cadenas.
pub fn comprobar_rs(rel: &str, codigo: &str) -> Vec<Problema> {
    if !rel.starts_with("crates/") || DUENOS.iter().any(|d| rel.starts_with(d)) {
        return Vec::new();
    }
    let m = "el cifrado se pide a `sillar-crypto` (`fachada`, `seal`), no a `sillar_sys::crypto`";
    saltos(codigo).into_iter().map(|l| error(rel, l, "puerta", m.into())).collect()
}

/// En lo que compila para publicar no se activan caracteristicas: `pruebas` traeria, entre otros ganchos, la variable
/// que aparta el cifrado del sistema.
pub fn comprobar_publicacion(rel: &str, texto: &str) -> Vec<Problema> {
    let m = "una compilacion `--release` de la publicacion no activa caracteristicas (`pruebas` no llega al ejecutable)";
    let activa = |l: &str| l.contains("cargo") && l.contains("--release") && (l.contains("--features") || l.contains("--all-features") || l.contains(" -F "));
    texto.lines().enumerate().filter(|(_, l)| activa(l)).map(|(i, _)| error(rel, i + 1, "puerta", m.into())).collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn nadie_salta_la_puerta() {
        let de = |src: &str| comprobar_rs("crates/net/src/a.rs", &rust::solo_codigo(src)).iter().map(|p| p.linea).collect::<Vec<_>>();
        for salta in [
            "use sillar_sys::crypto::sha256;",
            "let x = sillar_sys::crypto::random_u64();",
            "use sillar_sys::{crypto, replace};",
            "use sillar_sys::{replace::{Bad, Stored}, crypto::keys};",
            "use sillar_sys :: crypto :: keys;",
            "use sillar_sys as s;",
            "use sillar_sys::{self as s};",
            "use sillar_sys::*;",
        ] {
            assert_eq!(de(salta), [1], "{salta}");
        }
        assert_eq!(de("use sillar_sys::{\n    replace,\n    crypto::hash,\n};"), [1]);
        for bien in [
            "use sillar_sys::replace::{Bad, Stored};",
            "use sillar_sys::{random, scratch::Scratch};",
            "use sillar_crypto::fachada::sha256; // antes sillar_sys::crypto",
            "let m = \"sillar_sys::crypto\";",
            "use sillar_sys::cryptography_free;",
            "use sillar_sys_ffi::w32;",
        ] {
            assert_eq!(de(bien), [0; 0], "{bien}");
        }
        for dueno in ["crates/crypto/src/fachada.rs", "crates/sys/src/tls.rs"] {
            assert!(comprobar_rs(dueno, "use sillar_sys::crypto::hash;").is_empty());
        }
    }

    #[test]
    fn la_release_sale_en_borrador_y_con_la_etiqueta_de_la_version() {
        let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let flujo = std::fs::read_to_string(raiz.join(".github/workflows/release.yml")).unwrap().replace('\r', "");
        let crean: Vec<&str> = flujo.lines().filter(|l| l.contains("gh release create")).collect();
        assert!(!crean.is_empty() && crean.iter().all(|l| l.contains("--draft")), "{crean:?}");
        // La etiqueta se compara con la version antes de compilar.
        let compara = flujo.find("[ \"$TAG\" != \"$esperada\" ]").expect("sin comparar la etiqueta");
        assert!(flujo.contains("esperada=\"v${version}\"") && compara < flujo.find("cargo build --release").unwrap());
    }

    #[test]
    fn la_release_no_cambia_un_borrador_ajeno_ni_presta_el_permiso_al_compilar() {
        let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let flujo = std::fs::read_to_string(raiz.join(".github/workflows/release.yml")).unwrap().replace('\r', "");
        // Un trabajo por paquete; en cada uno, solo el ultimo paso tiene el permiso y no compila.
        let (trabajos, prueban): (Vec<&str>, Vec<&str>) = flujo.split("\n    steps:\n").skip(1).partition(|t| t.contains("cargo build"));
        assert_eq!((trabajos.len(), prueban.len()), (2, 2));
        // Los que prueban lo publicado lo bajan con el permiso en su primer paso, y no cambian nada con el.
        for t in prueban {
            let (baja, resto) = t.split_once("\n      - name: ").unwrap();
            assert!(baja.contains("github.token") && baja.contains("gh release download") && !resto.contains("github.token"), "{baja}");
            assert!(!["gh release upload", "gh release create", "gh release edit", "gh release delete", "gh api", "git push"].iter().any(|x| t.contains(x)));
        }
        for t in trabajos {
            assert_eq!(t.matches("github.token").count(), 1);
            let (antes, ultimo) = t.rsplit_once("\n      - name: ").unwrap();
            assert!(!antes.contains("github.token") && antes.contains("cargo build"), "el token llega a pasos que compilan");
            assert!(ultimo.contains("github.token") && !ultimo.contains("cargo "), "{ultimo}");
            assert!(ultimo.contains("$GITHUB_SHA") && ultimo.contains("gh release upload"));
        }
        assert!(flujo.contains("group: release-${{ inputs.tag || github.ref_name }}"), "dos ejecuciones de la misma etiqueta a la vez");
        let compara = flujo.find("[ \"$commit\" != \"$GITHUB_SHA\" ]").expect("sin mirar de que commit es el borrador");
        assert!(compara < flujo.find("gh release upload").unwrap());
    }

    #[test]
    fn la_variable_de_pruebas_no_llega_a_la_publicacion() {
        let raiz = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let leer = |f: &str| std::fs::read_to_string(raiz.join(f)).unwrap().replace('\r', "");
        // El nombre que lee la puerta es el que busca en el ejecutable quien lo empaqueta.
        let puerta = leer("crates/crypto/src/fachada.rs");
        assert!(puerta.contains("std::env::var(\"SILLAR_CRIPTO\")"));
        assert!(puerta.contains("#[cfg(any(test, feature = \"pruebas\"))]\nfn apartado()"));
        let empaquetar = leer(".github/scripts/package-release.ps1");
        assert!(empaquetar.contains("Contains('SILLAR_CRIPTO')") && empaquetar.contains("throw"));
        let flujo = leer(".github/workflows/release.yml");
        assert!(flujo.contains("cargo build --release"));
        assert!(comprobar_publicacion(".github/workflows/release.yml", &flujo).is_empty());
        for mala in ["cargo build --release -p sillar --features pruebas", "cargo build --release --all-features", "cargo b --release -F sillar/pruebas"] {
            assert_eq!(comprobar_publicacion("x.yml", mala).len(), 1, "{mala}");
        }
        assert!(comprobar_publicacion("x.yml", "cargo test --features pruebas\ncargo build --release --locked -p sillar").is_empty());
    }
}
