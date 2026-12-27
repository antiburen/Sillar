//! La aritmetica de longitud fija contra [`Modulo`](crate::num::Modulo) (la de los datos publicos) y contra la de una
//! palabra doble.

use super::*;
use crate::azar_tests::Azar;
use crate::num::Modulo;

fn al_azar(a: &mut Azar, n: usize) -> Vec<u64> {
    (0..n).map(|_| [0, u64::MAX, a.u64(), a.u64()][a.hasta(4)]).collect()
}

fn modulo_al_azar(a: &mut Azar, n: usize) -> Vec<u64> {
    loop {
        let mut m = al_azar(a, n);
        m[0] |= 1;
        if m.iter().skip(1).any(|&w| w != 0) || m[0] >= 3 {
            return m;
        }
    }
}

#[test]
fn montgomery_como_la_de_datos_publicos() {
    let mut a = Azar::con_semilla("mont fijo");
    for n in [1, 2, 3, 8, 9, 16, 24] {
        for _ in 0..12 {
            let m = modulo_al_azar(&mut a, n);
            let (fijo, otro) = (Mont::nuevo(&m).unwrap(), Modulo::nuevo(m.clone()).unwrap());
            // `x` cualquiera (mayor que `m` tambien), `y < m`.
            let x = al_azar(&mut a, n);
            let y = fijo.reducir(&al_azar(&mut a, n)).to_vec();
            let x_red = fijo.reducir(&x).to_vec();
            assert!(menor_bit(&x_red, &m) == 1);
            let mut out = Num::cero(n);
            fijo.mul(&mut out, &x, &y);
            assert_eq!(out.to_vec(), otro.mul(&x_red, &y), "m={m:x?} x={x:x?} y={y:x?}");
            assert_eq!(fijo.entrar(&y).to_vec(), otro.entrar(&y));
            assert_eq!(fijo.salir(&y).to_vec(), otro.salir(&y));
            let largo = 1 + a.hasta(3);
            let e = al_azar(&mut a, largo);
            let mut e_bytes = vec![0; 8 * e.len()];
            crate::num::a_bytes(&e, &mut e_bytes);
            let base = fijo.entrar(&y);
            let esperado = otro.potencia_exp_publico(&base.to_vec(), &e_bytes);
            // `potencia_exp_publico` de `Modulo` sin bits a uno devuelve el uno, como la fija.
            assert_eq!(fijo.potencia(&base, &e).to_vec(), esperado, "m={m:x?} e={e:x?}");
            assert_eq!(fijo.potencia_exp_publico(&base, &e_bytes).to_vec(), esperado);
            let (mut s, mut r) = (x_red.clone(), x_red.clone());
            fijo.sumar(&mut s, &y);
            fijo.restar(&mut r, &y);
            assert_eq!((s, r), (otro.sumar(&x_red, &y), otro.restar(&x_red, &y)));
        }
    }
    for m in [vec![], vec![0], vec![1], vec![2], vec![4, 1]] {
        assert!(Mont::nuevo(&m).is_none(), "{m:?}");
    }
}

#[test]
fn reducir_de_cualquier_longitud() {
    let mut a = Azar::con_semilla("reducir");
    for _ in 0..200 {
        let (n, largo) = (1 + a.hasta(5), 1 + a.hasta(16));
        let m = modulo_al_azar(&mut a, n);
        let x = al_azar(&mut a, largo);
        let (_, resto) = dividir(&x, &m);
        assert_eq!(&*Mont::nuevo(&m).unwrap().reducir(&x), &*resto, "m={m:x?} x={x:x?}");
    }
}

#[test]
fn division_producto_y_mcd() {
    let mut a = Azar::con_semilla("division");
    for _ in 0..200 {
        let (lx, ld) = (1 + a.hasta(6), 1 + a.hasta(4));
        let x = al_azar(&mut a, lx);
        let mut d = al_azar(&mut a, ld);
        d[0] |= u64::from(d.iter().all(|&w| w == 0));
        let (q, r) = dividir(&x, &d);
        assert_eq!(menor_bit(&r, &d), 1);
        let mut vuelta = producto(&q, &d);
        assert_eq!(sumar_si(&mut vuelta, &r, 1), 0);
        let mut ancho = x.clone();
        ancho.resize(vuelta.len(), 0);
        assert_eq!(&*vuelta, &ancho[..]);
    }
    let euclides = |mut x: u128, mut y: u128| {
        while y != 0 {
            (x, y) = (y, x % y);
        }
        x
    };
    let partes = |v: u128| [v as u64, (v >> 64) as u64];
    for i in 0..400u32 {
        let comun = u128::from(a.u64() >> (i % 63)) << (i % 7);
        let (x, y) = (comun * u128::from(a.u64() >> 8), comun * u128::from(a.u64() >> (i % 60)));
        if x == 0 && y == 0 {
            continue;
        }
        assert_eq!(&*mcd(&partes(x), &partes(y)), &partes(euclides(x, y))[..], "{x} {y}");
    }
    for (x, y, g) in [(0u64, 12, 12u64), (12, 0, 12), (1 << 63, 1 << 62, 1 << 62), (u64::MAX, u64::MAX, u64::MAX)] {
        assert_eq!(&*mcd(&[x], &[y]), &[g][..], "{x} {y}");
    }
}

#[test]
fn inverso_modulo_impar() {
    let mut a = Azar::con_semilla("inverso");
    let mut buenos = 0;
    for n in [1, 2, 4, 9, 16] {
        for _ in 0..40 {
            let m = modulo_al_azar(&mut a, n);
            let md = Mont::nuevo(&m).unwrap();
            let x = md.reducir(&al_azar(&mut a, n));
            let coprimos = mcd(&x, &m);
            let coprimos = *coprimos == *Num::de(n, &[1]);
            // El de tiempo variable (para el cegado) da lo mismo.
            assert_eq!(inverso_impar(&x, &m).map(|v| v.to_vec()), inverso_impar_de_enmascarado(&x, &m).map(|v| v.to_vec()));
            match inverso_impar(&x, &m) {
                Some(v) => {
                    assert!(coprimos && menor_bit(&v, &m) == 1);
                    let (_, resto) = dividir(&producto(&x, &v), &m);
                    assert_eq!(&*resto, &*Num::de(n, &[1]), "m={m:x?} x={:x?}", &*x);
                    buenos += 1;
                }
                None => assert!(!coprimos, "m={m:x?} x={:x?}", &*x),
            }
        }
    }
    assert!(buenos > 50);
    // Cero, uno, `m - 1` y un factor de `m`.
    let m = [3 * 5 * 7];
    assert!(inverso_impar(&[0], &m).is_none() && inverso_impar(&[5], &m).is_none());
    assert_eq!(&*inverso_impar(&[1], &m).unwrap(), &[1][..]);
    assert_eq!(&*inverso_impar(&[m[0] - 1], &m).unwrap(), &[m[0] - 1][..]);
    assert!(inverso_impar_de_enmascarado(&[0], &m).is_none() && inverso_impar_de_enmascarado(&[5], &m).is_none());
}

#[test]
fn divisor_pequeno_como_la_division() {
    let mut a = Azar::con_semilla("pequeno");
    for i in 0..2000 {
        let d = [2, 3, 5, 65537, (1 << 31) - 1, 2 + a.u64() % ((1 << 31) - 2)][i % 6];
        let largo = 1 + a.hasta(5);
        let x = al_azar(&mut a, largo);
        let (q, r) = dividir(&x, &[d]);
        assert_eq!(resto_pequeno(&x, d), r[0], "{x:x?} / {d}");
        let mut c = x.clone();
        assert_eq!(dividir_pequeno(&mut c, d), r[0]);
        assert_eq!(&c[..], &*q, "{x:x?} / {d}");
    }
}

#[test]
fn borrar_deja_ceros() {
    let mut v = Num::de(4, &[u64::MAX; 4]);
    v.borrar();
    assert_eq!(&*v, &[0; 4][..]);
}
