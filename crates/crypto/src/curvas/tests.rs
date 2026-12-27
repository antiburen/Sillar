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
    let (o, g) = (c.infinito(), c.tabla_g[1].clone());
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

// Vectores fijos de casos limite, sin CNG ni Wycheproof. Salen de un modelo propio (aritmetica afin sencilla), no son
// datos de terceros: se elige el punto `R`, `r` y `s`, y la clave es `Q = r^-1 (s R - e G)`.

/// Por curva, `(x, y, r || s, vale)`; el resumen es SHA-256 de `x`.
type Casos = &'static [(Curve, &'static [(&'static str, &'static str, &'static str, bool)])];

const CASOS: Casos = &[
    (
        Curve::P256,
        &[
            // x(R) >= n: r = x - n.
            (
                "d7f04bd0814c4b269eedf315194bd8e66870a94f090aa40610b8bff59d15e66c",
                "9f1fcfbeb61955933a62bec8ae87ac45a4fa2522868a68a8a835dff970f536ab",
                "00000000000000000000000000000000000000000000000000000000000000030000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                true,
            ),
            // la misma con r + n (= x), que no es menor que n.
            (
                "d7f04bd0814c4b269eedf315194bd8e66870a94f090aa40610b8bff59d15e66c",
                "9f1fcfbeb61955933a62bec8ae87ac45a4fa2522868a68a8a835dff970f536ab",
                "ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc6325540000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // r + n >= p, que modulo p cae en x(R).
            (
                "dd816432b98e723d00d9c38d30d22ba92bd7cef0c65948c03e3e65b48e7f952d",
                "7a8fa4d0446900c813aa7c53934f06073475265c506f8228d26e0ac032ac0ed4",
                "000000000000000000000000000000004319055358e8617b0c46353d039cdab30000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // r + n desborda y lo que queda es x(R).
            (
                "cdf5a51df15aa70ade305fb649e2fcc3d43afe7c13da9fd4dcf7e689efe0b34e",
                "f4e5d8936fe0782a9a831b1f31e7b209d835af5e6b557f0f0d827b8e85b33424",
                "00000000ffffffff00000000000000004319055258e8617b0c46353d039cdab40000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // u1 G + u2 Q es el infinito.
            (
                "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296",
                "4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5",
                "d28ee9bc48d94fbcfe9d83560453cd09f493eafc16dad9a9f19443ab6a48dcd00000000000000000000000000000000000000000000000000000000000000005",
                false,
            ),
            // s pequena.
            (
                "6deef034c4621173497e02b858534497e8a2111dff03c78d04c561675de2d767",
                "d33965aa9bca9d4fb8a62534b0b88141c66788cc653309d46fc17b22d575f589",
                "088bb9ff22ab291a74c86fc677ba897baadee370cc6129b82d170ba3fc26415c0000000000000000000000000000000000000000000000000000000000000007",
                true,
            ),
            // la misma con s + n, que no es menor que n.
            (
                "6deef034c4621173497e02b858534497e8a2111dff03c78d04c561675de2d767",
                "d33965aa9bca9d4fb8a62534b0b88141c66788cc653309d46fc17b22d575f589",
                "088bb9ff22ab291a74c86fc677ba897baadee370cc6129b82d170ba3fc26415cffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632558",
                false,
            ),
            // r = 0.
            (
                "6deef034c4621173497e02b858534497e8a2111dff03c78d04c561675de2d767",
                "d33965aa9bca9d4fb8a62534b0b88141c66788cc653309d46fc17b22d575f589",
                "00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007",
                false,
            ),
            // s = 0.
            (
                "6deef034c4621173497e02b858534497e8a2111dff03c78d04c561675de2d767",
                "d33965aa9bca9d4fb8a62534b0b88141c66788cc653309d46fc17b22d575f589",
                "088bb9ff22ab291a74c86fc677ba897baadee370cc6129b82d170ba3fc26415c0000000000000000000000000000000000000000000000000000000000000000",
                false,
            ),
            // s = n.
            (
                "6deef034c4621173497e02b858534497e8a2111dff03c78d04c561675de2d767",
                "d33965aa9bca9d4fb8a62534b0b88141c66788cc653309d46fc17b22d575f589",
                "088bb9ff22ab291a74c86fc677ba897baadee370cc6129b82d170ba3fc26415cffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551",
                false,
            ),
        ],
    ),
    (
        Curve::P384,
        &[
            // x(R) >= n: r = x - n.
            (
                "92b88502df84eddbfa91b303911e1ad22c49240fe30674d97822dd56ce1ff1c2f0f7a47576ac3f8a28136d7e039efce1",
                "ee8969026be3591dc51e3fd6dd68ca9965c7f552aeac022e5aeeaa46657fe1593502c7c9dd09b43881aff6812188a459",
                "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                true,
            ),
            // la misma con r + n (= x), que no es menor que n.
            (
                "92b88502df84eddbfa91b303911e1ad22c49240fe30674d97822dd56ce1ff1c2f0f7a47576ac3f8a28136d7e039efce1",
                "ee8969026be3591dc51e3fd6dd68ca9965c7f552aeac022e5aeeaa46657fe1593502c7c9dd09b43881aff6812188a459",
                "ffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52975000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // r + n >= p, que modulo p cae en x(R).
            (
                "ad484c03ee14f48bfc915035ee16ff1d4b8d392d6f6b5de12c4dddf0baf226eb3c94d0d049d8917aa52a295130f61b5e",
                "4f0af0853e08a231d229ac3c5be972c0e2728448d3093416e9de026c0c121d992bc68c2e629a6e2b5afae8ce7f0c9e29",
                "000000000000000000000000000000000000000000000000389cb27e0bc8d21fa7e5f24cb74f58851313e696333ad68e000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // r + n desborda y lo que queda es x(R).
            (
                "e361f3a4437257101d8863a6ba5c9dc393b512bbaa5ff33ec815bf0160dae59dc6a17f3b1f046f025513e11da3dc6251",
                "22f577728d9f11fca4b44c5983c90337e895a83d9e30670e3aea378236d00392a47bf4eb5ea86b0229b0c274acf42135",
                "000000000000000000000000000000000000000000000000389cb27e0bc8d220a7e5f24db74f58851313e695333ad68f000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // u1 G + u2 Q es el infinito.
            (
                "aa87ca22be8b05378eb1c71ef320ad746e1d3b628ba79b9859f741e082542a385502f25dbf55296c3a545e3872760ab7",
                "3617de4a96262c6f5d9e98bf9292dc29f8f41dbd289a147ce9da3113b5f0b8c00a60b1ce1d7e819d7a431d7c90ea0e5f",
                "ffffffffffffffffffffffffffffffffd28ee9bd48d94fbbc600d0d7f88afae98fc6fe00b873e29feac692533aaae0f2000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000005",
                false,
            ),
            // s pequena.
            (
                "791e9f248ecbd94e4bb9d9c5149296e2cba62767fe4a6ae32f81207c71e5687ca4e632a69fdc27c780c4b90ca227a8a5",
                "8506947856f0b96cdff92983c1b9ac0d398ce8ce016bdf82242f6993c3d246626ca753bd0f1e8a0d4c74af25c45c23a1",
                "7ae9e1db1160794c70c1ef071be5191f6c66240f4608fbe8a44ecd36c3ed5db97500f2e4d84e3fb45850fd6f4303302b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007",
                true,
            ),
            // la misma con s + n, que no es menor que n.
            (
                "791e9f248ecbd94e4bb9d9c5149296e2cba62767fe4a6ae32f81207c71e5687ca4e632a69fdc27c780c4b90ca227a8a5",
                "8506947856f0b96cdff92983c1b9ac0d398ce8ce016bdf82242f6993c3d246626ca753bd0f1e8a0d4c74af25c45c23a1",
                "7ae9e1db1160794c70c1ef071be5191f6c66240f4608fbe8a44ecd36c3ed5db97500f2e4d84e3fb45850fd6f4303302bffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc5297a",
                false,
            ),
            // r = 0.
            (
                "791e9f248ecbd94e4bb9d9c5149296e2cba62767fe4a6ae32f81207c71e5687ca4e632a69fdc27c780c4b90ca227a8a5",
                "8506947856f0b96cdff92983c1b9ac0d398ce8ce016bdf82242f6993c3d246626ca753bd0f1e8a0d4c74af25c45c23a1",
                "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007",
                false,
            ),
            // s = 0.
            (
                "791e9f248ecbd94e4bb9d9c5149296e2cba62767fe4a6ae32f81207c71e5687ca4e632a69fdc27c780c4b90ca227a8a5",
                "8506947856f0b96cdff92983c1b9ac0d398ce8ce016bdf82242f6993c3d246626ca753bd0f1e8a0d4c74af25c45c23a1",
                "7ae9e1db1160794c70c1ef071be5191f6c66240f4608fbe8a44ecd36c3ed5db97500f2e4d84e3fb45850fd6f4303302b000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
                false,
            ),
            // s = n.
            (
                "791e9f248ecbd94e4bb9d9c5149296e2cba62767fe4a6ae32f81207c71e5687ca4e632a69fdc27c780c4b90ca227a8a5",
                "8506947856f0b96cdff92983c1b9ac0d398ce8ce016bdf82242f6993c3d246626ca753bd0f1e8a0d4c74af25c45c23a1",
                "7ae9e1db1160794c70c1ef071be5191f6c66240f4608fbe8a44ecd36c3ed5db97500f2e4d84e3fb45850fd6f4303302bffffffffffffffffffffffffffffffffffffffffffffffffc7634d81f4372ddf581a0db248b0a77aecec196accc52973",
                false,
            ),
        ],
    ),
    (
        Curve::P521,
        &[
            // x(R) >= n: r = x - n.
            (
                "00731c5f202a6c4639f41d83308e1dd53e09de8e427fd291b739c47dfc5fe47024a97c0449d852cf2e2dc417c278b0227eff3d9d023b1bf57ec4006bc7e86bd0b6a0",
                "01e396029ee5bd56cec3886b94b41cca5735a81aac79df4d3c4065ac4a37e6f208b8d55ba80b41cf12244321fe70cbcde83f21f8a2e71b37608f9fcbb4c7f8ddb9ca",
                "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                true,
            ),
            // la misma con r + n (= x), que no es menor que n.
            (
                "00731c5f202a6c4639f41d83308e1dd53e09de8e427fd291b739c47dfc5fe47024a97c0449d852cf2e2dc417c278b0227eff3d9d023b1bf57ec4006bc7e86bd0b6a0",
                "01e396029ee5bd56cec3886b94b41cca5735a81aac79df4d3c4065ac4a37e6f208b8d55ba80b41cf12244321fe70cbcde83f21f8a2e71b37608f9fcbb4c7f8ddb9ca",
                "01fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e9138640a000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // r + n >= p, que modulo p cae en x(R).
            (
                "01bf0b6108ce331795f3c94894a61d4af6cacb41778cb4c48b20226265fe050063a34dd769e2d9d5458d6b6a1271a10a2e29859d87be08212140007f3ef0d03040b8",
                "00015a906041b815cf3554d5699eb82b0c0b1859a18381fd10d64f3eefc935c458374d727599448c8950139f0ce1aa68ef5bc8ff4ecb556987f321eb0886a0e75e75",
                "00000000000000000000000000000000000000000000000000000000000000000005ae79787c40d069948033feb708f65a2fc44a36477663b851449048e16ec79bf7000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000003529ac40ecd9cc4a",
                false,
            ),
            // u1 G + u2 Q es el infinito.
            (
                "00c6858e06b70404e9cd9e3ecb662395b4429c648139053fb521f828af606b4d3dbaa14b5e77efe75928fe1dc127a2ffa8de3348b3c1856a429bf97e7e31c2e5bd66",
                "011839296a789a3bc0045c8a5fb42c7d1bd998f54449579b446817afbd17273e662c97ee72995ef42640c550b9013fad0761353c7086a272c24088be94769fd16650",
                "01fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa241571410808e6277e69849efb5d72da7362ba06f95f82d3b94a3006ff1e1b88000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000005",
                false,
            ),
            // s pequena.
            (
                "0083156e0beda31cd0b42841ca83d61a2a05b46c0b886a1c82fb0008c3eaa7e442a2381efe10e9097860a957f726cfb75bc2fddb6a6abb9f3be8f9f9a439ed7c387f",
                "00e02f99032894763fe5dced08b5603d4eb57b5f3bd1015d2901bb9adac440b0dfed0ef0eafae10e98c8855aec86318f19fb69902e2608e7dd6918e0717b531d6d00",
                "005d22e725842cf107642cda652506a58add24336f5e7df89ed58646e847f299df9089a2c6c84df0b0ce504c32899885eeb137972d21d3fc7b60d4c40c899b1cb919000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007",
                true,
            ),
            // la misma con s + n, que no es menor que n.
            (
                "0083156e0beda31cd0b42841ca83d61a2a05b46c0b886a1c82fb0008c3eaa7e442a2381efe10e9097860a957f726cfb75bc2fddb6a6abb9f3be8f9f9a439ed7c387f",
                "00e02f99032894763fe5dced08b5603d4eb57b5f3bd1015d2901bb9adac440b0dfed0ef0eafae10e98c8855aec86318f19fb69902e2608e7dd6918e0717b531d6d00",
                "005d22e725842cf107642cda652506a58add24336f5e7df89ed58646e847f299df9089a2c6c84df0b0ce504c32899885eeb137972d21d3fc7b60d4c40c899b1cb91901fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e91386410",
                false,
            ),
            // r = 0.
            (
                "0083156e0beda31cd0b42841ca83d61a2a05b46c0b886a1c82fb0008c3eaa7e442a2381efe10e9097860a957f726cfb75bc2fddb6a6abb9f3be8f9f9a439ed7c387f",
                "00e02f99032894763fe5dced08b5603d4eb57b5f3bd1015d2901bb9adac440b0dfed0ef0eafae10e98c8855aec86318f19fb69902e2608e7dd6918e0717b531d6d00",
                "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000007",
                false,
            ),
            // s = 0.
            (
                "0083156e0beda31cd0b42841ca83d61a2a05b46c0b886a1c82fb0008c3eaa7e442a2381efe10e9097860a957f726cfb75bc2fddb6a6abb9f3be8f9f9a439ed7c387f",
                "00e02f99032894763fe5dced08b5603d4eb57b5f3bd1015d2901bb9adac440b0dfed0ef0eafae10e98c8855aec86318f19fb69902e2608e7dd6918e0717b531d6d00",
                "005d22e725842cf107642cda652506a58add24336f5e7df89ed58646e847f299df9089a2c6c84df0b0ce504c32899885eeb137972d21d3fc7b60d4c40c899b1cb919000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
                false,
            ),
            // s = n.
            (
                "0083156e0beda31cd0b42841ca83d61a2a05b46c0b886a1c82fb0008c3eaa7e442a2381efe10e9097860a957f726cfb75bc2fddb6a6abb9f3be8f9f9a439ed7c387f",
                "00e02f99032894763fe5dced08b5603d4eb57b5f3bd1015d2901bb9adac440b0dfed0ef0eafae10e98c8855aec86318f19fb69902e2608e7dd6918e0717b531d6d00",
                "005d22e725842cf107642cda652506a58add24336f5e7df89ed58646e847f299df9089a2c6c84df0b0ce504c32899885eeb137972d21d3fc7b60d4c40c899b1cb91901fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffa51868783bf2f966b7fcc0148f709a5d03bb5c9b8899c47aebb6fb71e91386409",
                false,
            ),
        ],
    ),
];

/// Por curva: un punto de `x` pequena, otro de `y` pequena, y esas coordenadas pequenas mas `p`.
type Coordenadas = &'static [(Curve, (&'static str, &'static str), (&'static str, &'static str), (&'static str, &'static str))];

const COORDENADAS: Coordenadas = &[
    // P256: un punto con x pequena y otro con y pequena.
    (
        Curve::P256,
        ("0000000000000000000000000000000000000000000000000000000000000005", "459243b9aa581806fe913bce99817ade11ca503c64d9a3c533415c083248fbcc"),
        ("d7325d7646cd60d80a92738ceb345f844cffaf35841022cab176f692de8de1d7", "0000000000000000000000000000000000000000000000000000000000000005"),
        ("ffffffff00000001000000000000000000000001000000000000000000000004", "ffffffff00000001000000000000000000000001000000000000000000000004"),
    ),
    // P384: un punto con x pequena y otro con y pequena.
    (
        Curve::P384,
        (
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000002",
            "8cdeadbbd04911a3c1931e26df3fa6439dca9c7eb286fbd46fc319f0e2bb780232baf57825fc0c1912ada2fefe84024c",
        ),
        (
            "2261b2bf605c22f2f3aef6338719b2c486388ad5240719a5257315969ef01ba27f0a104c89704773a81fdabee6ab5c78",
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001",
        ),
        (
            "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff000000000000000100000001",
            "fffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffeffffffff000000000000000100000000",
        ),
    ),
    // P521: un punto con x pequena y otro con y pequena.
    (
        Curve::P521,
        (
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001",
            "0010e59be93c4f269c0269c79e2afd65d6aeaa9b701eacc194fb3ee03df47849bf550ec636ebee0ddd4a16f1cd9406605af38f584567770e3f272d688c832e843564",
        ),
        (
            "00d9cb7a32dab342f863edb340f3ea61ddf833e755ce66bb1a918a42714ba05bcdf4ff10994f616a9d80cd0b48b326e3a8a2a8f5634d824875b6e71fb7cddd7b5018",
            "000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000001",
        ),
        (
            "020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
            "020000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000",
        ),
    ),
];

/// `7 G` y la firma `r = s = x(Q) mod n`, que solo vale si `e` es cero.
const RESUMEN_CERO: &[(Curve, &str, &str, &str)] = &[
    (
        Curve::P256,
        "8e533b6fa0bf7b4625bb30667c01fb607ef9f8b8a80fef5b300628703187b2a3",
        "73eb1dbde03318366d069f83a6f5900053c73633cb041b21c55e1a86c1f400b4",
        "8e533b6fa0bf7b4625bb30667c01fb607ef9f8b8a80fef5b300628703187b2a38e533b6fa0bf7b4625bb30667c01fb607ef9f8b8a80fef5b300628703187b2a3",
    ),
    (
        Curve::P384,
        "283c1d7365ce4788f29f8ebf234edffead6fe997fbea5ffa2d58cc9dfa7b1c508b05526f55b9ebb2040f05b48fb6d0e1",
        "9475c99061e41b88ba52efdb8c1690471a61d867ed799729d9c92cd01dbd225630d84ede32a78f9e64664cdac512ef8c",
        "283c1d7365ce4788f29f8ebf234edffead6fe997fbea5ffa2d58cc9dfa7b1c508b05526f55b9ebb2040f05b48fb6d0e1283c1d7365ce4788f29f8ebf234edffead6fe997fbea5ffa2d58cc9dfa7b1c508b05526f55b9ebb2040f05b48fb6d0e1",
    ),
    (
        Curve::P521,
        "0056d5d1d99d5b7f6346eeb65fda0b073a0c5f22e0e8f5483228f018d2c2f7114c5d8c308d0abfc698d8c9a6df30dce3bbc46f953f50fdc2619a01cead882816ecd4",
        "003d2d1b7d9baaa2a110d1d8317a39d68478b5c582d02824f0dd71dbd98a26cbde556bd0f293cdec9e2b9523a34591ce1a5f9e76712a5ddefc7b5c6b8bc90525251b",
        "0056d5d1d99d5b7f6346eeb65fda0b073a0c5f22e0e8f5483228f018d2c2f7114c5d8c308d0abfc698d8c9a6df30dce3bbc46f953f50fdc2619a01cead882816ecd40056d5d1d99d5b7f6346eeb65fda0b073a0c5f22e0e8f5483228f018d2c2f7114c5d8c308d0abfc698d8c9a6df30dce3bbc46f953f50fdc2619a01cead882816ecd4",
    ),
];

fn hx(t: &str) -> Vec<u8> {
    (0..t.len() / 2).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap()).collect()
}

#[test]
fn fijo_ecdsa_en_los_bordes() {
    let resumen = HashKind::Sha256.digest(b"x");
    for &(c, casos) in CASOS {
        for (i, &(x, y, firma, vale)) in casos.iter().enumerate() {
            assert_eq!(verificar_ecdsa_publico(c, &hx(x), &hx(y), &resumen, &hx(firma)), vale, "{c:?} caso {i}");
        }
    }
}

#[test]
fn fijo_coordenadas_menores_que_p() {
    for &(c, (x, y), (x2, y2), (x_mas_p, y_mas_p)) in COORDENADAS {
        assert!(punto_valido(c, &hx(x), &hx(y)), "{c:?}");
        assert!(punto_valido(c, &hx(x2), &hx(y2)), "{c:?}");
        // Las dos son el mismo punto modulo `p`, pero no son coordenadas.
        assert!(!punto_valido(c, &hx(x_mas_p), &hx(y)), "{c:?}: x + p");
        assert!(!punto_valido(c, &hx(x2), &hx(y_mas_p)), "{c:?}: y + p");
    }
}

fn limites_de_escalar<const N: usize>(c: &Curva<N>) {
    let bytes = |v: &[u64; N]| {
        let mut b = vec![0u8; c.largo];
        num::a_bytes(v, &mut b);
        b
    };
    let n = *c.n.m();
    let mut uno = [0u64; N];
    uno[0] = 1;
    let (mut antes, mut despues) = (n, n);
    num::restar(&mut antes, &uno);
    num::sumar(&mut despues, &uno);
    assert!(c.escalar(&bytes(&uno)).is_some() && c.escalar(&bytes(&antes)).is_some());
    for mal in [bytes(&[0; N]), bytes(&n), bytes(&despues), vec![0xff; c.largo]] {
        assert!(c.escalar(&mal).is_none(), "{mal:02x?}");
    }
}

#[test]
fn fijo_r_y_s_entre_1_y_n_menos_1() {
    limites_de_escalar(&P256);
    limites_de_escalar(&P384);
    limites_de_escalar(&P521);
}

#[test]
fn fijo_resumen_vacio() {
    for &(c, x, y, firma) in RESUMEN_CERO {
        let (x, y, firma) = (hx(x), hx(y), hx(firma));
        // Con un resumen de ceros la firma vale (es ECDSA): el caso esta bien construido.
        assert!(verificar_ecdsa_publico(c, &x, &y, &[0; 32], &firma), "{c:?}");
        assert!(!verificar_ecdsa_publico(c, &x, &y, &[], &firma), "{c:?}: resumen vacio");
    }
}
