//! Primos y claves generadas. Con `SILLAR_WYCHEPROOF_DIR`, Miller-Rabin contra `primality_test.json`.

use std::path::Path;

use super::*;
use crate::azar_tests::Azar as Semilla;
use crate::num::secreto::sumar_si;

use crate::vectores::{Tally, omitida, run_family};

fn semilla(etiqueta: &str) -> impl FnMut(&mut [u8]) -> Result<(), Error> {
    let mut a = Semilla::con_semilla(etiqueta);
    move |b| {
        a.llenar(b);
        Ok(())
    }
}

fn es_primo_lento(n: u64) -> bool {
    n >= 2 && (2..n).take_while(|d| d * d <= n).all(|d| !n.is_multiple_of(d))
}

fn mr(w: &[u64], azar: &mut Azar) -> bool {
    probable_primo(w, num::bits_publico(w), 40, azar).unwrap()
}

#[test]
fn miller_rabin_contra_la_division() {
    let mut azar = semilla("mr");
    for n in (5..3000u64).step_by(2) {
        assert_eq!(mr(&[n], &mut azar), es_primo_lento(n), "{n}");
    }
    // Carmichael, pseudoprimos fuertes a las primeras bases y primos de una palabra.
    for n in [561u64, 41041, 825265, 3215031751, 3825123056546413051] {
        assert!(!mr(&[n], &mut azar), "{n}");
    }
    for n in [4294967291u64, 2305843009213693951, 18446744073709551557] {
        assert!(mr(&[n], &mut azar), "{n}");
    }
}

/// Primos de Mersenne conocidos y compuestos vecinos, y primos con muchos doses en `w - 1`.
#[test]
fn miller_rabin_de_varias_palabras() {
    let mut azar = semilla("mersenne");
    let unos = |bits: usize| {
        let mut v = vec![u64::MAX; bits.div_ceil(64)];
        v[bits.div_ceil(64) - 1] >>= 64 * bits.div_ceil(64) - bits;
        v
    };
    for bits in [89, 107, 127, 521, 607] {
        assert!(mr(&unos(bits), &mut azar), "2^{bits} - 1");
    }
    for bits in [67, 257, 523, 601] {
        assert!(!mr(&unos(bits), &mut azar), "2^{bits} - 1");
    }
    // 2^64 + 13 y 3 2^66 + 1 son primos (este, con mas doses que los cuadrados de siempre), y 3 2^189 + 1 tambien.
    assert!(mr(&[13, 1], &mut azar));
    assert!(mr(&[1, 12], &mut azar), "3 2^66 + 1");
    assert!(mr(&[1, 0, 3 << 61], &mut azar), "3 2^189 + 1");
}

#[test]
fn wycheproof_primalidad() {
    let Ok(root) = std::env::var("SILLAR_WYCHEPROOF_DIR") else {
        omitida("sin SILLAR_WYCHEPROOF_DIR");
        return;
    };
    let mut azar = semilla("primalidad");
    let mut t = Tally::default();
    run_family(&Path::new(&root).join("testvectors_v1"), &["primality_test.json"], &mut t, &mut |_, caso| {
        let b = caso.hex("value");
        // Negativos, pares y menores que 5 no llegan a Miller-Rabin: la generacion solo le da impares grandes.
        let negativo = b.first().is_some_and(|&x| x >= 0x80);
        let w = Num::de_bytes(b.len().div_ceil(8).max(1), &b)?;
        if negativo || w[0] & 1 == 0 || num::bits_publico(&w) < 3 {
            return None;
        }
        Some(mr(&w, &mut azar))
    });
    eprintln!("propio primalidad: {} conformes, {} no", t.pass, t.fail.len());
    assert!(t.fail.is_empty(), "{:?}", &t.fail[..t.fail.len().min(10)]);
    assert!(t.pass >= 290, "{}", t.pass);
}

/// Lo que FIPS 186-5 pide de una clave: tamanos, `p` y `q` separados y por encima de raiz de 2, `d` grande e inverso de
/// `e` modulo `mcm(p - 1, q - 1)`, y los parametros CRT.
#[test]
fn claves_generadas() {
    for bits in [512u32, 576, 1024, 1088] {
        let k = generar(bits, &mut semilla(&format!("generar {bits}"))).unwrap();
        let (n_b, mitad) = (bits as usize / 8, bits as usize / 2);
        assert_eq!(k.e, [1, 0, 1]);
        assert_eq!((k.n.len(), k.d.len()), (n_b, n_b), "{bits}");
        for v in [&k.p, &k.q, &k.dp, &k.dq, &k.qi] {
            assert_eq!(v.len(), n_b / 2, "{bits}");
        }
        assert!(k.n[0] & 0x80 != 0, "{bits}: el modulo mide lo pedido");
        let palabras = mitad.div_ceil(64);
        let (p, q) = (Num::de_bytes(palabras, &k.p).unwrap(), Num::de_bytes(palabras, &k.q).unwrap());
        for f in [&p, &q] {
            assert_eq!(num::bits_publico(f), mitad);
            assert_eq!(bits_desde(&producto(f, f), 2 * mitad - 1), 1, "por debajo de raiz de 2");
            assert_ne!(resto_pequeno(f, E), 1);
        }
        assert!(alejados(&p, &q, mitad - 99));
        assert_eq!(&*producto(&p, &q), &*Num::de_bytes(2 * palabras, &k.n).unwrap());
        let (mut p1, mut q1) = (Num::de(palabras, &p), Num::de(palabras, &q));
        p1[0] -= 1;
        q1[0] -= 1;
        let (cociente, _) = dividir(&p1, &mcd(&p1, &q1));
        let lambda = producto(&cociente, &q1);
        let d = Num::de_bytes(lambda.len(), &k.d).unwrap();
        assert_eq!(bits_desde(&d, mitad), 1);
        assert_eq!(menor_bit(&d, &lambda), 1, "d < mcm");
        let (_, resto) = dividir(&producto(&d, &[E]), &lambda);
        assert_eq!(&*resto, &*Num::de(lambda.len(), &[1]), "e d = 1");
    }
    let mut a = semilla("dos");
    assert_ne!(generar(512, &mut a).unwrap().n, generar(512, &mut a).unwrap().n);
}

#[test]
fn tamanos_y_azar_malo_al_generar() {
    for bits in [0, 448, 511, 513, 8256, u32::MAX] {
        assert!(generar(bits, &mut semilla("tamanos")).is_err(), "{bits}");
    }
    for byte in [0, 0xff] {
        let mut fijo = |b: &mut [u8]| {
            b.fill(byte);
            Ok(())
        };
        assert!(generar(512, &mut fijo).is_err(), "{byte:#x}");
    }
    // Si el azar falla a media generacion, no sale ninguna clave.
    for cuantas in [1, 3, 40] {
        let (mut quedan, mut bueno) = (cuantas, semilla("a medias"));
        let mut a_medias = |b: &mut [u8]| {
            if quedan == 0 {
                return Err(Error::Operation("sin azar"));
            }
            quedan -= 1;
            bueno(b)
        };
        assert_eq!(generar(1024, &mut a_medias).map(|_| ()), Err(Error::Operation("sin azar")), "{cuantas}");
    }
}

#[test]
fn inverso_de_e_con_modulos_pares() {
    let mut azar = Semilla::con_semilla("inverso de e");
    for palabras in [1, 2, 8, 17] {
        for _ in 0..50 {
            let mut m = Num::cero(palabras);
            m.iter_mut().for_each(|w| *w = azar.u64());
            m[0] &= !1;
            if resto_pequeno(&m, E) == 0 {
                continue;
            }
            let d = inverso_de_e(&m);
            let mut ed = producto(&d, &[E]);
            let (_, resto) = dividir(&ed, &m);
            assert_eq!(&*resto, &*Num::de(palabras, &[1]), "{:x?}", &*m);
            // Y es menor que `m`.
            assert_eq!(menor_bit(&d, &m), 1);
            sumar_si(&mut ed, &[0], 1);
        }
    }
}
