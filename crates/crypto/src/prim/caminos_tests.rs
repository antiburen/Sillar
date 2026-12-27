//! Los dos caminos de [`super::camino`]: que el que se pide es el que se sigue, que los vectores de las normas salen por
//! los dos y que dan lo mismo en muchas longitudes, en las fronteras de bloque y con los datos sin alinear.
//!
//! En una CPU sin alguna de las instrucciones, esa parte sigue el camino portatil las dos veces.

use super::camino::{Camino, con_camino, en_cada_camino};
use super::hkdf::Hmac;
use super::pbkdf2::derivar;
use super::{Aes, AesGcm, Sha1, Sha256, tests, viejos_tests};
use crate::{Alg, Format, Hash, KeyData, Normalized, Usage, Usages, Value};

/// Lo que da cada camino, que tiene que ser lo mismo.
fn igual_por_los_dos<R: PartialEq + std::fmt::Debug>(que: &str, f: impl Fn() -> R) -> R {
    let portatil = con_camino(Camino::Portatil, &f);
    let cpu = con_camino(Camino::Cpu, &f);
    assert!(portatil == cpu, "{que}: {portatil:02x?} por el portatil y {cpu:02x?} con instrucciones");
    cpu
}

fn datos(semilla: u64, len: usize) -> Vec<u8> {
    let mut x = semilla.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u8
        })
        .collect()
}

/// Lo que tiene que seguir una primitiva que use esas instrucciones.
fn esperado(hay: bool) -> Camino {
    if hay { Camino::Cpu } else { Camino::Portatil }
}

#[test]
fn cada_primitiva_sigue_el_camino_pedido() {
    #[cfg(target_arch = "x86_64")]
    let (aes, clmul, sha) = {
        use sillar_arch::simd::{AesNi, Pclmulqdq, ShaNi};
        (esperado(AesNi::detect().is_some()), esperado(Pclmulqdq::detect().is_some()), esperado(ShaNi::detect().is_some()))
    };
    #[cfg(not(target_arch = "x86_64"))]
    let (aes, clmul, sha) = (Camino::Portatil, Camino::Portatil, Camino::Portatil);
    let sigue = || {
        let k = Aes::new(&[1; 16]).unwrap();
        let g = AesGcm::new(&[1; 16]).unwrap();
        (k.camino(), g.caminos(), Sha1::new().camino(), Sha256::new().camino())
    };
    let p = Camino::Portatil;
    assert_eq!(con_camino(p, sigue), (p, (p, p), p, p));
    assert_eq!(con_camino(Camino::Cpu, sigue), (aes, (aes, clmul), sha, sha));
    let mut vistos = Vec::new();
    en_cada_camino(|c| vistos.push((c, sigue())));
    assert_eq!(vistos, [(p, con_camino(p, sigue)), (Camino::Cpu, con_camino(Camino::Cpu, sigue))]);
    // Al salir de un `con_camino` vuelve el de fuera.
    con_camino(p, || {
        con_camino(Camino::Cpu, || ());
        assert_eq!(sigue(), (p, (p, p), p, p));
    });
}

/// Todas las pruebas de vectores de las primitivas con dos caminos, por cada uno.
#[test]
fn vectores_de_las_normas_por_los_dos_caminos() {
    en_cada_camino(|_| {
        super::aes::tests::fips197_apendice_c();
        super::aes::tests::sp800_38a();
        super::aes::tests::longitudes();
        tests::sha2_fips_180();
        tests::hmac_rfc_4231();
        tests::hkdf_rfc_5869();
        tests::programa_de_claves_rfc_8448();
        tests::expand_label_limites();
        tests::aes_gcm_vectores_de_la_norma();
        tests::aes_gcm_etiqueta_entera_y_prefijos();
        tests::aead_comun();
        viejos_tests::hmac_sha1_rfc_2202();
        viejos_tests::pbkdf2_rfc_6070();
        viejos_tests::pbkdf2_para_y_borra();
        viejos_tests::por_trozos_da_lo_mismo();
        crate::fachada::tests::la_puerta_da_los_vectores_de_las_normas();
        crate::fachada::tests::la_puerta_cifra_y_autentica_con_gcm();
    });
}

#[test]
fn aes_en_bloques_sueltos_y_en_grupos() {
    for klen in [16, 24, 32] {
        let clave = datos(klen as u64, klen);
        for bloques in 0..=35 {
            for desde in [0, 1, 7, 15] {
                let buf = datos((bloques * 16 + desde) as u64, desde + 16 * bloques);
                let cifrado = igual_por_los_dos("cifrar", || {
                    let mut b = buf.clone();
                    assert!(Aes::new(&clave).unwrap().encrypt_blocks(&mut b[desde..]));
                    b
                });
                assert_eq!(cifrado[..desde], buf[..desde]);
                let claro = igual_por_los_dos("descifrar", || {
                    let mut b = cifrado.clone();
                    assert!(Aes::new(&clave).unwrap().decrypt_blocks(&mut b[desde..]));
                    b
                });
                assert_eq!(claro, buf, "{klen} {bloques} {desde}");
                // Descifrar algo que no ha cifrado nadie.
                igual_por_los_dos("descifrar al azar", || {
                    let mut b = buf.clone();
                    assert!(Aes::new(&clave).unwrap().decrypt_blocks(&mut b[desde..]));
                    b
                });
            }
        }
    }
}

/// Cifra, descifra y comprueba que una etiqueta, un texto o unos datos asociados alterados se rechazan sin tocar nada.
fn gcm(clave: &[u8], iv: &[u8], asociado: &[u8], buf: &[u8], desde: usize) {
    let que = format!("GCM de {} bytes desde {desde}, iv {}, asociado {}", buf.len() - desde, iv.len(), asociado.len());
    let (cifrado, etiqueta) = igual_por_los_dos(&que, || {
        let k = AesGcm::with_any_key(clave).unwrap();
        let mut b = buf.to_vec();
        let t = k.seal_iv(iv, asociado, &mut b[desde..]).unwrap();
        (b, t)
    });
    en_cada_camino(|c| {
        let k = AesGcm::with_any_key(clave).unwrap();
        let abrir = |iv: &[u8], asociado: &[u8], texto: &[u8], etiqueta: &[u8]| {
            let mut b = texto.to_vec();
            let vale = k.open_iv(iv, asociado, &mut b[desde..], etiqueta).unwrap();
            (vale, b)
        };
        assert_eq!(abrir(iv, asociado, &cifrado, &etiqueta), (true, buf.to_vec()), "{que} {c:?}");
        let mut mala = etiqueta;
        mala[buf.len() % 16] ^= 0x80;
        assert_eq!(abrir(iv, asociado, &cifrado, &mala), (false, cifrado.clone()), "{que} {c:?}: etiqueta");
        if cifrado.len() > desde {
            for i in [desde, desde + (cifrado.len() - desde) / 2, cifrado.len() - 1] {
                let mut otro = cifrado.clone();
                otro[i] ^= 1;
                assert_eq!(abrir(iv, asociado, &otro, &etiqueta), (false, otro.clone()), "{que} {c:?}: texto {i}");
            }
            // Un byte menos es otra longitud, aunque el resto coincida.
            let corto = &cifrado[..cifrado.len() - 1];
            assert_eq!(abrir(iv, asociado, corto, &etiqueta), (false, corto.to_vec()), "{que} {c:?}: recortado");
        }
        let mut mas = asociado.to_vec();
        mas.push(0);
        assert!(!abrir(iv, &mas, &cifrado, &etiqueta).0, "{que} {c:?}: asociado mas largo");
    });
}

#[test]
fn gcm_en_todas_las_longitudes() {
    for len in 0..=400 {
        let klen = [16, 24, 32][len % 3];
        let desde = len % 16;
        gcm(&datos(1, klen), &datos(len as u64, 12), &datos(len as u64 + 1, len % 41), &datos(len as u64 + 2, desde + len), desde);
    }
}

#[test]
fn gcm_en_las_fronteras_de_grupo_y_de_tanda() {
    // Grupos de 8 bloques (128 bytes), tandas de 1024 bloques del portatil y registros de TLS.
    for base in [128, 256, 1024, 16 * 1024, 32 * 1024] {
        for (i, len) in [base - 17, base - 16, base - 1, base, base + 1, base + 16, base + 17].into_iter().enumerate() {
            let desde = 1 + 2 * i;
            gcm(&datos(2, 16), &datos(len as u64, 12), &datos(3, 13), &datos(len as u64, desde + len), desde);
        }
    }
}

#[test]
fn gcm_con_datos_asociados_e_iv_de_cualquier_longitud() {
    for n in (1..=40).chain([63, 64, 127, 128, 129, 255, 256, 257, 1000]) {
        gcm(&datos(4, 32), &datos(n as u64, 12), &datos(n as u64, n), &datos(5, 3 + 50), 3);
        gcm(&datos(4, 16), &datos(n as u64, n), &datos(6, 20), &datos(7, 5 + 300), 5);
    }
}

/// Lo que da `encrypt` o `decrypt` de WebCrypto con una clave recien importada.
fn webcrypto(alg: Alg, clave: &[u8], miembros: &[(&'static str, Value)], datos: &[u8], cifrar: bool) -> Result<Vec<u8>, crate::Error> {
    let mut n = Normalized::new(alg);
    let usos = Usages::of(&[Usage::Encrypt, Usage::Decrypt]);
    let k = crate::import_key(Format::Raw, &KeyData::Bytes(clave.to_vec()), &n, false, usos).unwrap();
    n.members = miembros.to_vec();
    if cifrar { crate::encrypt(&n, &k, datos) } else { crate::decrypt(&n, &k, datos) }
}

#[test]
fn los_modos_de_webcrypto() {
    for klen in [16, 24, 32] {
        let clave = datos(8, klen);
        for len in (0..=200).chain([4095, 4096, 4097, 65535, 65536, 65537]) {
            let claro = datos(len as u64, len);
            let iv = [("iv", Value::Bytes(datos(9, 16)))];
            let cbc = igual_por_los_dos("CBC", || webcrypto(Alg::AesCbc, &clave, &iv, &claro, true).unwrap());
            let vuelta = igual_por_los_dos("descifrar CBC", || webcrypto(Alg::AesCbc, &clave, &iv, &cbc, false));
            assert_eq!(vuelta.unwrap(), claro, "CBC {klen} {len}");
            // Un bit cambiado en cualquier sitio: el mismo veredicto y el mismo texto.
            let mut otro = cbc.clone();
            otro[len % cbc.len()] ^= 1 << (len % 8);
            // El bit puede romper el relleno o no.
            let _ = igual_por_los_dos("CBC alterado", || webcrypto(Alg::AesCbc, &clave, &iv, &otro, false));
            // CTR con el contador a punto de dar la vuelta en 8, 32, 64 y 128 bits.
            for bits in [8, 32, 64, 128] {
                let ctr = [("counter", Value::Bytes(vec![0xff; 16])), ("length", Value::Num(bits))];
                let sale = igual_por_los_dos("CTR", || webcrypto(Alg::AesCtr, &clave, &ctr, &claro, true));
                // Con 8 bits solo hay 256 bloques distintos.
                assert_eq!(sale.is_ok(), bits > 8 || len <= 256 * 16, "CTR {bits} {len}");
            }
        }
        for bloques in 2..=20 {
            let secreto = datos(10, 8 * bloques);
            let envuelto = igual_por_los_dos("AES-KW", || aes_kw(&clave, &secreto, true).unwrap());
            assert_eq!(igual_por_los_dos("abrir AES-KW", || aes_kw(&clave, &envuelto, false)).unwrap(), secreto);
        }
    }
}

fn aes_kw(clave: &[u8], datos: &[u8], envolver: bool) -> Result<Vec<u8>, crate::Error> {
    let n = Normalized::new(Alg::AesKw);
    let usos = Usages::of(&[Usage::WrapKey, Usage::UnwrapKey]);
    let k = crate::import_key(Format::Raw, &KeyData::Bytes(clave.to_vec()), &n, false, usos)?;
    if envolver { crate::aes::wrap(&k, datos) } else { crate::aes::unwrap(&k, datos) }
}

#[test]
fn sha1_y_sha256_en_todas_las_longitudes_y_por_trozos() {
    for len in (0..=300).chain([511, 512, 513, 4096, 100_003]) {
        let desde = len % 16;
        let buf = datos(len as u64, desde + len);
        let d = &buf[desde..];
        let (uno, dos) = igual_por_los_dos("resumen", || (Sha1::digest(d), Sha256::digest(d)));
        for corte in [0, 1, 55, 63, 64, 65, 128, len / 2, len] {
            let corte = corte.min(len);
            let trozos = igual_por_los_dos("por trozos", || {
                let (mut a, mut b) = (Sha1::new(), Sha256::new());
                for t in [&d[..corte], &d[corte..]] {
                    a.update(t);
                    b.update(t);
                }
                (a.finish(), b.finish())
            });
            assert_eq!(trozos, (uno, dos), "{len} cortado en {corte}");
        }
    }
}

/// Sin las extensiones SHA, lo de arriba compara el portatil consigo mismo: que quede dicho.
#[test]
fn sha_con_las_instrucciones_de_verdad() {
    if con_camino(Camino::Cpu, || Sha256::new().camino()) == Camino::Portatil {
        crate::vectores::omitida("esta CPU no tiene las extensiones SHA; su camino no se ha ejecutado");
    }
}

#[test]
fn hmac_y_pbkdf2() {
    for h in [Hash::Sha1, Hash::Sha256] {
        for len in [0, 1, 55, 56, 63, 64, 65, 200] {
            igual_por_los_dos("HMAC", || {
                let mut m = Hmac::con(h, &datos(11, len));
                m.update(&datos(12, 200 - len));
                m.finish()
            });
        }
        igual_por_los_dos("PBKDF2", || {
            let mut out = [0; 45];
            assert_eq!(derivar(h, b"una frase", b"una sal", 1000, &mut out, &|| false), Some(true));
            out
        });
    }
}
