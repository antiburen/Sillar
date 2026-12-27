//! La aritmetica propia (tambien la que toca privadas) contra CNG (entradas de un generador con semilla) y contra Wycheproof. La semilla se imprime;
//! `SILLAR_SEMILLA=<numero>` la cambia. Las claves RSA las genera CNG (no salen de la semilla): un fallo imprime los
//! datos que hacen falta para repetirlo.

use sillar_sys::crypto::keys::{self as sys, Curve, RsaPrivate, RsaPublic, RsaSignPad};

use crate::curvas::{privado, punto_valido, verificar_ecdsa_publico};
use crate::num::{self, Modulo};
use crate::rsa_nucleo::Publica;
use crate::{Hash, prim};

#[path = "../tests/comun/vectores.rs"]
mod vectores;

/// SplitMix64.
pub(crate) struct Azar(u64);

impl Azar {
    pub(crate) fn con_semilla(etiqueta: &str) -> Azar {
        let base: u64 = std::env::var("SILLAR_SEMILLA").ok().and_then(|s| s.parse().ok()).unwrap_or(20261227);
        eprintln!("{etiqueta}: semilla {base}");
        Azar(etiqueta.bytes().fold(base, |a, b| a.wrapping_mul(0x100_0000_01b3) ^ u64::from(b)))
    }

    pub(crate) fn u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub(crate) fn llenar(&mut self, b: &mut [u8]) {
        for t in b.chunks_mut(8) {
            let v = self.u64().to_le_bytes();
            t.copy_from_slice(&v[..t.len()]);
        }
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut b = vec![0; n];
        self.llenar(&mut b);
        b
    }

    fn hasta(&mut self, n: usize) -> usize {
        (self.u64() % n as u64) as usize
    }

    /// Cambia un bit (nada si esta vacio).
    fn alterar(&mut self, b: &[u8]) -> Vec<u8> {
        let mut v = b.to_vec();
        if !v.is_empty() {
            let i = self.hasta(v.len() * 8);
            v[i / 8] ^= 1 << (i % 8);
        }
        v
    }
}

const CURVAS: [Curve; 3] = [Curve::P256, Curve::P384, Curve::P521];

/// Los dos verificadores ECDSA dicen lo mismo; devuelve lo que dicen.
fn ecdsa(c: Curve, x: &[u8], y: &[u8], resumen: &[u8], firma: &[u8]) -> bool {
    let cng = sys::ecdsa_verify(c, x, y, resumen, firma).unwrap_or(false);
    let propio = verificar_ecdsa_publico(c, x, y, resumen, firma);
    assert_eq!(propio, cng, "{c:?} x={x:02x?} y={y:02x?} resumen={resumen:02x?} firma={firma:02x?}");
    propio
}

#[test]
fn ecdsa_igual_que_cng() {
    let mut azar = Azar::con_semilla("ecdsa");
    for c in CURVAS {
        let s = c.size();
        let mut buenas = 0;
        for i in 0..24 {
            let mut d = azar.bytes(s);
            if c == Curve::P521 {
                d[0] &= 1;
            }
            let Ok(k) = sys::ec_public_from_private(c, &d) else { continue };
            // Resumenes de cualquier longitud, tambien mas largos que el orden.
            let largo = if i < 4 { [20, 32, 48, 64][i] } else { 1 + azar.hasta(128) };
            let resumen = azar.bytes(largo);
            let firma = sys::ecdsa_sign(c, &k, &resumen).unwrap();
            assert!(ecdsa(c, &k.x, &k.y, &resumen, &firma), "firma de CNG rechazada");
            buenas += 1;
            // Alteradas: los dos rechazan o los dos aceptan (un bit mas alla del orden no cuenta).
            for _ in 0..4 {
                ecdsa(c, &k.x, &k.y, &resumen, &azar.alterar(&firma));
                ecdsa(c, &k.x, &k.y, &azar.alterar(&resumen), &firma);
                ecdsa(c, &azar.alterar(&k.x), &k.y, &resumen, &firma);
                ecdsa(c, &k.x, &azar.alterar(&k.y), &resumen, &firma);
            }
            ecdsa(c, &k.x, &k.y, &resumen, &azar.bytes(2 * s));
            assert!(!ecdsa(c, &k.x, &k.y, &resumen, &firma[1..]));
            assert!(!ecdsa(c, &k.x, &k.y, &resumen, &[&firma[..], &[0]].concat()));
            assert!(!ecdsa(c, &k.x, &k.y, &resumen, &[]));
        }
        assert!(buenas >= 12, "{c:?}: {buenas}");
    }
}

/// El orden del grupo, big-endian (SP 800-186, 3.2.1), comprobando que es la frontera de las privadas que CNG admite.
fn orden(c: Curve) -> Vec<u8> {
    let n = vectores::hex(match c {
        Curve::P256 => "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
        Curve::P384 => "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
        Curve::P521 => "01fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e91386409",
    });
    let mut antes = n.clone();
    antes[c.size() - 1] -= 1;
    assert!(sys::ec_public_from_private(c, &antes).is_ok() && sys::ec_public_from_private(c, &n).is_err(), "{c:?}");
    n
}

/// `(r, s)` en 0, 1, `n - 1`, `n` y todo unos; y la pareja maleable `(r, n - s)`, que ECDSA admite.
#[test]
fn ecdsa_firmas_en_los_bordes() {
    let mut azar = Azar::con_semilla("bordes");
    for c in CURVAS {
        let s = c.size();
        let mut uno = vec![0u8; s];
        uno[s - 1] = 1;
        let k = sys::ec_public_from_private(c, &uno).unwrap();
        let resumen = azar.bytes(32);
        let firma = sys::ecdsa_sign(c, &k, &resumen).unwrap();
        assert!(!ecdsa(c, &k.x, &k.y, &[], &firma), "{c:?}: resumen vacio");
        let n = orden(c);
        let mut n_menos_1 = n.clone();
        n_menos_1[s - 1] -= 1;
        let bordes = [vec![0u8; s], uno, n_menos_1, n.clone(), vec![0xff; s]];
        for a in &bordes {
            for (r, t) in [(a.as_slice(), &firma[s..]), (&firma[..s], a.as_slice()), (a.as_slice(), a.as_slice())] {
                ecdsa(c, &k.x, &k.y, &resumen, &[r, t].concat());
            }
        }
        let mut otra = vec![0u64; s.div_ceil(8)];
        let mut ss = otra.clone();
        num::de_bytes(&mut otra, &n);
        num::de_bytes(&mut ss, &firma[s..]);
        assert_eq!(num::restar(&mut otra, &ss), 0);
        let mut maleable = firma.clone();
        num::a_bytes(&otra, &mut maleable[s..]);
        assert!(ecdsa(c, &k.x, &k.y, &resumen, &maleable), "{c:?}");
    }
}

/// El primo del campo (SP 800-186, 3.2.1).
fn primo(c: Curve) -> Vec<u8> {
    match c {
        Curve::P256 => vectores::hex("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff"),
        Curve::P384 => vectores::hex("fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff0000000000000000ffffffff"),
        Curve::P521 => {
            let mut p = vec![0xff; 66];
            p[0] = 1;
            p
        }
    }
}

#[test]
fn puntos_validos_como_cng() {
    let mut azar = Azar::con_semilla("puntos");
    for c in CURVAS {
        let s = c.size();
        let igual = |x: &[u8], y: &[u8]| {
            let propio = punto_valido(c, x, y);
            assert_eq!(propio, sys::ec_public_valid(c, x, y), "{c:?} x={x:02x?} y={y:02x?}");
            propio
        };
        for _ in 0..24 {
            let mut d = azar.bytes(s);
            d[0] &= 1;
            d[s - 1] |= 1;
            let k = sys::ec_public_from_private(c, &d).unwrap();
            assert!(igual(&k.x, &k.y));
            // El opuesto, `(x, p - y)`, tambien esta.
            let mut palabras = vec![0u64; s.div_ceil(8)];
            let mut y = palabras.clone();
            num::de_bytes(&mut palabras, &primo(c));
            num::de_bytes(&mut y, &k.y);
            num::restar(&mut palabras, &y);
            let mut menos_y = vec![0u8; s];
            num::a_bytes(&palabras, &mut menos_y);
            assert!(igual(&k.x, &menos_y));
            assert!(!igual(&azar.alterar(&k.x), &k.y));
            assert!(!igual(&k.x, &azar.alterar(&k.y)));
            assert!(!igual(&k.y, &k.x));
            // El mismo numero con un byte de mas no es una coordenada de la curva.
            assert!(!igual(&[&[0], &k.x[..]].concat(), &k.y));
            assert!(!igual(&k.x, &[&[0], &k.y[..]].concat()));
            igual(&azar.bytes(s), &azar.bytes(s));
        }
        // El cero, `p`, todo unos y longitudes que no son.
        let cero = vec![0u8; s];
        assert!(!igual(&cero, &cero));
        for v in [primo(c), vec![0xff; s]] {
            assert!(!igual(&v, &cero) && !igual(&cero, &v) && !igual(&v, &v));
        }
        assert!(!punto_valido(c, &cero[1..], &cero) && !punto_valido(c, &cero, &[]));
    }
}

/// Claves, firmas y ECDH propios contra CNG en los dos sentidos. Una clave sale del generador propio, otra del de CNG
/// (ninguno sale de la semilla: un fallo imprime los datos).
#[test]
fn privadas_como_cng() {
    let mut azar = Azar::con_semilla("privadas");
    for c in CURVAS {
        for i in 0..24 {
            let a = privado::generar(c).unwrap();
            let a_cng = sys::ec_public_from_private(c, &a.d).expect("CNG importa la clave propia");
            assert_eq!((&a_cng.x, &a_cng.y), (&a.x, &a.y), "{c:?} d={:02x?}", &a.d[..]);
            let b = sys::ec_generate(c).unwrap();
            let b_propia = privado::desde_privada(c, &b.d).expect("se importa la clave de CNG");
            assert_eq!((&b_propia.x, &b_propia.y), (&b.x, &b.y), "{c:?} d={:02x?}", &b.d[..]);

            let largo = if i < 4 { [20, 32, 48, 64][i] } else { 1 + azar.hasta(128) };
            let resumen = azar.bytes(largo);
            for k in [&a, &b] {
                let datos = || format!("{c:?} d={:02x?} resumen={resumen:02x?}", &k.d[..]);
                // Firma propia: la verifica CNG (y la propia, en `ecdsa`).
                let firma = privado::firmar_ecdsa(c, k, &resumen).unwrap();
                assert!(ecdsa(c, &k.x, &k.y, &resumen, &firma), "firma propia rechazada: {}", datos());
                // Firma de CNG con la misma clave.
                let firma = sys::ecdsa_sign(c, k, &resumen).unwrap();
                assert!(ecdsa(c, &k.x, &k.y, &resumen, &firma), "firma de CNG rechazada: {}", datos());
            }

            let secreto = privado::ecdh(c, &a, &b.x, &b.y).unwrap();
            let de_cng = sys::ecdh(c, &a, &b.x, &b.y).unwrap();
            assert_eq!(secreto.0, de_cng, "{c:?} d={:02x?}", &a.d[..]);
            assert_eq!(secreto.0, privado::ecdh(c, &b, &a.x, &a.y).unwrap().0, "{c:?}");
            assert_eq!(secreto.0, sys::ecdh(c, &b, &a.x, &a.y).unwrap(), "{c:?}");
            // Un punto alterado lo rechazan los dos.
            let (x, y) = if i % 2 == 0 { (azar.alterar(&b.x), b.y.clone()) } else { (b.x.clone(), azar.alterar(&b.y)) };
            assert!(privado::ecdh(c, &a, &x, &y).is_err() && sys::ecdh(c, &a, &x, &y).is_err(), "{c:?} x={x:02x?} y={y:02x?}");
        }
    }
}

/// Que privadas admiten los dos (0, 1, 2, `n - 1`, `n`, ...) y que publica sacan; y el resumen vacio al firmar.
#[test]
fn privadas_en_los_bordes_como_cng() {
    for c in CURVAS {
        let s = c.size();
        let n = orden(c);
        let cero = vec![0u8; s];
        let (mut uno, mut dos) = (cero.clone(), cero.clone());
        uno[s - 1] = 1;
        dos[s - 1] = 2;
        let (mut antes, mut despues) = (n.clone(), n.clone());
        antes[s - 1] -= 1;
        despues[s - 1] += 1;
        let casos = [(cero, false), (uno, true), (dos, true), (antes, true), (n, false), (despues, false), (vec![0xff; s], false)];
        for (d, vale) in casos {
            let propia = privado::desde_privada(c, &d).ok().map(|k| (k.x.clone(), k.y.clone()));
            let cng = sys::ec_public_from_private(c, &d).ok().map(|k| (k.x.clone(), k.y.clone()));
            assert_eq!(propia, cng, "{c:?} d={d:02x?}");
            assert_eq!(propia.is_some(), vale, "{c:?} d={d:02x?}");
        }
        let k = privado::generar(c).unwrap();
        assert!(privado::firmar_ecdsa(c, &k, &[]).is_err() && sys::ecdsa_sign(c, &k, &[]).is_err(), "{c:?}: resumen vacio");
    }
}

/// Los dos verificadores RSA dicen lo mismo; devuelve lo que dicen. `sal`: `None` es PKCS #1 v1.5.
fn rsa(k: &RsaPublic, h: Hash, sal: Option<u32>, resumen: &[u8], firma: &[u8]) -> bool {
    let pad = sal.map_or(RsaSignPad::Pkcs1, |salt| RsaSignPad::Pss { salt });
    let cng = sys::rsa_verify(k, h.sys(), resumen, firma, pad).unwrap_or(false);
    let propio = Publica::nueva(&k.n, &k.e).is_some_and(|p| match sal {
        None => p.verificar_pkcs1_publico(h, resumen, firma),
        Some(s) => p.verificar_pss_publico(h, s as usize, resumen, firma),
    });
    assert_eq!(propio, cng, "{h:?} sal={sal:?} n={:02x?} e={:02x?} resumen={resumen:02x?} firma={firma:02x?}", k.n, k.e);
    propio
}

/// Firmas de CNG con todos los resumenes y varias sales, y sus alteraciones.
fn contraste_rsa(azar: &mut Azar, k: &RsaPrivate, bits: usize) {
    let p = RsaPublic { n: k.n.clone(), e: k.e.clone() };
    let k_bytes = bits.div_ceil(8);
    let em_len = (bits - 1).div_ceil(8);
    for h in [Hash::Sha1, Hash::Sha256, Hash::Sha384, Hash::Sha512] {
        let resumen = azar.bytes(h.len());
        let mut sales = vec![None];
        if em_len >= h.len() + 2 {
            let max = (em_len - h.len() - 2) as u32;
            sales.extend([0, 20.min(max), (h.len() as u32).min(max), max].map(Some));
            // Una sal que no cabe.
            rsa(&p, h, Some(max + 1), &resumen, &azar.bytes(k_bytes));
        }
        for sal in sales {
            let pad = sal.map_or(RsaSignPad::Pkcs1, |salt| RsaSignPad::Pss { salt });
            // Con un modulo corto no cabe la codificacion de los resumenes largos.
            let firma = match sys::rsa_sign(k, h.sys(), &resumen, pad) {
                Ok(f) => f,
                Err(e) => {
                    assert!(sal.is_none() && k_bytes < h.len() + 30, "CNG no firma: {bits} {h:?} {sal:?}: {e}");
                    continue;
                }
            };
            assert_eq!(firma.len(), k_bytes);
            assert!(rsa(&p, h, sal, &resumen, &firma), "firma de CNG rechazada: {bits} {h:?} {sal:?}");
            for _ in 0..4 {
                assert!(!rsa(&p, h, sal, &resumen, &azar.alterar(&firma)));
                assert!(!rsa(&p, h, sal, &azar.alterar(&resumen), &firma));
            }
            assert!(!rsa(&p, h, sal, &resumen, &firma[1..]));
            assert!(!rsa(&p, h, sal, &resumen, &[&[0], &firma[..]].concat()));
            assert!(!rsa(&p, h, sal, &resumen, &k.n));
            assert!(!rsa(&p, h, sal, &resumen[1..], &firma));
            // Con la otra codificacion, o la sal de al lado, no vale.
            match sal {
                None if em_len >= h.len() + 2 => assert!(!rsa(&p, h, Some(0), &resumen, &firma)),
                None => {}
                Some(s) => {
                    assert!(!rsa(&p, h, None, &resumen, &firma));
                    assert!(!rsa(&p, h, Some(s + 1), &resumen, &firma));
                }
            }
        }
    }
}

#[test]
fn rsa_igual_que_cng() {
    let mut azar = Azar::con_semilla("rsa");
    for bits in [512, 768, 1024, 1088, 2048, 3072, 4096] {
        let k = sys::rsa_generate(bits).unwrap();
        contraste_rsa(&mut azar, &k, bits as usize);
    }
}

fn a_bytes(v: &[u64]) -> Vec<u8> {
    let mut b = vec![0u8; 8 * v.len()];
    num::a_bytes(v, &mut b);
    b.split_off(b.iter().position(|&x| x != 0).unwrap_or(0))
}

fn resto(v: &[u64], d: u64) -> u64 {
    v.iter().rev().fold(0u128, |r, &w| ((r << 64) | u128::from(w)) % u128::from(d)) as u64
}

/// `a * b`, de `a.len() + b.len()` palabras.
fn producto(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut p = vec![0u64; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        let mut c = 0u128;
        for (j, &y) in b.iter().enumerate() {
            c += u128::from(x) * u128::from(y) + u128::from(p[i + j]);
            p[i + j] = c as u64;
            c >>= 64;
        }
        p[i + b.len()] = c as u64;
    }
    p
}

/// Primo de `bits` bits con los dos de arriba puestos y `p - 1` no multiplo de 65537 (Miller-Rabin). Solo para fabricar
/// claves de prueba de tamanos que CNG no genera.
fn primo_de(azar: &mut Azar, bits: usize) -> Vec<u64> {
    let n = bits.div_ceil(64);
    // Acotado: con la aritmetica rota no habria primo y la prueba se quedaria colgada en vez de fallar.
    'otro: for _ in 0..20_000 {
        let mut v: Vec<u64> = (0..n).map(|_| azar.u64()).collect();
        v[n - 1] &= u64::MAX >> (64 * n - bits);
        for i in [bits - 1, bits - 2] {
            v[i / 64] |= 1 << (i % 64);
        }
        v[0] |= 1;
        if (3..2000).step_by(2).any(|d| resto(&v, d) == 0) || resto(&v, 65537) == 1 {
            continue;
        }
        let md = Modulo::nuevo(v.clone()).unwrap();
        // v - 1 = d 2^s con d impar.
        let mut d = v.clone();
        d[0] -= 1;
        let mut s = 0;
        while d[0] & 1 == 0 {
            for i in 0..n {
                d[i] = d[i] >> 1 | if i + 1 < n { d[i + 1] << 63 } else { 0 };
            }
            s += 1;
        }
        let d = a_bytes(&d);
        let (uno, menos_uno) = (md.uno().clone(), md.restar(&md.cero(), md.uno()));
        for _ in 0..16 {
            let mut a = md.cero();
            a[0] = azar.u64() | 2;
            let mut x = md.potencia_exp_publico(&md.entrar(&a), &d);
            if x == uno || x == menos_uno {
                continue;
            }
            let pasa = (1..s).any(|_| {
                x = md.mul(&x, &x);
                x == menos_uno
            });
            if !pasa {
                continue 'otro;
            }
        }
        return v;
    }
    panic!("no sale un primo de {bits} bits");
}

/// `e^-1 mod m` con `e = 65537`: `(1 + k m) / e`, con `k = -m^-1 mod e`.
fn inverso_de_e(m: &[u64]) -> Vec<u64> {
    const E: u64 = 65537;
    // `E` es primo: m^-1 = m^(E - 2), y `E - 2` cabe en 16 bits.
    let inv = (0..16).fold((1u64, resto(m, E)), |(r, b), i| (if (E - 2) >> i & 1 == 1 { r * b % E } else { r }, b * b % E)).0;
    let mut t = producto(m, &[E - inv]);
    num::sumar(&mut t, &{
        let mut uno = vec![0u64; m.len() + 1];
        uno[0] = 1;
        uno
    });
    let mut r = 0u128;
    for w in t.iter_mut().rev() {
        r = (r << 64) | u128::from(*w);
        *w = (r / u128::from(E)) as u64;
        r %= u128::from(E);
    }
    assert_eq!(r, 0);
    t
}

/// EMSA-PSS-ENCODE (RFC 8017, 9.1.1) con SHA-256, para `em_bits` multiplo de 8.
fn codificar_pss(resumen: &[u8], sal: &[u8], em_len: usize) -> Vec<u8> {
    let h = prim::Sha256::digest(&[&[0; 8], resumen, sal].concat());
    let mut db = vec![0u8; em_len - h.len() - 1];
    let corte = db.len() - sal.len();
    db[corte - 1] = 1;
    db[corte..].copy_from_slice(sal);
    for (i, trozo) in db.chunks_mut(h.len()).enumerate() {
        let mascara = prim::Sha256::digest(&[&h[..], &(i as u32).to_be_bytes()].concat());
        for (d, m) in trozo.iter_mut().zip(mascara) {
            *d ^= m;
        }
    }
    [&db[..], &h, &[0xbc]].concat()
}

/// Con un modulo de `8j + 1` bits, EM de PSS mide un byte menos que el modulo. CNG no genera esos tamanos ni importa la
/// privada, asi que la clave se fabrica y se firma aqui; CNG importa la publica y los dos verifican.
#[test]
fn rsa_pss_con_modulo_de_8j_mas_1_bits() {
    let mut azar = Azar::con_semilla("1025");
    let p = primo_de(&mut azar, 513);
    let mut q = primo_de(&mut azar, 512);
    q.resize(p.len(), 0);
    let n = producto(&p, &q);
    assert_eq!(num::bits_publico(&n), 1025);
    let (mut p1, mut q1) = (p.clone(), q.clone());
    p1[0] -= 1;
    q1[0] -= 1;
    let d = a_bytes(&inverso_de_e(&producto(&p1, &q1)));
    let md = Modulo::nuevo(n.clone()).unwrap();
    // `em^d mod n`, en los 129 bytes del modulo.
    let firmar = |em: &[u8]| {
        let mut v = md.cero();
        assert!(num::de_bytes(&mut v, em) && num::menor(&v, md.m()));
        let s = md.salir(&md.potencia_exp_publico(&md.entrar(&v), &d));
        let mut out = vec![0u8; 129];
        num::a_bytes(&s, &mut out);
        out
    };
    let k = RsaPublic { n: a_bytes(&n), e: vec![1, 0, 1] };
    assert_eq!(k.n.len(), 129);
    let resumen = azar.bytes(32);
    for sal in [0usize, 32, 128 - 32 - 2] {
        let sal = azar.bytes(sal);
        let firma = firmar(&codificar_pss(&resumen, &sal, 128));
        assert!(rsa(&k, Hash::Sha256, Some(sal.len() as u32), &resumen, &firma), "sal {}", sal.len());
        assert!(!rsa(&k, Hash::Sha256, Some(sal.len() as u32), &resumen, &azar.alterar(&firma)));
    }
    // La misma EM con el byte que sobra distinto de cero (`2^1024 + EM < n`, una de cada muchas) no vale.
    let probadas = (0..1000).find(|_| {
        let sal = azar.bytes(32);
        let em = codificar_pss(&resumen, &sal, 128);
        let mayor = [&[1u8], &em[..]].concat();
        let mut v = md.cero();
        num::de_bytes(&mut v, &mayor);
        num::menor(&v, md.m()) && {
            assert!(!rsa(&k, Hash::Sha256, Some(32), &resumen, &firmar(&mayor)));
            true
        }
    });
    assert!(probadas.is_some());
}

/// Claves y firmas hostiles: se rechazan sin panico.
#[test]
fn entradas_hostiles() {
    let n = {
        let mut n = vec![0xc1u8; 256];
        n[255] = 1;
        n
    };
    let e: &[u8] = &[1, 0, 1];
    assert!(Publica::nueva(&n, e).is_some());
    assert!(Publica::nueva(&[&[0, 0], &n[..]].concat(), &[0, 0, 3]).is_some(), "ceros a la izquierda");
    for (mal_n, mal_e) in [
        (n.clone(), vec![]),
        (n.clone(), vec![0]),
        (n.clone(), vec![1]),
        (n.clone(), vec![2]),
        (n.clone(), vec![1, 0, 0]),
        (n.clone(), vec![1; 9]),
        (n.clone(), n.clone()),
        (vec![], e.to_vec()),
        (vec![0; 256], e.to_vec()),
        (vec![3], e.to_vec()),
        ([&n[..255], &[2]].concat(), e.to_vec()),
        (vec![0xff; 63], e.to_vec()),
        (vec![0xff; 2049], e.to_vec()),
    ] {
        assert!(Publica::nueva(&mal_n, &mal_e).is_none(), "n {} bytes, e {mal_e:?}", mal_n.len());
    }
    assert!(Publica::nueva(&vec![0xff; 2048], &[0xff; 8]).is_some(), "lo mayor que se acepta");
    let k = Publica::nueva(&n, e).unwrap();
    let mut azar = Azar::con_semilla("hostiles");
    for i in 0..600 {
        let largo = if i % 3 == 0 { 256 } else { azar.hasta(300) };
        let firma = azar.bytes(largo);
        for h in [Hash::Sha1, Hash::Sha256, Hash::Sha512] {
            let resumen = vec![7; h.len()];
            assert!(!k.verificar_pkcs1_publico(h, &resumen, &firma));
            assert!(!k.verificar_pss_publico(h, azar.hasta(300), &resumen, &firma));
            assert!(!k.verificar_pss_publico(h, usize::MAX, &resumen, &firma));
        }
        let c = CURVAS[i % 3];
        let (lx, ly, lr, lf) = (azar.hasta(80), azar.hasta(80), azar.hasta(80), azar.hasta(140));
        assert!(!verificar_ecdsa_publico(c, &azar.bytes(lx), &azar.bytes(ly), &azar.bytes(lr), &azar.bytes(lf)));
    }
}

/// Revision mecanica: lo que tiene que valer con secretos no lleva ramas, cortocircuitos ni salidas tempranas.
#[test]
fn aritmetica_sin_ramas() {
    let files = [
        (
            include_str!("num.rs"),
            &[
                "pub fn sumar(a:",
                "pub fn restar(a:",
                "pub fn elegir(",
                "pub fn es_cero(",
                "pub fn iguales(",
                "pub fn menor(",
                "fn cios(",
                "fn reducir_con(",
                "pub fn reducir_una(",
                "pub fn sumar(&self",
                "pub fn restar(&self",
                "pub fn mul(&self",
                "pub fn entrar(",
                "pub fn salir(",
            ][..],
        ),
        (include_str!("curvas.rs"), &["fn sumar(&self", "fn doblar(&self"][..]),
        (include_str!("curvas/privado.rs"), &["fn multiplicar(&self", "fn escalar_a_bytes(&self", "fn llenar(&mut self"][..]),
    ];
    for (src, sigs) in files {
        for sig in sigs {
            let b = prim::tests::body(src, sig);
            let code: String = b.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<Vec<_>>().join("\n");
            for bad in [" if ", "match ", "&&", "||", " while ", "?", ".find(", "return", "break", "continue"] {
                assert!(!code.contains(bad), "{sig} contiene {bad:?}");
            }
        }
    }
}

mod wycheproof {
    //! Los mismos vectores que la suite (`tests/wycheproof.rs`), por el camino propio y por el de CNG: cada caso debe dar
    //! lo mismo en los dos, cumplir lo que pide el vector y sumar la cifra de `pruebas/minimos.txt`.

    use std::collections::BTreeMap;
    use std::path::Path;

    use sillar_sys::crypto::keys as sys;

    use super::vectores::{J, Tally, omitida, run_family};
    use crate::curvas::{privado, punto_valido, verificar_ecdsa_publico};
    use crate::key::{Material, curve_from_name};
    use crate::prim::{self, EcCurve, HashKind, PublicKey, SigAlg};
    use crate::rsa_nucleo::Publica;
    use crate::{Format, Hash, Jwk, Key, KeyData, Normalized, Op, Usage, Usages, Value};

    fn norm(op: Op, name: &str, members: Vec<(&'static str, Value)>) -> Normalized {
        let (alg, _) = crate::dictionary(op, name).unwrap();
        let mut n = Normalized::new(alg);
        n.members = members;
        n
    }

    fn hash_of(s: &str) -> Option<Hash> {
        match s {
            "SHA-1" => Some(Hash::Sha1),
            "SHA-256" => Some(Hash::Sha256),
            "SHA-384" => Some(Hash::Sha384),
            "SHA-512" => Some(Hash::Sha512),
            _ => None,
        }
    }

    fn import(format: Format, data: KeyData, n: &Normalized) -> Option<Key> {
        crate::import_key(format, &data, n, false, Usages::from_list(&[Usage::Verify])).ok()
    }

    fn kind(h: HashKind) -> Hash {
        match h {
            HashKind::Sha256 => Hash::Sha256,
            HashKind::Sha384 => Hash::Sha384,
            HashKind::Sha512 => Hash::Sha512,
        }
    }

    fn webcrypto_ecdsa(g: &J, t: &J) -> Option<bool> {
        let j = g.get("publicKeyJwk")?;
        let mut jwk = Jwk::default();
        for name in crate::jwk::STRING_MEMBERS {
            if let Some(J::Str(s)) = j.get(name)
                && let Some(f) = jwk.field_mut(name)
            {
                *f = Some(s.clone());
            }
        }
        let curve = jwk.crv.clone()?;
        let imp = norm(Op::ImportKey, "ECDSA", vec![("namedCurve", Value::Str(curve.clone()))]);
        let key = import(Format::Jwk, KeyData::Jwk(Box::new(jwk)), &imp)?;
        let Material::EcPublic { x, y } = &key.material else { return None };
        let c = curve_from_name(&curve)?;
        assert!(punto_valido(c, x, y));
        let h = hash_of(g.s("sha"))?;
        let n = norm(Op::Verify, "ECDSA", vec![("hash", Value::Hash(h))]);
        let cng = crate::verify(&n, &key, &t.hex("sig"), &t.hex("msg")).unwrap_or(false);
        let propio = verificar_ecdsa_publico(c, x, y, &h.digest(&t.hex("msg")).ok()?, &t.hex("sig"));
        comparar(t, propio, cng, false);
        Some(propio)
    }

    fn webcrypto_rsa(name: &str, g: &J, t: &J) -> Option<bool> {
        let h = hash_of(g.s("sha"))?;
        let imp = norm(Op::ImportKey, name, vec![("hash", Value::Hash(h))]);
        let key = import(Format::Spki, KeyData::Bytes(g.hex("publicKeyDer")), &imp)?;
        let Material::RsaPublic(k) = &key.material else { return None };
        let pss = name == "RSA-PSS";
        let n = norm(Op::Verify, name, if pss { vec![("saltLength", Value::Num(g.n("sLen")))] } else { vec![] });
        let cng = crate::verify(&n, &key, &t.hex("sig"), &t.hex("msg")).unwrap_or(false);
        let p = Publica::nueva(&k.n, &k.e)?;
        let resumen = h.digest(&t.hex("msg")).ok()?;
        let propio =
            if pss { p.verificar_pss_publico(h, g.n("sLen") as usize, &resumen, &t.hex("sig")) } else { p.verificar_pkcs1_publico(h, &resumen, &t.hex("sig")) };
        comparar(t, propio, cng, !pss);
        Some(propio)
    }

    /// La unica diferencia con CNG: un `DigestInfo` sin el `NULL` de sus parametros (marca `MissingNull`). CNG lo
    /// acepta; lo propio no, porque RFC 8017, 8.2.2, codifica lo esperado (con `NULL`, 9.2, nota 1) y compara entero.
    fn comparar(t: &J, propio: bool, cng: bool, pkcs1: bool) {
        let sin_null = pkcs1 && t.arr("flags").iter().any(|f| matches!(f, J::Str(s) if s == "MissingNull"));
        assert_eq!((propio, cng), if sin_null { (false, true) } else { (cng, cng) }, "#{} {}", t.n("tcId"), t.s("comment"));
    }

    /// Como `prim::verify`, con la aritmetica propia.
    fn verificar_prim(key: &PublicKey, alg: SigAlg, msg: &[u8], sig: &[u8]) -> bool {
        match (key, alg) {
            (PublicKey::Ec { curve, x, y }, SigAlg::Ecdsa(h)) => {
                let c = match curve {
                    EcCurve::P256 => sillar_sys::crypto::keys::Curve::P256,
                    EcCurve::P384 => sillar_sys::crypto::keys::Curve::P384,
                };
                assert!(punto_valido(c, x, y));
                prim::sig::ecdsa_der_to_raw(*curve, sig).is_some_and(|raw| verificar_ecdsa_publico(c, x, y, &h.digest(msg), &raw))
            }
            (PublicKey::Rsa { n, e }, SigAlg::RsaPkcs1(h)) => Publica::nueva(n, e).is_some_and(|p| p.verificar_pkcs1_publico(kind(h), &h.digest(msg), sig)),
            (PublicKey::Rsa { n, e }, SigAlg::RsaPss(h)) => {
                Publica::nueva(n, e).is_some_and(|p| p.verificar_pss_publico(kind(h), h.output_len(), &h.digest(msg), sig))
            }
            _ => false,
        }
    }

    fn tls(alg: fn(HashKind) -> SigAlg, pss: bool, g: &J, t: &J) -> Option<bool> {
        let h = match g.s("sha") {
            "SHA-256" => HashKind::Sha256,
            "SHA-384" => HashKind::Sha384,
            "SHA-512" => HashKind::Sha512,
            _ => return None,
        };
        if pss && (g.s("mgfSha") != g.s("sha") || g.n("sLen") as usize != h.output_len()) {
            return None;
        }
        let Some(key) = PublicKey::from_spki(&g.hex("publicKeyDer")) else { return Some(false) };
        let (msg, sig) = (t.hex("msg"), t.hex("sig"));
        let propio = verificar_prim(&key, alg(h), &msg, &sig);
        comparar(t, propio, prim::verify(&key, alg(h), &msg, &sig), !pss);
        Some(propio)
    }

    /// ECDH propio y de CNG sobre el mismo caso: dan el mismo secreto o fallan los dos.
    fn acordar_los_dos(c: sys::Curve, d: &[u8], x: &[u8], y: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        let propio = privado::desde_privada(c, d).and_then(|k| privado::ecdh(c, &k, x, y)).ok().map(|s| s.0.clone());
        let cng = sys::ec_public_from_private(c, d).and_then(|k| sys::ecdh(c, &k, x, y)).ok();
        (propio, cng)
    }

    /// `d` sin ceros de mas, al tamano de la curva (los vectores lo dan como entero).
    fn al_tamano(c: sys::Curve, d: &[u8]) -> Option<Vec<u8>> {
        let d = &d[d.iter().position(|&x| x != 0).unwrap_or(d.len())..];
        (d.len() <= c.size()).then(|| [vec![0; c.size() - d.len()], d.to_vec()].concat())
    }

    #[test]
    fn ecdh_propio_como_cng() {
        let Ok(root) = std::env::var("SILLAR_WYCHEPROOF_DIR") else {
            omitida("sin SILLAR_WYCHEPROOF_DIR");
            return;
        };
        let dir = Path::new(&root).join("testvectors_v1");

        // Los ficheros `webcrypto` (claves JWK), con la misma cifra minima que la suite.
        let mut jwk = Tally::default();
        let ficheros = ["ecdh_secp256r1_webcrypto_test.json", "ecdh_secp384r1_webcrypto_test.json", "ecdh_secp521r1_webcrypto_test.json"];
        run_family(&dir, &ficheros, &mut jwk, &mut |g, t| {
            let curve = curve_from_name(g.s("curve"))?;
            let campo = |quien: &str, nombre: &str| t.get(quien).and_then(|k| crate::jwk::b64_decode(k.s(nombre)));
            let imp = norm(Op::ImportKey, "ECDH", vec![("namedCurve", Value::Str(g.s("curve").to_string()))]);
            let clave = |quien: &str, usos: &[Usage]| {
                let mut j = Jwk::default();
                let Some(J::Obj(miembros)) = t.get(quien) else { return None };
                for (nombre, valor) in miembros {
                    if let J::Str(s) = valor
                        && let Some(f) = j.field_mut(nombre)
                    {
                        *f = Some(s.clone());
                    }
                }
                crate::import_key(Format::Jwk, &KeyData::Jwk(Box::new(j)), &imp, false, Usages::from_list(usos)).ok()
            };
            // Lo que dice WebCrypto hoy (sobre CNG).
            let cng = (|| {
                let publica = clave("public", &[])?;
                let privada = clave("private", &[Usage::DeriveBits])?;
                let n = norm(Op::DeriveBits, "ECDH", vec![("public", Value::Key(std::sync::Arc::new(publica)))]);
                crate::derive_bits(&n, &privada, None).ok()
            })();
            // Lo propio, desde los numeros del JWK. Las pegas de formato (tipo o curva que no son) son de `ec.rs`.
            let formato = ["public", "private"].iter().all(|q| t.get(q).is_some_and(|k| k.s("kty") == "EC" && k.s("crv") == g.s("curve")));
            let propio = (|| {
                let d = campo("private", "d")?;
                let k = privado::desde_privada(curve, &d).ok()?;
                Some(privado::ecdh(curve, &k, &campo("public", "x")?, &campo("public", "y")?).ok()?.0.clone())
            })()
            .filter(|_| formato);
            assert_eq!(propio, cng, "#{} {}", t.n("tcId"), t.s("comment"));
            Some(propio == Some(t.hex("shared")))
        });

        // Los ficheros `ecpoint` (punto crudo, tambien comprimido), contra CNG sin pasar por WebCrypto.
        let mut punto = Tally::default();
        for (fichero, c) in [
            ("ecdh_secp256r1_ecpoint_test.json", sys::Curve::P256),
            ("ecdh_secp384r1_ecpoint_test.json", sys::Curve::P384),
            ("ecdh_secp521r1_ecpoint_test.json", sys::Curve::P521),
        ] {
            run_family(&dir, &[fichero], &mut punto, &mut |_, t| {
                let p = t.hex("public");
                let s = c.size();
                let xy = match p.first() {
                    Some(4) if p.len() == 1 + 2 * s => Some((p[1..1 + s].to_vec(), p[1 + s..].to_vec())),
                    Some(&signo @ (2 | 3)) if p.len() == 1 + s => crate::ecpoint::decompress(c, signo, &p[1..]).map(|y| (p[1..].to_vec(), y)),
                    _ => None,
                };
                let (propio, cng) = match (al_tamano(c, &t.hex("private")), xy) {
                    (Some(d), Some((x, y))) => acordar_los_dos(c, &d, &x, &y),
                    _ => (None, None),
                };
                assert_eq!(propio, cng, "{fichero} #{} {}", t.n("tcId"), t.s("comment"));
                // Un punto comprimido es `acceptable` en los vectores: aqui se descomprime y vale.
                Some(propio == Some(t.hex("shared")))
            });
        }

        let minimos = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pruebas/minimos.txt")).expect("pruebas/minimos.txt");
        let minimo: u64 = minimos.lines().find_map(|l| l.strip_prefix("crypto-vectores ecdh ")).and_then(|v| v.trim().parse().ok()).expect("falta el minimo");
        eprintln!("propio ecdh: {} conformes, {} no; ecpoint: {} conformes, {} no", jwk.pass, jwk.fail.len(), punto.pass, punto.fail.len());
        assert!(jwk.fail.is_empty() && punto.fail.is_empty(), "{:?} {:?}", &jwk.fail[..jwk.fail.len().min(10)], &punto.fail[..punto.fail.len().min(10)]);
        assert_eq!(jwk.pass, minimo);
        assert!(punto.pass >= 900, "{}", punto.pass);
    }

    #[test]
    fn verificacion_propia_como_cng() {
        let Ok(root) = std::env::var("SILLAR_WYCHEPROOF_DIR") else {
            omitida("sin SILLAR_WYCHEPROOF_DIR");
            return;
        };
        let dir = Path::new(&root).join("testvectors_v1");
        let mut out: BTreeMap<&str, Tally> = BTreeMap::new();
        let mut familia = |nombre: &'static str, ficheros: &[&str], caso: &mut dyn FnMut(&J, &J) -> Option<bool>| {
            run_family(&dir, ficheros, out.entry(nombre).or_default(), caso);
        };
        familia(
            "ecdsa",
            &[
                "ecdsa_secp256r1_sha256_p1363_test.json",
                "ecdsa_secp256r1_sha512_p1363_test.json",
                "ecdsa_secp384r1_sha384_p1363_test.json",
                "ecdsa_secp384r1_sha512_p1363_test.json",
                "ecdsa_secp521r1_sha512_p1363_test.json",
            ],
            &mut webcrypto_ecdsa,
        );
        familia(
            "rsa-pss",
            &[
                "rsa_pss_2048_sha1_mgf1_20_test.json",
                "rsa_pss_2048_sha256_mgf1_0_test.json",
                "rsa_pss_2048_sha256_mgf1_32_test.json",
                "rsa_pss_2048_sha384_mgf1_48_test.json",
            ],
            &mut |g, t| webcrypto_rsa("RSA-PSS", g, t),
        );
        familia(
            "rsa-pkcs1",
            &["rsa_signature_2048_sha256_test.json", "rsa_signature_2048_sha384_test.json", "rsa_signature_2048_sha512_test.json"],
            &mut |g, t| webcrypto_rsa("RSASSA-PKCS1-v1_5", g, t),
        );
        familia(
            "tls-ecdsa",
            &[
                "ecdsa_secp256r1_sha256_test.json",
                "ecdsa_secp256r1_sha512_test.json",
                "ecdsa_secp384r1_sha256_test.json",
                "ecdsa_secp384r1_sha384_test.json",
                "ecdsa_secp384r1_sha512_test.json",
            ],
            &mut |g, t| tls(SigAlg::Ecdsa, false, g, t),
        );
        familia(
            "tls-rsa-pkcs1",
            &[
                "rsa_signature_2048_sha256_test.json",
                "rsa_signature_2048_sha384_test.json",
                "rsa_signature_2048_sha512_test.json",
                "rsa_signature_3072_sha256_test.json",
                "rsa_signature_3072_sha384_test.json",
                "rsa_signature_3072_sha512_test.json",
                "rsa_signature_4096_sha256_test.json",
                "rsa_signature_4096_sha384_test.json",
                "rsa_signature_4096_sha512_test.json",
            ],
            &mut |g, t| tls(SigAlg::RsaPkcs1, false, g, t),
        );
        familia(
            "tls-rsa-pss",
            &[
                "rsa_pss_2048_sha256_mgf1_32_test.json",
                "rsa_pss_2048_sha384_mgf1_48_test.json",
                "rsa_pss_3072_sha256_mgf1_32_test.json",
                "rsa_pss_4096_sha256_mgf1_32_test.json",
                "rsa_pss_4096_sha384_mgf1_48_test.json",
                "rsa_pss_4096_sha512_mgf1_64_test.json",
            ],
            &mut |g, t| tls(SigAlg::RsaPss, true, g, t),
        );
        let minimos = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../pruebas/minimos.txt")).expect("pruebas/minimos.txt");
        for (nombre, t) in &out {
            eprintln!("propio {nombre}: {} conformes, {} no", t.pass, t.fail.len());
            assert!(t.fail.is_empty(), "{nombre}: {:?}", &t.fail[..t.fail.len().min(10)]);
            let clave = format!("crypto-vectores {nombre} ");
            let minimo: u64 = minimos.lines().find_map(|l| l.strip_prefix(&clave)).and_then(|v| v.trim().parse().ok()).expect("falta el minimo");
            assert_eq!(t.pass, minimo, "{nombre}");
        }
        assert_eq!(out.len(), 6);
    }
}
