//! La puerta del cifrado: los demas crates lo piden a `sillar-crypto`, que es el unico que habla con
//! `sillar_sys::crypto`.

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
}
