use super::*;
use crate::prim::HashKind;
use crate::propio_tests::Azar;

fn mismo<const N: usize>(c: &Curva<N>, a: &Punto<N>, b: &Punto<N>) -> bool {
    let f = &c.p;
    let cero = |p: &Punto<N>| num::es_cero(&p.z);
    if cero(a) || cero(b) {
        return cero(a) && cero(b);
    }
    f.mul(&a.x, &b.z) == f.mul(&b.x, &a.z) && f.mul(&a.y, &b.z) == f.mul(&b.y, &a.z)
}

/// Las constantes y las formulas, por las leyes del grupo: cualquier errata en ellas las rompe.
fn grupo<const N: usize>(c: &Curva<N>, d: &Dominio) {
    let coordenada = |s: &str| {
        let mut b = vec![0u8; c.largo];
        num::a_bytes(&hex::<N>(s), &mut b);
        b
    };
    assert!(c.afin(&coordenada(d.gx), &coordenada(d.gy)).is_some(), "G esta en la curva");
    let (o, g) = (c.infinito(), c.tabla_g[1]);
    let cero = [0u64; N];
    let mut uno = [0u64; N];
    uno[0] = 1;
    // n G = O, y (n - 1) G = -G.
    let n = *c.n.m();
    let mut antes = n;
    num::restar(&mut antes, &uno);
    assert!(mismo(c, &c.doble_mul_publico(&n, &cero, &g), &o), "n G");
    assert!(mismo(c, &c.doble_mul_publico(&cero, &n, &g), &o), "n G por la tabla de Q");
    let menos_g = Punto { x: g.x, y: c.p.restar(&c.p.cero(), &g.y), z: g.z };
    assert!(mismo(c, &c.doble_mul_publico(&antes, &cero, &g), &menos_g), "(n - 1) G");
    // Casos especiales de las formulas completas.
    assert!(mismo(c, &c.sumar(&g, &menos_g), &o), "G + -G");
    assert!(mismo(c, &c.sumar(&g, &o), &g) && mismo(c, &c.sumar(&o, &g), &g), "G + O");
    assert!(mismo(c, &c.sumar(&o, &o), &o) && mismo(c, &c.doblar(&o), &o), "O + O");
    assert!(mismo(c, &c.sumar(&g, &g), &c.doblar(&g)), "G + G = 2 G");
    // Distributividad con escalares al azar: a G + b G = (a + b) G.
    let mut azar = Azar::con_semilla("grupo");
    for _ in 0..8 {
        let mut al_azar = || {
            let mut b = vec![0u8; c.largo];
            azar.llenar(&mut b);
            c.entero_de_resumen(&b)
        };
        let (a, b) = (al_azar(), al_azar());
        let suma = c.n.sumar(&a, &b);
        let izquierda = c.sumar(&c.doble_mul_publico(&a, &cero, &g), &c.doble_mul_publico(&b, &cero, &g));
        assert!(mismo(c, &izquierda, &c.doble_mul_publico(&suma, &cero, &g)), "a G + b G");
        assert!(mismo(c, &izquierda, &c.doble_mul_publico(&a, &b, &g)), "a G + b Q con Q = G");
    }
}

#[test]
fn leyes_del_grupo() {
    grupo(&P256, &D256);
    grupo(&P384, &D384);
    grupo(&P521, &D521);
}

#[test]
fn bits_de_la_izquierda_en_p521() {
    // 66 bytes son 528 bits y `n` tiene 521: se quedan los 521 de arriba.
    let mut r = [0u8; 70];
    r[65] = 0x80;
    assert_eq!(P521.entero_de_resumen(&r), [1, 0, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(P256.entero_de_resumen(&[1, 2]), [0x0102, 0, 0, 0]);
}

/// RFC 6979, A.2.5 (P-256 con SHA-256), A.2.6 (P-384 con SHA-384) y A.2.7 (P-521 con SHA-512), mensaje `sample`: clave
/// publica y firma. No necesitan CNG.
#[test]
fn vectores_rfc_6979() {
    let casos = [
        (
            Curve::P256,
            HashKind::Sha256,
            "60FED4BA255A9D31C961EB74C6356D68C049B8923B61FA6CE669622E60F29FB6",
            "7903FE1008B8BC99A41AE9E95628BC64F2F1B20C2D7E9F5177A3C294D4462299",
            "EFD48B2AACB6A8FD1140DD9CD45E81D69D2C877B56AAF991C34D0EA84EAF3716",
            "F7CB1C942D657C41D436C7A1B6E29F65F3E900DBB9AFF4064DC4AB2F843ACDA8",
        ),
        (
            Curve::P384,
            HashKind::Sha384,
            "EC3A4E415B4E19A4568618029F427FA5DA9A8BC4AE92E02E06AAE5286B300C64DEF8F0EA9055866064A254515480BC13",
            "8015D9B72D7D57244EA8EF9AC0C621896708A59367F9DFB9F54CA84B3F1C9DB1288B231C3AE0D4FE7344FD2533264720",
            "94EDBB92A5ECB8AAD4736E56C691916B3F88140666CE9FA73D64C4EA95AD133C81A648152E44ACF96E36DD1E80FABE46",
            "99EF4AEB15F178CEA1FE40DB2603138F130E740A19624526203B6351D0A3A94FA329C145786E679E7B82C71A38628AC8",
        ),
        (
            Curve::P521,
            HashKind::Sha512,
            "1894550D0785932E00EAA23B694F213F8C3121F86DC97A04E5A7167DB4E5BCD371123D46E45DB6B5D5370A7F20FB633155D38FFA16D2BD761DCAC474B9A2F5023A4",
            "0493101C962CD4D2FDDF782285E64584139C2F91B47F87FF82354D6630F746A28A0DB25741B5B34A828008B22ACC23F924FAAFBD4D33F81EA66956DFEAA2BFDFCF5",
            "0C328FAFCBD79DD77850370C46325D987CB525569FB63C5D3BC53950E6D4C5F174E25A1EE9017B5D450606ADD152B534931D7D4E8455CC91F9B15BF05EC36E377FA",
            "0617CCE7CF5064806C467F678D3B4080D6F1CC50AF26CA209417308281B68AF282623EAA63E5B5C0723D8B8C37FF0777B1A20F8CCB1DCCC43997F1EE0E44DA4A67A",
        ),
    ];
    for (c, h, ux, uy, r, s) in casos {
        // Big-endian del tamano de la curva (el documento omite los ceros de la izquierda).
        let b = |t: &str| {
            let t = format!("{t:0>width$}", width = 2 * c.size());
            (0..c.size()).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap()).collect::<Vec<u8>>()
        };
        let (x, y, firma) = (b(ux), b(uy), [b(r), b(s)].concat());
        assert!(punto_valido(c, &x, &y), "{c:?}");
        assert!(verificar_ecdsa_publico(c, &x, &y, &h.digest(b"sample"), &firma), "{c:?}");
        assert!(!verificar_ecdsa_publico(c, &x, &y, &h.digest(b"test"), &firma), "{c:?}");
    }
}
