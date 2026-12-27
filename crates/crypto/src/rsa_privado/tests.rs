//! RSA con la privada: vectores fijos, fallos provocados, cegado, relleno OAEP, coherencia al importar y revision del
//! texto de lo que ha de ser de tiempo constante. Las claves, firmas y textos cifrados fijos salen de un modelo propio de
//! RFC 8017 (no son datos de terceros): el mensaje firmado es `x`, el resumen SHA-256 y la etiqueta OAEP `L`. Con
//! `SILLAR_WYCHEPROOF_DIR`, ademas, los vectores de firma y de OAEP de Wycheproof.

use std::path::Path;

use super::*;
use crate::azar_tests::Azar as Semilla;
use crate::num::Modulo;
use crate::prim::tests::body;

use crate::vectores::{J, Tally, hex, omitida, run_family};

include!("tests/fijos.rs");

fn clave(c: &[&str; 8]) -> RsaPrivate {
    let v = |i: usize| hex(c[i]);
    RsaPrivate { n: v(0), e: v(1), d: v(2), p: v(3), q: v(4), dp: v(5), dq: v(6), qi: v(7) }
}

fn publica(k: &RsaPrivate) -> RsaPublic {
    RsaPublic { n: k.n.clone(), e: k.e.clone() }
}

fn lista(c: &[&str; 8]) -> Privada {
    Privada::nueva(&clave(c)).unwrap()
}

fn resumen(h: Hash, m: &[u8]) -> Vec<u8> {
    let mut out = vec![0; h.len()];
    resumir_en(h, &[m], &mut out);
    out
}

/// Fuente de azar repetible.
fn semilla(etiqueta: &str) -> impl FnMut(&mut [u8]) -> Result<(), Error> + use<> {
    let mut a = Semilla::con_semilla(etiqueta);
    move |b| {
        a.llenar(b);
        Ok(())
    }
}

fn sin_azar(_: &mut [u8]) -> Result<(), Error> {
    Err(Error::Operation("sin azar"))
}

const FIJAS: [(&[&str; 8], &str); 4] = [(&CLAVE, F_CLAVE), (&DESIGUAL, F_DESIGUAL), (&IMPAR_1025, F_IMPAR_1025), (&EXPONENTE_GRANDE, F_EXPONENTE_GRANDE)];

/// PKCS #1 v1.5 es determinista: con claves de primos iguales y desiguales, modulo de 1025 bits, `e = 3` y `e` de ocho
/// bytes, la firma es la del modelo.
#[test]
fn firmas_fijas_pkcs1() {
    for (c, firma) in FIJAS {
        let k = clave(c);
        let h = resumen(Hash::Sha256, b"x");
        assert_eq!(firmar(&k, Hash::Sha256, &h, RsaSignPad::Pkcs1).unwrap(), hex(firma));
        assert!(Publica::nueva(&k.n, &k.e).unwrap().verificar_pkcs1_publico(Hash::Sha256, &h, &hex(firma)));
        assert!(valida(&k) && comprobada(&k).is_ok());
    }
}

/// Con la sal dada, PSS tambien: la firma es la del modelo.
#[test]
fn firmas_fijas_pss() {
    for (c, sal, firma) in [(&CLAVE, 32usize, PSS_SAL_32), (&CLAVE, 0, PSS_SAL_0), (&IMPAR_1025, 32, PSS_1025)] {
        let k = lista(c);
        let h = resumen(Hash::Sha256, b"x");
        let mut fija = |b: &mut [u8]| {
            b.iter_mut().zip(1u8..).for_each(|(x, i)| *x = i);
            Ok(())
        };
        let em = codificar_pss(Hash::Sha256, sal, &h, k.bits, &mut fija).unwrap();
        assert_eq!(k.operar(&em.0, &mut semilla("pss")).unwrap().0, hex(firma), "sal {sal}");
    }
}

#[test]
fn pss_con_cada_resumen_y_las_sales_de_los_bordes() {
    let k = generar(1088).unwrap();
    let p = Publica::nueva(&k.n, &k.e).unwrap();
    for h in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        let r = resumen(h, b"mensaje");
        let maximo = (136 - h.len() - 2) as u32;
        for sal in [0, 20.min(maximo), h.len() as u32, maximo] {
            if sal > maximo {
                continue;
            }
            let f = firmar(&k, h, &r, RsaSignPad::Pss { salt: sal }).unwrap();
            assert!(p.verificar_pss_publico(h, sal as usize, &r, &f), "{h:?} sal {sal}");
        }
        for sal in [maximo + 1, u32::MAX] {
            assert!(firmar(&k, h, &r, RsaSignPad::Pss { salt: sal }).is_err(), "{h:?} sal {sal}");
        }
        assert!(firmar(&k, h, &r[1..], RsaSignPad::Pss { salt: 0 }).is_err());
        assert!(firmar(&k, h, &r[1..], RsaSignPad::Pkcs1).is_err());
    }
    // Dos firmas del mismo mensaje llevan sales distintas.
    let r = resumen(Hash::Sha256, b"x");
    let firma = || firmar(&k, Hash::Sha256, &r, RsaSignPad::Pss { salt: 32 }).unwrap();
    assert_ne!(firma(), firma());
}

type Estropeo = (&'static str, fn(&mut RsaPrivate));

/// Un parametro CRT o el exponente estropeados (la importacion se salta): la comprobacion con la publica lo para y la
/// firma mala no sale.
#[test]
fn una_firma_mala_no_sale() {
    let h = resumen(Hash::Sha256, b"x");
    let comprobacion = Err(Error::Operation("The RSA private key operation failed its check"));
    let estropear: [Estropeo; 4] = [
        ("dp", |k| *k.dp.last_mut().unwrap() ^= 2),
        ("dq", |k| *k.dq.last_mut().unwrap() ^= 2),
        ("qi", |k| *k.qi.last_mut().unwrap() ^= 1),
        ("e", |k| k.e = vec![1, 0, 3]),
    ];
    for (nombre, f) in estropear {
        let mut k = clave(&CLAVE);
        f(&mut k);
        assert_eq!(firmar(&k, Hash::Sha256, &h, RsaSignPad::Pkcs1), comprobacion, "{nombre}");
        assert_eq!(firmar(&k, Hash::Sha256, &h, RsaSignPad::Pss { salt: 32 }), comprobacion, "{nombre}");
    }
    let mut k = clave(&CLAVE);
    *k.dp.last_mut().unwrap() ^= 2;
    assert!(descifrar_oaep(&k, Hash::Sha256, b"L", &hex(OAEP_HOLA)).is_err());
}

/// La bandera de [`stoppable`](crate::stoppable) llega hasta la generacion.
#[test]
fn generar_se_para_con_la_bandera() {
    let parar = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let r = crate::stoppable(parar, || generar(2048));
    assert_eq!(r.map(|_| ()), Err(Error::Operation(crate::STOPPED)));
}

#[test]
fn sin_azar_no_hay_operacion() {
    let k = lista(&CLAVE);
    let c = vec![7; 128];
    assert_eq!(k.operar(&c, &mut sin_azar).map(|_| ()), Err(Error::Operation("sin azar")));
    // Un azar que no sirve (todo ceros: `r` no es invertible; todo unos: `r >= n`) acaba en error, no en otro valor.
    for byte in [0, 0xff] {
        let mut fijo = |b: &mut [u8]| {
            b.fill(byte);
            Ok(())
        };
        assert!(k.operar(&c, &mut fijo).is_err(), "{byte:#x}");
    }
    let h = Hash::Sha256;
    assert!(codificar_pss(h, 32, &[0; 32], 1024, &mut sin_azar).is_err());
    assert!(codificar_oaep(h, b"", b"x", 128, &mut sin_azar).is_err());
    assert!(primos::generar(1024, &mut sin_azar, &|| false).is_err());
}

/// Lo que entra en el CRT es `c r^e` con el `r` del azar, y el descegado es `r^-1`: comprobado con la aritmetica de los
/// datos publicos.
#[test]
fn el_cegado_multiplica_por_r_elevado_a_e() {
    let k = lista(&CLAVE);
    let n = Modulo::nuevo(k.n.m().to_vec()).unwrap();
    let c = Num::de_bytes(16, &[9; 128]).unwrap();
    let mut anteriores = Vec::new();
    for vuelta in 0..4 {
        let mut sacados = Vec::new();
        let mut azar = semilla(&format!("cegado {vuelta}"));
        let (cegado, descegar) = k
            .cegar(&c, &mut |b| {
                azar(b)?;
                b[0] &= 0x7f;
                sacados.push(b.to_vec());
                Ok(())
            })
            .unwrap();
        // Con el bit alto quitado todo vale a la primera: `r` y la mascara `s`.
        assert_eq!(sacados.len(), 2);
        let dado = sacados.swap_remove(0);
        let r = Num::de_bytes(16, &dado).unwrap().to_vec();
        let re = n.potencia_exp_publico(&n.entrar(&r), &k.e);
        assert_eq!(cegado.to_vec(), n.mul(&c.to_vec(), &re));
        assert_ne!(cegado.to_vec(), c.to_vec());
        // `descegar` es `r^-1 R`: por `r`, uno.
        let mut uno = vec![0; 16];
        uno[0] = 1;
        assert_eq!(n.mul(&descegar.to_vec(), &r), uno);
        assert!(!anteriores.contains(&dado));
        anteriores.push(dado);
    }
}

#[test]
fn la_entrada_de_la_operacion_privada_mide_y_vale_lo_que_debe() {
    let k = lista(&CLAVE);
    let mut azar = semilla("entradas");
    let n = clave(&CLAVE).n.clone();
    assert!(k.operar(&n, &mut azar).is_err(), "c = n");
    assert!(k.operar(&[0xff; 128], &mut azar).is_err(), "c > n");
    assert!(k.operar(&[0; 127], &mut azar).is_err() && k.operar(&[0; 129], &mut azar).is_err() && k.operar(&[], &mut azar).is_err());
    // Cero, uno y `n - 1` son puntos fijos.
    let mut uno = vec![0; 128];
    uno[127] = 1;
    let mut menos = n.clone();
    menos[127] -= 1;
    for c in [vec![0; 128], uno, menos] {
        assert_eq!(k.operar(&c, &mut azar).unwrap().0, c);
    }
}

#[test]
fn oaep_del_modelo() {
    let k = clave(&CLAVE);
    let lleno: Vec<u8> = (0..62).collect();
    for (c, claro) in [(OAEP_HOLA, &b"hola"[..]), (OAEP_VACIO, b""), (OAEP_LLENO, &lleno), (OAEP_UNOS, &[1, 1, 0, 1])] {
        assert_eq!(descifrar_oaep(&k, Hash::Sha256, b"L", &hex(c)).unwrap(), claro);
    }
    // Con la semilla del modelo, la codificacion es la suya.
    let mut fija = |b: &mut [u8]| {
        b.iter_mut().zip(101u8..).for_each(|(x, i)| *x = i);
        Ok(())
    };
    let em = codificar_oaep(Hash::Sha256, b"L", b"hola", 128, &mut fija).unwrap();
    assert_eq!(lista(&CLAVE).operar(&hex(OAEP_HOLA), &mut semilla("oaep")).unwrap().0, em.0);
}

/// Cada causa de fallo, el mismo error.
#[test]
fn oaep_no_dice_que_fallo() {
    let k = clave(&CLAVE);
    let igual = Err(op_err(()));
    let descifrar = |c: &[u8], etiqueta: &[u8]| -> Result<Vec<u8>, Error> { descifrar_oaep(&k, Hash::Sha256, etiqueta, c) };
    for (causa, c) in OAEP_MALOS {
        assert_eq!(descifrar(&hex(c), b"L"), igual, "{causa}");
    }
    let bueno = hex(OAEP_HOLA);
    assert!(descifrar(&bueno, b"L").is_ok());
    assert_eq!(descifrar(&bueno, b"M"), igual, "otra etiqueta");
    assert_eq!(descifrar(&bueno, b""), igual, "sin etiqueta");
    assert_eq!(descifrar(&bueno[1..], b"L"), igual, "corto");
    assert_eq!(descifrar(&[&[0], &bueno[..]].concat(), b"L"), igual, "largo");
    assert_eq!(descifrar(&k.n, b"L"), igual, "c = n");
    let mut azar = Semilla::con_semilla("oaep malos");
    for _ in 0..40 {
        let mut c = bueno.clone();
        let i = azar.hasta(1024);
        c[i / 8] ^= 1 << (i % 8);
        assert_eq!(descifrar(&c, b"L"), igual, "bit {i}");
    }
    assert_eq!(descifrar_oaep(&k, Hash::Sha1, b"L", &bueno), igual, "otro resumen");
    assert_eq!(descifrar_oaep(&k, Hash::Sha512, b"L", &bueno), igual, "no cabe el resumen");
}

#[test]
fn oaep_ida_y_vuelta_y_longitudes() {
    let k = generar(2048).unwrap();
    let p = publica(&k);
    for h in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        let maximo = 256 - 2 * h.len() - 2;
        for largo in [0, 1, maximo - 1, maximo] {
            let claro = vec![0x01; largo];
            let c = cifrar_oaep(&p, h, b"etiqueta", &claro).unwrap();
            assert_eq!(c.len(), 256);
            assert_eq!(descifrar_oaep(&k, h, b"etiqueta", &c).unwrap(), claro, "{h:?} {largo}");
        }
        assert!(cifrar_oaep(&p, h, b"", &vec![0; maximo + 1]).is_err(), "{h:?}");
    }
    assert_ne!(cifrar_oaep(&p, Hash::Sha256, b"", b"x").unwrap(), cifrar_oaep(&p, Hash::Sha256, b"", b"x").unwrap());
    let corta = publica(&clave(&CLAVE));
    assert!(cifrar_oaep(&corta, Hash::Sha512, b"", b"").is_err(), "modulo corto para el resumen");
}

/// El numero `a + b`, big-endian de `largo` bytes.
fn suma(a: &[u8], b: &[u8], largo: usize) -> Vec<u8> {
    let n = largo.div_ceil(8) + 1;
    let (mut x, y) = (Num::de_bytes(n, a).unwrap(), Num::de_bytes(n, b).unwrap());
    sumar_si(&mut x, &y, 1);
    a_bytes(&x, largo).0.clone()
}

/// Lo que se rechaza al importar, y con que error: el mismo que con CNG.
#[test]
fn importar_privadas_incoherentes() {
    let invalida = Some(Error::Data("Invalid RSA key"));
    let incoherente = Some(Error::Data("The RSA private key is inconsistent"));
    let error = |c: &[&str; 8], f: &dyn Fn(&mut RsaPrivate)| -> Option<Error> {
        let mut k = clave(c);
        f(&mut k);
        match valida(&k) {
            false => invalida.clone(),
            true => comprobada(&k).err(),
        }
    };
    let e = |f: &dyn Fn(&mut RsaPrivate)| error(&IMPAR_1025, f);
    assert_eq!(e(&|_| {}), None);
    let largo = clave(&IMPAR_1025).p.len();
    let menos_uno = |v: &[u8]| {
        let mut v = v.to_vec();
        *v.last_mut().unwrap() &= !1;
        v
    };
    let impares: [fn(&mut RsaPrivate); 3] = [|k| *k.dp.last_mut().unwrap() ^= 2, |k| *k.dq.last_mut().unwrap() ^= 2, |k| *k.qi.last_mut().unwrap() ^= 1];
    for f in impares {
        assert_eq!(e(&f), incoherente);
    }
    // Congruentes pero sin reducir: tampoco.
    assert_eq!(e(&|k| k.dp = suma(&k.dp, &menos_uno(&k.p), largo)), incoherente);
    assert_eq!(e(&|k| k.qi = suma(&k.qi, &k.p, largo)), incoherente);
    assert_eq!(e(&|k| k.qi = vec![0]), incoherente);
    // `p` y `q` cambiados sin cambiar `qi`.
    assert_eq!(
        e(&|k| {
            std::mem::swap(&mut k.p, &mut k.q);
            std::mem::swap(&mut k.dp, &mut k.dq);
        }),
        invalida,
        "qi ya no cabe o no es su inverso"
    );
    // Ceros delante no cambian el numero.
    assert_eq!(e(&|k| k.dp = [&[0, 0], &k.dp[..]].concat()), None);
    assert_eq!(e(&|k| k.p = [&[0], &k.p[..]].concat()), None);
    // Formas.
    let formas: [fn(&mut RsaPrivate); 11] = [
        |k: &mut RsaPrivate| *k.n.last_mut().unwrap() ^= 2,
        |k| *k.p.last_mut().unwrap() ^= 2,
        |k| *k.p.last_mut().unwrap() ^= 1,
        |k| {
            k.p = vec![1];
            k.q = k.n.clone();
        },
        |k| {
            k.p.clear();
            k.q.clear();
        },
        |k| k.p = vec![0],
        |k| k.e = vec![1],
        |k| k.dp = [&[1], &k.dp[..]].concat(),
        |k| k.dq = [&[1], &k.dq[..], &[0; 8]].concat(),
        |k| k.qi = [&[1], &k.qi[..]].concat(),
        |k| k.d = [&[1], &k.n[..]].concat(),
    ];
    for (i, f) in formas.iter().enumerate() {
        assert_eq!(e(f), invalida, "forma {i}");
    }
}

/// Campos hostiles de cualquier longitud: se rechazan sin panico.
#[test]
fn privadas_hostiles_sin_panico() {
    let mut azar = Semilla::con_semilla("privadas hostiles");
    let h = resumen(Hash::Sha256, b"x");
    for i in 0..300 {
        let mut k = clave(&CLAVE);
        let largo = [0, 1, 8, 63, 64, 65, 127, 128, 129, 3000][azar.hasta(10)];
        let v = azar.bytes(largo);
        match i % 8 {
            0 => k.n = v,
            1 => k.e = v,
            2 => k.d = v,
            3 => k.p = v,
            4 => k.q = v,
            5 => k.dp = v,
            6 => k.dq = v,
            _ => k.qi = v,
        }
        let _ = (valida(&k), comprobada(&k));
        let _ = firmar(&k, Hash::Sha256, &h, RsaSignPad::Pkcs1);
        let _ = descifrar_oaep(&k, Hash::Sha256, b"", &azar.bytes(largo));
    }
    // Un modulo de 16385 bits.
    let mut k = clave(&CLAVE);
    k.n = [&[1], &[0xff; 2048][..]].concat();
    assert!(!valida(&k));
}

/// Revision mecanica de lo que maneja secretos: sin ramas, cortocircuitos ni salidas tempranas.
#[test]
fn rsa_privado_sin_ramas() {
    let files = [
        (
            include_str!("../num/secreto.rs"),
            &[
                "pub(crate) fn menor_bit(",
                "pub(crate) fn cero_bit(",
                "pub(crate) fn igual_bit(",
                "pub(crate) fn restar_si(",
                "pub(crate) fn sumar_si(",
                "fn intercambiar(",
                "pub(crate) fn mitad_si(",
                "fn doblar_si(",
                "pub(crate) fn producto(",
                "pub(crate) fn dividir(",
                "pub(crate) fn mcd(",
                "pub(crate) fn inverso_impar(",
                "fn paso_pequeno(",
                "pub(crate) fn resto_pequeno(",
                "pub(crate) fn dividir_pequeno(",
                "pub(crate) fn mul(&self",
                "pub(crate) fn entrar(",
                "pub(crate) fn salir(",
                "pub(crate) fn sumar(&self",
                "pub(crate) fn restar(&self",
                "pub(crate) fn reducir(",
                "pub(crate) fn potencia(&self",
            ][..],
        ),
        (include_str!("../rsa_privado.rs"), &["fn rama(", "fn crt(&self", "fn mgf1_xor(", "fn descodificar_oaep("][..]),
        (include_str!("primos.rs"), &["fn inverso_de_e(", "fn alejados("][..]),
    ];
    for (src, sigs) in files {
        for sig in sigs {
            let code: String = body(src, sig).lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
            for bad in [" if ", "match ", "&&", "||", " while ", "?", ".find(", "return", "break", "continue"] {
                assert!(!code.contains(bad), "{sig} contiene {bad:?}");
            }
        }
    }
}

/// Lo que no cambia ningun resultado si se quita: la ventana lee la tabla entera, la operacion privada pasa por el
/// cegado y entrega solo lo comprobado.
#[test]
fn ventana_cegado_y_comprobacion_estan() {
    let potencia = body(include_str!("../num/secreto.rs"), "pub(crate) fn potencia(&self");
    for linea in ["for (j, entrada) in (0u64..).zip(tabla.chunks_exact(n)) {", "elegir(&mut sumando, entrada, es);", "self.mul(&mut t, &r, &sumando);"] {
        assert!(potencia.contains(linea), "la ventana ya no hace `{linea}`");
    }
    assert!(!potencia.contains("digito as ") && !potencia.contains("[digito"), "la tabla no se indexa con el digito");
    let operar = body(include_str!("../rsa_privado.rs"), "fn operar(&self");
    for linea in
        ["let (cegado, descegar) = self.cegar(&c, azar)?;", "self.n.mul(&mut s, &self.crt(&cegado), &descegar);", "if black_box(igual_bit(&vuelta, &c)) != 1 {"]
    {
        assert!(operar.contains(linea), "la operacion privada ya no hace `{linea}`");
    }
    assert_eq!(operar.matches("self.crt(").count(), 1);
    // El inverso de tiempo variable solo ve `r s`: sin la mascara veria `r`.
    let producto = include_str!("../rsa_privado.rs");
    let cegar = body(producto, "fn cegar(&self");
    for linea in ["let s = self.n.entrar(&s);", "self.n.mul(&mut rs, &r, &s);", "inverso_impar_de_enmascarado(&rs, self.n.m())"] {
        assert!(cegar.contains(linea), "el cegado ya no hace `{linea}`");
    }
    assert_eq!(producto.matches("inverso_impar_de_enmascarado(").count(), 1);
}

fn privada_de(pkcs8: Vec<u8>) -> Option<RsaPrivate> {
    let (_, _, cuerpo) = crate::pkix::parse_pkcs8(&pkcs8).ok()?;
    let seq = crate::der::single(cuerpo, crate::der::SEQUENCE)?;
    let mut r = crate::der::Reader::new(seq);
    r.small()?;
    let mut v = || r.uint().map(<[u8]>::to_vec);
    let k = RsaPrivate { n: v()?, e: v()?, d: v()?, p: v()?, q: v()?, dp: v()?, dq: v()?, qi: v()? };
    comprobada(&k).ok()
}

fn resumen_de(nombre: &str) -> Option<Hash> {
    [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512].into_iter().find(|h| h.name() == nombre)
}

/// Firmas PKCS #1 v1.5 (exactas) y OAEP de Wycheproof, tambien de 3072 y 4096 bits.
#[test]
fn wycheproof_rsa_privado() {
    let Ok(root) = std::env::var("SILLAR_WYCHEPROOF_DIR") else {
        omitida("sin SILLAR_WYCHEPROOF_DIR");
        return;
    };
    let dir = Path::new(&root).join("testvectors_v1");
    let mut firmas = Tally::default();
    let ficheros: Vec<String> = [1024, 1536, 2048, 3072, 4096].iter().map(|b| format!("rsa_pkcs1_{b}_sig_gen_test.json")).collect();
    run_family(&dir, &ficheros.iter().map(String::as_str).collect::<Vec<_>>(), &mut firmas, &mut |g, t| {
        let h = resumen_de(g.s("sha"))?;
        let k = privada_de(g.hex("privateKeyPkcs8")).expect("la clave del vector se importa");
        let f = firmar(&k, h, &resumen(h, &t.hex("msg")), RsaSignPad::Pkcs1);
        Some(f.ok() == Some(t.hex("sig")))
    });
    let mut oaep = Tally::default();
    let mut ficheros = vec!["rsa_oaep_misc_test.json".to_string()];
    for (bits, hashes) in [(2048, &["1", "256", "384", "512"][..]), (3072, &["256", "512"]), (4096, &["256", "512"])] {
        ficheros.extend(hashes.iter().map(|h| format!("rsa_oaep_{bits}_sha{h}_mgf1sha{h}_test.json")));
    }
    let mut claves: std::collections::HashMap<String, Option<RsaPrivate>> = Default::default();
    run_family(&dir, &ficheros.iter().map(String::as_str).collect::<Vec<_>>(), &mut oaep, &mut |g: &J, t: &J| {
        // WebCrypto usa la misma funcion para la etiqueta y para MGF1.
        let h = resumen_de(g.s("sha")).filter(|_| g.s("mgfSha") == g.s("sha"))?;
        let k = claves.entry(g.s("privateKeyPkcs8").to_string()).or_insert_with(|| privada_de(g.hex("privateKeyPkcs8")));
        let k = k.as_ref().expect("la clave del vector se importa");
        Some(descifrar_oaep(k, h, &t.hex("label"), &t.hex("ct")).ok() == Some(t.hex("msg")))
    });
    // Todos los casos con SHA-1 o SHA-2 (y, en OAEP, la misma funcion en MGF1).
    for (nombre, t, casos) in [("firmas pkcs1", &firmas, 134), ("oaep", &oaep, 366)] {
        eprintln!("propio {nombre}: {} conformes, {} no", t.pass, t.fail.len());
        assert!(t.fail.is_empty(), "{nombre}: {:?}", &t.fail[..t.fail.len().min(10)]);
        assert_eq!(t.pass, casos, "{nombre}");
    }
}
