//! `cargo x perfil`: el perfil con el que se compila el ejecutable publicado (`-Cprofile-use`).
//! Ejecuta los interpretes de JavaScript y de WebAssembly, instrumentados, con programas de
//! entrenamiento; el compilador ordena despues su codigo segun lo que de verdad se ejecuta.
//! Un perfil de otro codigo no rompe nada: lo que no casa se compila como sin el.

use crate::proceso;
use std::path::{Path, PathBuf};

/// Programa de JavaScript de entrenamiento.
const PAGINA: &str = "pruebas/perfil/pagina.js";
/// Lo que se le deja como mucho, en ms: instrumentado va varias veces mas despacio.
const TOPE: &str = "600000";

/// `llvm-profdata` del componente `llvm-tools` de rustup.
fn profdata(raiz: &Path) -> Result<PathBuf, String> {
    let rustc = |args: &[&str]| {
        let (ok, s) = proceso::capturar(proceso::programa(&std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into())).args(args).current_dir(raiz));
        if ok { Ok(s) } else { Err(format!("rustc {args:?}: {s}")) }
    };
    let sysroot = rustc(&["--print", "sysroot"])?;
    let version = rustc(&["-vV"])?;
    let host = version.lines().find_map(|l| l.strip_prefix("host: ")).ok_or("rustc -vV no dice el host")?;
    let p = Path::new(sysroot.trim()).join("lib/rustlib").join(host).join("bin").join(format!("llvm-profdata{}", std::env::consts::EXE_SUFFIX));
    if p.is_file() { Ok(p) } else { Err(format!("falta {}: rustup component add llvm-tools", p.display())) }
}

fn paso(nombre: &str, c: &mut std::process::Command) -> Result<(), String> {
    if proceso::ejecutar(nombre, c).0 { Ok(()) } else { Err(format!("{nombre}: ha fallado")) }
}

pub fn ejecutar(raiz: &Path, args: &[String]) -> Result<(), String> {
    let salida = match args {
        [o, f] if o == "--salida" => std::path::absolute(f).map_err(|e| format!("{f}: {e}"))?,
        _ => return Err("uso: cargo x perfil --salida <archivo>".into()),
    };
    let profdata = profdata(raiz)?;
    // Carpeta propia, que se vacia: los datos de una ejecucion anterior no se mezclan.
    let datos = proceso::datos_locales(raiz).join("perfil");
    if datos.exists() {
        std::fs::remove_dir_all(&datos).map_err(|e| format!("{}: {e}", datos.display()))?;
    }
    let (crudos, compilado) = (datos.join("crudos"), datos.join("compilado"));
    std::fs::create_dir_all(&crudos).map_err(|e| format!("{}: {e}", crudos.display()))?;
    // Las mismas opciones que el ejecutable (RUSTFLAGS), mas la instrumentacion.
    let opciones = format!("{} -Cprofile-generate={}", std::env::var("RUSTFLAGS").unwrap_or_default(), crudos.display());
    let compilar = |paquete: &str, ejemplo: &str| {
        let mut c = proceso::cargo(raiz);
        c.args(["build", "--release", "--locked", "-p", paquete, "--example", ejemplo]).env("RUSTFLAGS", opciones.trim()).env("CARGO_TARGET_DIR", &compilado);
        paso(&format!("compilar {paquete} instrumentado"), &mut c)
    };
    let ejemplo = |n: &str| compilado.join("release/examples").join(format!("{n}{}", std::env::consts::EXE_SUFFIX));
    compilar("sillar-js", "run")?;
    compilar("sillar-wasm", "banco")?;
    let programa = |n: &str| proceso::programa(&ejemplo(n).to_string_lossy());
    paso("entrenar JavaScript", programa("run").arg(raiz.join(PAGINA)).arg(TOPE))?;
    paso("entrenar WebAssembly", programa("banco").args(["--veces", "1"]))?;
    paso("juntar", proceso::programa(&profdata.to_string_lossy()).args(["merge", "-o"]).arg(&salida).arg(&crudos))?;
    std::fs::remove_dir_all(&datos).map_err(|e| format!("{}: {e}", datos.display()))
}
