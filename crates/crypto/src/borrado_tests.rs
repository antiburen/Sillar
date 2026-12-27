//! El borrado de claves no se puede quitar sin que algo falle. Aqui no hay `unsafe` con el que leer la pila muerta ni
//! la memoria soltada, asi que se comprueba el texto de lo que borra.

use crate::curvas::privado::TRAMO;
use crate::prim::tests::body;

const PRIVADO: &str = include_str!("curvas/privado.rs");

/// Las lineas de codigo de `b`, sin comentarios ni blancos.
fn codigo(b: &str) -> Vec<&str> {
    b.lines().map(|l| l.split("//").next().unwrap_or("").trim()).filter(|l| !l.is_empty()).collect()
}

fn exige(src: &str, sig: &str, lineas: &[&str]) {
    let hay = codigo(body(src, sig));
    for l in lineas {
        assert!(hay.contains(l), "{sig} ya no hace `{l}`");
    }
}

/// Cada operacion publica con claves privadas llama a una funcion que no se inserta y despues limpia su pila, sin
/// salidas entre medias.
#[test]
fn las_operaciones_con_privadas_limpian_la_pila() {
    let producto = PRIVADO.split("#[cfg(test)]").next().unwrap();
    let lineas: Vec<&str> = producto.lines().collect();
    let fuera_de_linea = |nombre: &str| {
        let i = lineas.iter().position(|l| l.starts_with(&format!("fn {nombre}("))).unwrap_or_else(|| panic!("no esta {nombre}"));
        assert_eq!(lineas[i - 1], "#[inline(never)]", "{nombre} tiene que quedar fuera de linea");
    };
    let mut publicas = Vec::new();
    for l in &lineas {
        let Some(resto) = l.strip_prefix("pub fn ").or_else(|| l.strip_prefix("pub(crate) fn ")) else { continue };
        let nombre = resto.split(['(', '<']).next().unwrap();
        let cuerpo = codigo(body(producto, l));
        // La firma, las tres sentencias y la llave.
        assert_eq!(cuerpo.len(), 5, "{nombre}: {cuerpo:?}");
        let llamada = cuerpo[1].strip_prefix("let r = ").unwrap_or_else(|| panic!("{nombre}: {}", cuerpo[1]));
        let en = llamada.split('(').next().unwrap();
        assert!(en.ends_with("_en") && !llamada.contains('?'), "{nombre}: {llamada}");
        assert_eq!((cuerpo[2], cuerpo[3]), ("borrar_pila();", "r"), "{nombre} no limpia la pila al salir");
        fuera_de_linea(en);
        publicas.push(nombre);
    }
    for esperada in ["generar", "desde_privada", "ecdh", "firmar_ecdsa"] {
        assert!(publicas.contains(&esperada), "falta {esperada}");
    }
    fuera_de_linea("borrar_pila");
    exige(producto, "fn borrar_pila()", &["let mut pila = [0u64; TRAMO];", "wipe_words(&mut pila);"]);
    // Lo mas hondo medido son 15,3 KiB.
    let bytes = TRAMO * size_of::<u64>();
    assert!(bytes >= 32 << 10, "se limpian {bytes} bytes de pila");
}

/// Lo mismo con Ed25519: la semilla, el escalar y el nonce no se quedan en la pila.
#[test]
fn las_firmas_ed25519_limpian_la_pila() {
    let src = include_str!("ed25519.rs");
    for (publica, dentro) in [("pub fn public_key(", "public_key_en"), ("pub fn sign(", "sign_en")] {
        let cuerpo = codigo(body(src, publica));
        assert!(cuerpo[1].starts_with(&format!("let r = {dentro}(")) && !cuerpo[1].contains('?'), "{cuerpo:?}");
        assert_eq!((cuerpo[2], cuerpo[3], cuerpo.len()), ("borrar_pila();", "r", 5), "{publica}");
        assert!(src.contains(&format!("#[inline(never)]\nfn {dentro}(")), "{dentro} tiene que quedar fuera de linea");
    }
    assert!(src.contains("#[inline(never)]\nfn borrar_pila() {"), "borrar_pila tiene que quedar fuera de linea");
    exige(src, "fn borrar_pila()", &["let mut pila = [0u64; TRAMO];", "wipe_words(&mut pila);"]);
}

#[test]
fn lo_secreto_se_borra_al_soltarse() {
    exige(PRIVADO, "Drop for Escalar<N>", &["wipe_u64(&mut self.0);"]);
    exige(include_str!("curvas.rs"), "Drop for Punto<N>", &["wipe_u64(&mut self.x);", "wipe_u64(&mut self.y);", "wipe_u64(&mut self.z);"]);
    let lib = include_str!("lib.rs");
    exige(lib, "Drop for Secret", &["wipe(&mut self.0);"]);
    exige(lib, "pub fn wipe(", &["sillar_sys::memory::wipe(buf);"]);
    exige(lib, "fn wipe_u64(", &["sillar_sys::memory::wipe_words(buf);"]);
    let estado = ["wipe_words(&mut self.h);", "wipe_words(&mut self.buf);"];
    exige(include_str!("prim/sha1.rs"), "Drop for Sha1", &estado);
    exige(include_str!("prim/sha1.rs"), "fn compress(", &["wipe_words(&mut w);"]);
    let sha2 = include_str!("prim/sha2.rs");
    exige(sha2, "Drop for Sha256", &estado);
    exige(sha2, "Drop for Sha512", &estado);
    exige(sha2, "fn compress256(", &["wipe_words(&mut w);"]);
    exige(sha2, "fn compress512(", &["wipe_words(&mut w);"]);
    exige(include_str!("prim/heredado.rs"), "Drop for Md5", &estado);
    // Las claves de ronda y las potencias de `H`, en los dos caminos.
    exige(include_str!("prim/aes.rs"), "Drop for Aes", &["wipe_words(k);", "Claves::Cpu(_, k) => wipe(k.as_flattened_mut()),"]);
    exige(
        include_str!("prim/gcm.rs"),
        "Drop for Subclave",
        &["Subclave::Portatil(h) => wipe_words(std::slice::from_mut(h)),", "Subclave::Cpu(_, tabla) => wipe(tabla.as_flattened_mut()),"],
    );
    let mut palabras = [u64::MAX; 9];
    crate::wipe_u64(&mut palabras);
    assert_eq!(palabras, [0; 9]);
}

/// Cada operacion de RSA con datos secretos llama a una funcion que no se inserta y despues limpia su pila; los enteros
/// y los bytes secretos van en tipos que se borran al soltarse.
#[test]
fn rsa_privado_limpia_y_borra() {
    let producto = include_str!("rsa_privado.rs").split("#[cfg(test)]").next().unwrap();
    let lineas: Vec<&str> = producto.lines().collect();
    let fuera_de_linea = |nombre: &str| {
        let i = lineas.iter().position(|l| l.starts_with(&format!("fn {nombre}("))).unwrap_or_else(|| panic!("no esta {nombre}"));
        assert_eq!(lineas[i - 1], "#[inline(never)]", "{nombre} tiene que quedar fuera de linea");
    };
    let mut publicas = Vec::new();
    for l in &lineas {
        let Some(resto) = l.strip_prefix("pub fn ").or_else(|| l.strip_prefix("pub(crate) fn ")) else { continue };
        let nombre = resto.split(['(', '<']).next().unwrap();
        let cuerpo = codigo(body(producto, l));
        assert_eq!(cuerpo.len(), 5, "{nombre}: {cuerpo:?}");
        let llamada = cuerpo[1].strip_prefix("let r = ").unwrap_or_else(|| panic!("{nombre}: {}", cuerpo[1]));
        let en = llamada.split('(').next().unwrap();
        assert!(en.ends_with("_en") && !llamada.contains('?'), "{nombre}: {llamada}");
        assert_eq!((cuerpo[2], cuerpo[3]), ("borrar_pila();", "r"), "{nombre} no limpia la pila al salir");
        fuera_de_linea(en);
        publicas.push(nombre);
    }
    for esperada in ["valida", "comprobada", "firmar", "cifrar_oaep", "descifrar_oaep", "generar"] {
        assert!(publicas.contains(&esperada), "falta {esperada}");
    }
    fuera_de_linea("borrar_pila");
    exige(producto, "fn borrar_pila()", &["let mut pila = [0u64; TRAMO];", "wipe_words(&mut pila);"]);
    let fijo = include_str!("num/secreto.rs");
    exige(fijo, "pub(crate) fn borrar(&mut self)", &["wipe_u64(&mut self.0);"]);
    exige(fijo, "impl Drop for Num", &["self.borrar();"]);
    exige(fijo, "pub(crate) struct Mont", &["m: Num,", "r2: Num,"]);
    exige(producto, "struct Privada", &["p: Mont,", "q: Mont,", "dp: Num,", "dq: Num,", "qi: Num,"]);
    // Los bytes secretos, tambien.
    exige(producto, "fn a_bytes(", &["let mut b = Secret(vec![0; largo]);"]);
    exige(producto, "fn codificar_pss(", &["let mut em = Secret(vec![0; k]);"]);
    exige(producto, "fn codificar_oaep(", &["let mut em = Secret(vec![0; k]);"]);
    exige(producto, "fn cegar(&self", &["let mut b = Secret(vec![0; self.k]);"]);
    exige(producto, "fn mgf1_xor(", &["wipe(&mut bloque);"]);
    exige(include_str!("rsa_privado/primos.rs"), "fn al_azar(", &["let mut b = Secret(vec![0; bits.div_ceil(8)]);"]);
}

/// `black_box` sirve de barrera de tiempo constante, no para borrar: no garantiza que la escritura quede. Un borrado
/// hecho con el se reconoce en que le pasa la referencia de lo borrado.
#[test]
fn ningun_borrado_depende_de_black_box() {
    let mut pendientes = vec![std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut vistos = 0;
    while let Some(dir) = pendientes.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            let nombre = p.file_name().unwrap().to_string_lossy().into_owned();
            if p.is_dir() {
                pendientes.push(p);
            } else if nombre.ends_with(".rs") && !nombre.ends_with("tests.rs") {
                vistos += 1;
                let src = std::fs::read_to_string(&p).unwrap();
                for l in codigo(&src) {
                    assert!(!l.contains("black_box(&") && !l.contains("black_box((&"), "{}: {l}", p.display());
                }
            }
        }
    }
    assert!(vistos > 30, "no se han mirado las fuentes: {vistos}");
}

/// Lo que se lee de una privada va desde el principio a algo que se borra al soltarse, tambien si la lectura falla a
/// medias, y HKDF no deja el sobrante. (Lo que queda en la memoria se mira en `tests/borrado_memoria.rs`, en Linux.)
#[test]
fn lo_leido_de_una_privada_no_queda_suelto() {
    let rsa = include_str!("rsa.rs");
    exige(rsa, "fn private_from_der(", &["let mut k = vacia(Vec::new(), Vec::new());", "*v = r.uint().ok_or(BAD_DER)?.to_vec();"]);
    exige(rsa, "fn import_jwk(", &["*v = std::mem::take(&mut jwk_bytes(texto)?.0);"]);
    exige(include_str!("hmac.rs"), "fn hkdf(", &["wipe(&mut out[len..]);"]);
}
