//! Lo propio que se comprueba sin CNG (tambien donde no lo hay): entradas hostiles y la revision de las ramas. Con el
//! generador de las pruebas al azar: la semilla se imprime y `SILLAR_SEMILLA=<numero>` la cambia.

use crate::curvas::verificar_ecdsa_publico;
use crate::rsa_nucleo::Publica;
use crate::{Hash, prim};
use sillar_sys::crypto::Curve;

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

    pub(crate) fn bytes(&mut self, n: usize) -> Vec<u8> {
        let mut b = vec![0; n];
        self.llenar(&mut b);
        b
    }

    pub(crate) fn hasta(&mut self, n: usize) -> usize {
        (self.u64() % n as u64) as usize
    }
}

const CURVAS: [Curve; 3] = [Curve::P256, Curve::P384, Curve::P521];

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
