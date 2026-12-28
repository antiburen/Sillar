//! `cargo x arm`: que los crates puros sigan compilando para ARM de 64 bits. Solo comprueba la compilacion
//! (`cargo check`): no enlaza ni ejecuta nada, asi que no hace falta mas que la biblioteca estandar del objetivo.

use crate::grafo::Grafo;
use crate::proceso;
use std::collections::BTreeSet;
use std::path::Path;

pub const OBJETIVO: &str = "aarch64-unknown-linux-gnu";

fn es_del_sistema(nombre: &str) -> bool {
    nombre == "sillar-sys" || nombre.starts_with("sillar-sys-")
}

/// Los crates puros: los que no son de llamadas al sistema (`sys*`) ni dependen de uno, directa o
/// indirectamente. Las dependencias solo de pruebas no cuentan.
pub fn puros(g: &Grafo) -> BTreeSet<&str> {
    let mut impuros: BTreeSet<&str> = g.crates.keys().map(String::as_str).filter(|n| es_del_sistema(n)).collect();
    loop {
        let antes = impuros.len();
        for c in g.crates.values() {
            if c.normales.iter().any(|d| impuros.contains(d.as_str())) {
                impuros.insert(&c.nombre);
            }
        }
        if impuros.len() == antes {
            break;
        }
    }
    g.crates.keys().map(String::as_str).filter(|n| !impuros.contains(n)).collect()
}

pub fn ejecutar(raiz: &Path) -> bool {
    let g = match Grafo::leer(raiz) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("{e}");
            return false;
        }
    };
    let puros = puros(&g);
    let mut c = proceso::cargo(raiz);
    // Con las pruebas: tambien ellas han de compilar donde no hay SIMD de x86.
    c.args(["check", "--all-targets", "--target", OBJETIVO]);
    for p in &puros {
        c.args(["-p", p]);
    }
    let (bien, _) = proceso::ejecutar(&format!("cargo check --target {OBJETIVO} ({} crates puros)", puros.len()), &mut c);
    if !bien {
        eprintln!("Si falta la biblioteca estandar del objetivo: rustup target add {OBJETIVO}");
    }
    bien
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_puros_son_los_que_no_llegan_a_sys() {
        let g = Grafo::leer(&proceso::raiz()).expect("el grafo del repositorio");
        let p = puros(&g);
        for c in ["sillar-arch", "sillar-vp8", "sillar-opus", "sillar-codecs", "sillar-image", "sillar-layout"] {
            assert!(p.contains(c), "{c} deberia ser puro");
        }
        // El propio sistema, quien depende de el directamente y quien solo llega a traves de otro.
        for c in ["sillar-sys", "sillar-sys-ffi", "sillar-sys-jail", "sillar-crypto", "sillar-net", "sillar-xtask"] {
            assert!(!p.contains(c), "{c} no es puro");
        }
    }
}
