use super::*;
use crate::propio_tests::Azar;

/// `x mod m` bit a bit (lento y evidente), de referencia.
fn resto(x: &[u64], m: &[u64]) -> Vec<u64> {
    let n = m.len();
    let mut r = vec![0u64; n + 1];
    let mut mm = m.to_vec();
    mm.push(0);
    for bit in (0..x.len() * 64).rev() {
        let copia = r.clone();
        sumar(&mut r, &copia);
        r[0] |= x[bit / 64] >> (bit % 64) & 1;
        if !menor(&r, &mm) {
            restar(&mut r, &mm);
        }
    }
    r.truncate(n);
    r
}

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

/// Modulos al azar y en los bordes (todo unos, potencia de dos mas uno, palabra alta a 1).
fn modulos(azar: &mut Azar, n: usize) -> Vec<Vec<u64>> {
    let mut v = vec![vec![u64::MAX; n]];
    let mut bajo = vec![0u64; n];
    bajo[0] = 3;
    v.push(bajo.clone());
    if n > 1 {
        bajo[0] = 1;
        bajo[n - 1] = 1;
        v.push(bajo);
    }
    for _ in 0..6 {
        let mut m: Vec<u64> = (0..n).map(|_| azar.u64()).collect();
        m[0] |= 1;
        if n == 1 {
            m[0] |= 2;
        }
        v.push(m);
    }
    v
}

#[test]
fn montgomery_contra_la_division_lenta() {
    let mut azar = Azar::con_semilla("montgomery");
    for n in [1, 2, 3, 4, 6, 9, 16, 32, 33] {
        for m in modulos(&mut azar, n) {
            let md = Modulo::nuevo(m.clone()).unwrap();
            let mut r = vec![0u64; n + 1];
            r[n] = 1;
            assert_eq!(*md.uno(), resto(&r, &m), "R mod m, n={n} m={m:x?}");
            let mut menos_uno = m.clone();
            menos_uno[0] -= 1;
            let al_azar = |azar: &mut Azar| resto(&(0..n).map(|_| azar.u64()).collect::<Vec<_>>(), &m);
            let casos = [md.cero(), menos_uno, al_azar(&mut azar), al_azar(&mut azar)];
            for a in &casos {
                for b in &casos {
                    let am = md.entrar(a);
                    assert_eq!(md.salir(&am), *a, "ida y vuelta, m={m:x?}");
                    let p = md.salir(&md.mul(&am, &md.entrar(b)));
                    assert_eq!(p, resto(&producto(a, b), &m), "producto, m={m:x?} a={a:x?} b={b:x?}");
                    let mut s = a.clone();
                    s.push(0);
                    let mut bb = b.clone();
                    bb.push(0);
                    sumar(&mut s, &bb);
                    assert_eq!(md.sumar(a, b), resto(&s, &m), "suma, m={m:x?}");
                    assert_eq!(md.sumar(&md.restar(a, b), b), *a, "resta, m={m:x?}");
                }
            }
        }
    }
}

#[test]
fn potencias_e_inverso() {
    // 2^127 - 1 es primo.
    let md = Modulo::nuevo([u64::MAX, u64::MAX >> 1]).unwrap();
    let mut azar = Azar::con_semilla("potencias");
    for _ in 0..20 {
        let a = md.reducir_una([azar.u64(), azar.u64() >> 1]);
        let am = md.entrar(&a);
        let mut esperado = *md.uno();
        for k in 0..40u8 {
            assert_eq!(md.potencia_exp_publico(&am, &[0, k]), esperado, "a^{k}");
            esperado = md.mul(&esperado, &am);
        }
        let inv = md.inverso_primo_publico(&am);
        assert_eq!(md.salir(&md.mul(&am, &inv)), [1, 0]);
    }
}

#[test]
fn modulos_que_no_valen() {
    for m in [vec![], vec![0], vec![1], vec![4], vec![0, 1], vec![1, 0]] {
        assert!(Modulo::nuevo(m.clone()).is_none(), "{m:?}");
    }
    assert!(Modulo::nuevo(vec![3, 0, 0]).is_some(), "ceros altos");
}

#[test]
fn bytes_y_comparaciones() {
    let mut w = [0u64; 2];
    assert!(de_bytes(&mut w, &[1, 2, 3, 4, 5, 6, 7, 8, 9]));
    assert_eq!(w, [0x0203_0405_0607_0809, 1]);
    assert!(de_bytes(&mut w, &[0; 40]) && es_cero(&w));
    let mut largo = [0u8; 17];
    largo[0] = 1;
    assert!(!de_bytes(&mut w, &largo), "no cabe");
    let mut b = [0u8; 18];
    a_bytes(&[5, 7], &mut b);
    assert_eq!(b, [0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 0, 0, 0, 0, 0, 0, 0, 5]);
    assert!(menor(&[5, 0], &[4, 1]) && !menor(&[4, 1], &[5, 0]) && !menor(&[5, 0], &[5, 0]));
    assert!(iguales(&[5, 7], &[5, 7]) && !iguales(&[5, 7], &[5, 8]));
    assert_eq!((bits_publico(&[0, 0]), bits_publico(&[1, 0]), bits_publico(&[0, 1])), (0, 1, 65));
}
