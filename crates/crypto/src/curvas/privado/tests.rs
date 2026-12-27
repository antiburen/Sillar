//! Sin CNG: los vectores de RFC 6979, escalares de borde, rechazo de puntos ajenos y el muestreo. El contraste con CNG y
//! Wycheproof estan en `propio_tests.rs`.

use super::*;
use crate::curvas::{D256, D384, D521, Dominio, punto_valido, verificar_ecdsa_publico};

const CURVAS: [(Curve, &Dominio); 3] = [(Curve::P256, &D256), (Curve::P384, &D384), (Curve::P521, &D521)];

fn hx(t: &str) -> Vec<u8> {
    let t = format!("{}{t}", if t.len() % 2 == 1 { "0" } else { "" });
    (0..t.len() / 2).map(|i| u8::from_str_radix(&t[2 * i..2 * i + 2], 16).unwrap()).collect()
}

/// Una constante del dominio, big-endian del tamano de la curva.
fn constante(c: Curve, t: &str) -> Vec<u8> {
    let b = hx(t);
    let mut out = vec![0; c.size()];
    out[c.size() - b.len()..].copy_from_slice(&b);
    out
}

/// `a - 1` (con `a` impar) o `a + 1` en big-endian.
fn vecino(a: &[u8], sumar: bool) -> Vec<u8> {
    let mut v = a.to_vec();
    for b in v.iter_mut().rev() {
        let (r, acarreo) = if sumar { b.overflowing_add(1) } else { b.overflowing_sub(1) };
        *b = r;
        if !acarreo {
            break;
        }
    }
    v
}

struct Rfc {
    curva: Curve,
    d: &'static str,
    x: &'static str,
    y: &'static str,
    /// `(HMAC y resumen, mensaje, k, r || s)`.
    firmas: &'static [(HashKind, &'static str, &'static str, &'static str)],
}

/// RFC 6979, A.2.5 (P-256), A.2.6 (P-384) y A.2.7 (P-521), mensajes `sample` y `test` con SHA-256, SHA-384 y SHA-512:
/// clave, `k` y firma.
const RFC_6979: &[Rfc] = &[
    Rfc {
        curva: Curve::P256,
        d: "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721",
        x: "60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb6",
        y: "7903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299",
        firmas: &[
            (
                HashKind::Sha256,
                "sample",
                "a6e3c57dd01abe90086538398355dd4c3b17aa873382b0f24d6129493d8aad60",
                "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8",
            ),
            (
                HashKind::Sha256,
                "test",
                "d16b6ae827f17175e040871a1c7ec3500192c4c92677336ec2537acaee0008e0",
                "f1abb023518351cd71d881567b1ea663ed3efcf6c5132b354f28d3b0b7d38367019f4113742a2b14bd25926b49c649155f267e60d3814b4c0cc84250e46f0083",
            ),
            (
                HashKind::Sha384,
                "sample",
                "09f634b188cefd98e7ec88b1aa9852d734d0bc272f7d2a47decc6ebeb375aad4",
                "0eafea039b20e9b42309fb1d89e213057cbf973dc0cfc8f129edddc800ef77194861f0491e6998b9455193e34e7b0d284ddd7149a74b95b9261f13abde940954",
            ),
            (
                HashKind::Sha384,
                "test",
                "16aeffa357260b04b1dd199693960740066c1a8f3e8edd79070aa914d361b3b8",
                "83910e8b48bb0c74244ebdf7f07a1c5413d61472bd941ef3920e623fbccebeb68ddbec54cf8cd5874883841d712142a56a8d0f218f5003cb0296b6b509619f2c",
            ),
            (
                HashKind::Sha512,
                "sample",
                "5fa81c63109badb88c1f367b47da606da28cad69aa22c4fe6ad7df73a7173aa5",
                "8496a60b5e9b47c825488827e0495b0e3fa109ec4568fd3f8d1097678eb97f002362ab1adbe2b8adf9cb9edab740ea6049c028114f2460f96554f61fae3302fe",
            ),
            (
                HashKind::Sha512,
                "test",
                "6915d11632aca3c40d5d51c08daf9c555933819548784480e93499000d9f0b7f",
                "461d93f31b6540894788fd206c07cfa0cc35f46fa3c91816fff1040ad1581a0439af9f15de0db8d97e72719c74820d304ce5226e32dedae67519e840d1194e55",
            ),
        ],
    },
    Rfc {
        curva: Curve::P384,
        d: "6b9d3dad2e1b8c1c05b19875b6659f4de23c3b667bf297ba9aa47740787137d896d5724e4c70a825f872c9ea60d2edf5",
        x: "ec3a4e415b4e19a4568618029f427fa5da9a8bc4ae92e02e06aae5286b300c64def8f0ea9055866064a254515480bc13",
        y: "8015d9b72d7d57244ea8ef9ac0c621896708a59367f9dfb9f54ca84b3f1c9db1288b231c3ae0d4fe7344fd2533264720",
        firmas: &[
            (
                HashKind::Sha256,
                "sample",
                "180ae9f9aec5438a44bc159a1fcb277c7be54fa20e7cf404b490650a8acc414e375572342863c899f9f2edf9747a9b60",
                "21b13d1e013c7fa1392d03c5f99af8b30c570c6f98d4ea8e354b63a21d3daa33bde1e888e63355d92fa2b3c36d8fb2cdf3aa443fb107745bf4bd77cb3891674632068a10ca67e3d45db2266fa7d1feebefdc63eccd1ac42ec0cb8668a4fa0ab0",
            ),
            (
                HashKind::Sha256,
                "test",
                "0cfac37587532347dc3389fdc98286bba8c73807285b184c83e62e26c401c0faa48dd070ba79921a3457abff2d630ad7",
                "6d6defac9ab64dabafe36c6bf510352a4cc27001263638e5b16d9bb51d451559f918eedaf2293be5b475cc8f0188636b2d46f3becbcc523d5f1a1256bf0c9b024d879ba9e838144c8ba6baeb4b53b47d51ab373f9845c0514eefb14024787265",
            ),
            (
                HashKind::Sha384,
                "sample",
                "94ed910d1a099dad3254e9242ae85abde4ba15168eaf0ca87a555fd56d10fbca2907e3e83ba95368623b8c4686915cf9",
                "94edbb92a5ecb8aad4736e56c691916b3f88140666ce9fa73d64c4ea95ad133c81a648152e44acf96e36dd1e80fabe4699ef4aeb15f178cea1fe40db2603138f130e740a19624526203b6351d0a3a94fa329c145786e679e7b82c71a38628ac8",
            ),
            (
                HashKind::Sha384,
                "test",
                "015ee46a5bf88773ed9123a5ab0807962d193719503c527b031b4c2d225092ada71f4a459bc0da98adb95837db8312ea",
                "8203b63d3c853e8d77227fb377bcf7b7b772e97892a80f36ab775d509d7a5feb0542a7f0812998da8f1dd3ca3cf023dbddd0760448d42d8a43af45af836fce4de8be06b485e9b61b827c2f13173923e06a739f040649a667bf3b828246baa5a5",
            ),
            (
                HashKind::Sha512,
                "sample",
                "92fc3c7183a883e24216d1141f1a8976c5b0dd797dfa597e3d7b32198bd35331a4e966532593a52980d0e3aaa5e10ec3",
                "ed0959d5880ab2d869ae7f6c2915c6d60f96507f9cb3e047c0046861da4a799cfe30f35cc900056d7c99cd7882433709512c8cceee3890a84058ce1e22dbc2198f42323ce8aca9135329f03c068e5112dc7cc3ef3446defceb01a45c2667fdd5",
            ),
            (
                HashKind::Sha512,
                "test",
                "3780c4f67cb15518b6acae34c9f83568d2e12e47deab6c50a4e4ee5319d1e8ce0e2cc8a136036dc4b9c00e6888f66b6c",
                "a0d5d090c9980faf3c2ce57b7ae951d31977dd11c775d314af55f76c676447d06fb6495cd21b4b6e340fc236584fb277976984e59b4c77b0e8e4460dca3d9f20e07b9bb1f63beefaf576f6b2e8b224634a2092cd3792e0159ad9cee37659c736",
            ),
        ],
    },
    Rfc {
        curva: Curve::P521,
        d: "00fad06daa62ba3b25d2fb40133da757205de67f5bb0018fee8c86e1b68c7e75caa896eb32f1f47c70855836a6d16fcc1466f6d8fbec67db89ec0c08b0e996b83538",
        x: "01894550d0785932e00eaa23b694f213f8c3121f86dc97a04e5a7167db4e5bcd371123d46e45db6b5d5370a7f20fb633155d38ffa16d2bd761dcac474b9a2f5023a4",
        y: "00493101c962cd4d2fddf782285e64584139c2f91b47f87ff82354d6630f746a28a0db25741b5b34a828008b22acc23f924faafbd4d33f81ea66956dfeaa2bfdfcf5",
        firmas: &[
            (
                HashKind::Sha256,
                "sample",
                "00edf38afcaaecab4383358b34d67c9f2216c8382aaea44a3dad5fdc9c32575761793fef24eb0fc276dfc4f6e3ec476752f043cf01415387470bcbd8678ed2c7e1a0",
                "01511bb4d675114fe266fc4372b87682baecc01d3cc62cf2303c92b3526012659d16876e25c7c1e57648f23b73564d67f61c6f14d527d54972810421e7d87589e1a7004a171143a83163d6df460aaf61522695f207a58b95c0644d87e52aa1a347916e4f7a72930b1bc06dbe22ce3f58264afd23704cbb63b29b931f7de6c9d949a7ecfc",
            ),
            (
                HashKind::Sha256,
                "test",
                "001de74955efaabc4c4f17f8e84d881d1310b5392d7700275f82f145c61e843841af09035bf7a6210f5a431a6a9e81c9323354a9e69135d44ebd2fcaa7731b909258",
                "000e871c4a14f993c6c7369501900c4bc1e9c7b0b4ba44e04868b30b41d8071042eb28c4c250411d0ce08cd197e4188ea4876f279f90b3d8d74a3c76e6f1e4656aa800cd52dbaa33b063c3a6cd8058a1fb0a46a4754b034fcc644766ca14da8ca5ca9fde00e88c1ad60ccba759025299079d7a427ec3cc5b619bfbc828e7769bcd694e86",
            ),
            (
                HashKind::Sha384,
                "sample",
                "01546a108bc23a15d6f21872f7ded661fa8431ddbd922d0dcdb77cc878c8553ffad064c95a920a750ac9137e527390d2d92f153e66196966ea554d9adfcb109c4211",
                "01ea842a0e17d2de4f92c15315c63ddf72685c18195c2bb95e572b9c5136ca4b4b576ad712a52be9730627d16054ba40cc0b8d3ff035b12ae75168397f5d50c6745101f21a3cee066e1961025fb048bd5fe2b7924d0cd797babe0a83b66f1e35eeaf5fde143fa85dc394a7dee766523393784484bdf3e00114a1c857cde1aa203db65d61",
            ),
            (
                HashKind::Sha384,
                "test",
                "01f1fc4a349a7da9a9e116bfdd055dc08e78252ff8e23ac276ac88b1770ae0b5dceb1ed14a4916b769a523ce1e90ba22846af11df8b300c38818f713dadd85de0c88",
                "014bee21a18b6d8b3c93fab08d43e739707953244fdbe924fa926d76669e7ac8c89df62ed8975c2d8397a65a49dcc09f6b0ac62272741924d479354d74ff6075578c0133330865c067a0eaf72362a65e2d7bc4e461e8c8995c3b6226a21bd1aa78f0ed94fe536a0dca35534f0cd1510c41525d163fe9d74d134881e35141ed5e8e95b979",
            ),
            (
                HashKind::Sha512,
                "sample",
                "01dae2ea071f8110dc26882d4d5eae0621a3256fc8847fb9022e2b7d28e6f10198b1574fdd03a9053c08a1854a168aa5a57470ec97dd5ce090124ef52a2f7ecbffd3",
                "00c328fafcbd79dd77850370c46325d987cb525569fb63c5d3bc53950e6d4c5f174e25a1ee9017b5d450606add152b534931d7d4e8455cc91f9b15bf05ec36e377fa00617cce7cf5064806c467f678d3b4080d6f1cc50af26ca209417308281b68af282623eaa63e5b5c0723d8b8c37ff0777b1a20f8ccb1dccc43997f1ee0e44da4a67a",
            ),
            (
                HashKind::Sha512,
                "test",
                "016200813020ec986863bedfc1b121f605c1215645018aea1a7b215a564de9eb1b38a67aa1128b80ce391c4fb71187654aaa3431027bfc7f395766ca988c964dc56d",
                "013e99020abf5cee7525d16b69b229652ab6bdf2affcaef38773b4b7d08725f10cdb93482fdcc54edcee91eca4166b2a7c6265ef0ce2bd7051b7cef945babd47ee6d01fbd0013c674aa79cb39849527916ce301c66ea7ce8b80682786ad60f98f7e78a19ca69eff5c57400e3b3a0ad66ce0978214d13baf4e9ac60752f7b155e2de4dce3",
            ),
        ],
    },
];

/// La variante de RFC 6979, 3.6, con `k' = 00 01 02 ...` (del tamano de la curva), sobre `sample` y las claves de arriba.
/// Del modelo propio; no son vectores del documento.
const CON_DATO_ADICIONAL: &[(Curve, HashKind, &str, &str)] = &[
    (
        Curve::P256,
        HashKind::Sha256,
        "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721",
        "25404cfdb1228f680881e195dae0665f43f988c40cbc4e23927810d7c4635d748f076e7b9ea4bde92fb16b5cf25d0d3656db01a6e19c885b53cb8754f1b819c3",
    ),
    (
        Curve::P384,
        HashKind::Sha384,
        "6b9d3dad2e1b8c1c05b19875b6659f4de23c3b667bf297ba9aa47740787137d896d5724e4c70a825f872c9ea60d2edf5",
        "873f20194967fc57103a8d10b0cdccc083f7466b83145d0432c4c0a684e6c59e10fb0d1cc33546549d0d3ed365c3c08a43ac7519624df9aff7266cbabaab182d92fe201e73e292ebf6df25c7882e5e606e06f19c7c924763bd4037eca3ce3a1e",
    ),
    (
        Curve::P521,
        HashKind::Sha512,
        "00fad06daa62ba3b25d2fb40133da757205de67f5bb0018fee8c86e1b68c7e75caa896eb32f1f47c70855836a6d16fcc1466f6d8fbec67db89ec0c08b0e996b83538",
        "01854d645376fd9da4e275b3a23e624d11ff45e542efea53e40fa762451f121aa2764c872d74168b69ae2941f04e8b7afddfa0328efc0de02602b9001b78785382a801ae9736ba73b796ecc4fcb8527317a4591d818384de2d6c81bb0ab00a74b5e8344b8af97a308a5f69751d65ea696c2ccf5beee54c88a9f60d1e3aaf008b9acc09b0",
    ),
];

/// Los tres primeros candidatos del generador para `sample`: `(resumen, x, bits2octets(h1), T)`. El primero es el `k` del
/// documento; los siguientes, del modelo propio (el paso que sigue a un rechazo).
const CANDIDATOS: &[(HashKind, &str, &str, [&str; 3])] = &[
    (
        HashKind::Sha256,
        "c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721",
        "af2bdbe1aa9b6ec1e2ade1d694f41fc71a831d0268e9891562113d8a62add1bf",
        [
            "a6e3c57dd01abe90086538398355dd4c3b17aa873382b0f24d6129493d8aad60",
            "8e83dc490bc5fc4d5992bd63cd87f254adffcb930f8a8011702a88870f638fdb",
            "7b8dc9ad8ce159abca1b9915fc1470e91d5ad2443b3032557e78f47e180ab702",
        ],
    ),
    (
        HashKind::Sha512,
        "00fad06daa62ba3b25d2fb40133da757205de67f5bb0018fee8c86e1b68c7e75caa896eb32f1f47c70855836a6d16fcc1466f6d8fbec67db89ec0c08b0e996b83538",
        "000039a5e04aaff7455d9850c605364f514c11324ce64016960d23d5dc57d3ffd8f49a739468ab8049bf18eef820cdb1ad6c9015f838556bc7fad4138b23fdf986c7",
        [
            "ed7175038fc0886e134416a6af570310d192b7e4423fdc811715be94737880cc58aba7ee81d4829e0450c2a50b4552d2ba38764beeae704809277a9517bf65ffe9cb",
            "9747c9f01e3c08b0199f46b2e89817c2df302c2d7bc5ccb366efc7f76b5f3c97b693a1a04d87e58bc683d0827e80813e60927c496be723f35fd069c234e438594318",
            "6727c946cb2023787ee92df7872facc353d5a803582589ea829ee7e06658603b2e22a3b335216dfbe8a0e9ddcdb86ed0ee3baad3401a0780db543457c9d51e7adf14",
        ],
    ),
];

/// `2 G`, del modelo propio.
const DOBLE_DE_G: &[(Curve, &str, &str)] = &[
    (Curve::P256, "7cf27b188d034f7e8a52380304b51ac3c08969e277f21b35a60b48fc47669978", "07775510db8ed040293d9ac69f7430dbba7dade63ce982299e04b79d227873d1"),
    (
        Curve::P384,
        "08d999057ba3d2d969260045c55b97f089025959a6f434d651d207d19fb96e9e4fe0e86ebe0e64f85b96a9c75295df61",
        "8e80f1fa5b1b3cedb7bfe8dffd6dba74b275d875bc6cc43e904e505f256ab4255ffd43e94d39e22d61501e700a940e80",
    ),
    (
        Curve::P521,
        "00433c219024277e7e682fcb288148c282747403279b1ccc06352c6e5505d769be97b3b204da6ef55507aa104a3a35c5af41cf2fa364d60fd967f43e3933ba6d783d",
        "00f4bb8cc7f86db26700a7f3eceeeed3f0b5c6b5107c4da97740ab21a29906c42dbbb3e377de9f251f6b93937fa99a3248f4eafcbe95edc0f4f71be356d661f41b02",
    ),
];

#[test]
fn vectores_rfc_6979_de_firma() {
    for v in RFC_6979 {
        let c = v.curva;
        let clave = desde_privada(c, &hx(v.d)).unwrap();
        assert_eq!((&clave.x, &clave.y), (&hx(v.x), &hx(v.y)), "{c:?}: publica");
        for &(h, mensaje, k, firma) in v.firmas {
            let resumen = h.digest(mensaje.as_bytes());
            let propia = con_curva!(c, curva => curva.firmar(&clave.d, &resumen, h, &[]).unwrap());
            assert_eq!(propia, hx(firma), "{c:?} {h:?} {mensaje}");
            // Y con ese `k` puesto a mano.
            let a_mano = con_curva!(c, curva => curva.firmar_con_k(
                &curva.escalar_secreto(&clave.d).unwrap(),
                &curva.entero_de_resumen(&resumen),
                &curva.escalar_secreto(&hx(k)).unwrap(),
            ));
            assert_eq!(a_mano, Some(hx(firma)), "{c:?} {h:?} {mensaje}: k");
        }
    }
}

#[test]
fn nonce_con_dato_adicional() {
    for &(c, h, d, firma) in CON_DATO_ADICIONAL {
        let extra: Vec<u8> = (0..c.size() as u8).collect();
        let propia = con_curva!(c, curva => curva.firmar(&hx(d), &h.digest(b"sample"), h, &extra).unwrap());
        assert_eq!(propia, hx(firma), "{c:?}");
    }
}

#[test]
fn candidatos_tras_un_rechazo() {
    for &(h, x, h1, esperados) in CANDIDATOS {
        let h1 = hx(h1);
        let mut nonces = Nonces::nuevo(h, &hx(x), &h1, &[]);
        for (i, esperado) in esperados.iter().enumerate() {
            let mut t = vec![0; h1.len()];
            nonces.llenar(&mut t);
            assert_eq!(t, hx(esperado), "{h:?} candidato {i}");
            nonces.actualizar(0, &[]);
        }
    }
}

#[test]
fn candidato_a_nonce_fuera_de_rango_se_descarta() {
    for (c, d) in CURVAS {
        let n = constante(c, d.n);
        // Los bytes de `T` cuyos `bits(n)` de la izquierda son `v`: en P-521 sobran 7 bits por la derecha.
        let t = |v: &[u8]| {
            let mut t = v.to_vec();
            if c == Curve::P521 {
                for i in 0..t.len() {
                    t[i] = v[i] << 7 | v.get(i + 1).map_or(0, |x| x >> 1);
                }
            }
            t
        };
        let uno = vecino(&vec![0; c.size()], true);
        let n_menos_1 = vecino(&n, false);
        con_curva!(c, curva => {
            let sale = |b: &[u8]| curva.candidato_a_nonce(b).map(|k| curva.escalar_a_bytes(&k.0).0.clone());
            assert_eq!(sale(&t(&uno)), Some(uno.clone()), "{c:?}: 1");
            assert_eq!(sale(&t(&n_menos_1)), Some(n_menos_1.clone()), "{c:?}: n - 1");
            for mal in [vec![0; c.size()], t(&n), t(&vecino(&n, true)), vec![0xff; c.size()]] {
                assert_eq!(sale(&mal), None, "{c:?} {mal:02x?}");
            }
        });
    }
}

#[test]
fn escalares_de_borde() {
    for (c, d) in CURVAS {
        let (gx, gy, p, n) = (constante(c, d.gx), constante(c, d.gy), constante(c, d.p), constante(c, d.n));
        let uno = vecino(&vec![0; c.size()], true);
        let dos = vecino(&uno, true);
        let n_menos_1 = vecino(&n, false);
        // 1 G = G, (n - 1) G = -G = (x, p - y) y 2 G.
        let menos_gy = {
            let mut a = vec![0u64; c.size().div_ceil(8)];
            let mut b = a.clone();
            num::de_bytes(&mut a, &p);
            num::de_bytes(&mut b, &gy);
            num::restar(&mut a, &b);
            let mut out = vec![0; c.size()];
            num::a_bytes(&a, &mut out);
            out
        };
        let publica = |d: &[u8]| desde_privada(c, d).map(|k| (k.x.clone(), k.y.clone()));
        assert_eq!(publica(&uno).unwrap(), (gx.clone(), gy.clone()), "{c:?}: 1");
        assert_eq!(publica(&n_menos_1).unwrap(), (gx.clone(), menos_gy), "{c:?}: n - 1");
        let &(_, x2, y2) = DOBLE_DE_G.iter().find(|v| v.0 == c).unwrap();
        assert_eq!(publica(&dos).unwrap(), (hx(x2), hx(y2)), "{c:?}: 2");
        // Firmar y acordar con los bordes.
        for d in [&uno, &dos, &n_menos_1] {
            let clave = desde_privada(c, d).unwrap();
            let firma = firmar_ecdsa(c, &clave, &[7; 32]).unwrap();
            assert!(verificar_ecdsa_publico(c, &clave.x, &clave.y, &[7; 32], &firma), "{c:?}");
            assert_eq!(ecdh(c, &clave, &gx, &gy).unwrap().0, clave.x, "{c:?}: d G");
        }
        // 0, n, n + 1, todo unos y longitudes que no son.
        let malos = [vec![0; c.size()], n.clone(), vecino(&n, true), vec![0xff; c.size()], vec![], uno[1..].to_vec(), [&[0], &uno[..]].concat()];
        let buena = desde_privada(c, &uno).unwrap();
        for d in malos {
            assert!(desde_privada(c, &d).is_err(), "{c:?} {d:02x?}");
            let mala = EcPrivate { d, x: buena.x.clone(), y: buena.y.clone() };
            assert!(ecdh(c, &mala, &gx, &gy).is_err(), "{c:?}");
            assert!(firmar_ecdsa(c, &mala, &[7; 32]).is_err(), "{c:?}");
        }
    }
}

#[test]
fn ecdh_valida_el_punto_ajeno() {
    for (c, d) in CURVAS {
        let (a, b) = (generar(c).unwrap(), generar(c).unwrap());
        assert_eq!(ecdh(c, &a, &b.x, &b.y).unwrap().0, ecdh(c, &b, &a.x, &a.y).unwrap().0, "{c:?}");
        let cero = vec![0; c.size()];
        let p = constante(c, d.p);
        let torcido = vecino(&b.y, true);
        assert!(!punto_valido(c, &b.x, &torcido));
        for (x, y) in [(&cero, &cero), (&b.x, &torcido), (&b.y, &b.x), (&p, &b.y), (&b.x, &p), (&vec![0xff; c.size()], &b.y)] {
            assert!(ecdh(c, &a, x, y).is_err(), "{c:?} x={x:02x?} y={y:02x?}");
        }
        assert!(ecdh(c, &a, &b.x[1..], &b.y).is_err() && ecdh(c, &a, &b.x, &[]).is_err(), "{c:?}: longitudes");
    }
}

#[test]
fn firmas_con_azar() {
    for (c, _) in CURVAS {
        let clave = generar(c).unwrap();
        assert!(punto_valido(c, &clave.x, &clave.y) && clave.d.len() == c.size());
        for largo in [1, 20, 32, 48, 64, 66, 100] {
            let resumen = vec![0x5a; largo];
            let a = firmar_ecdsa(c, &clave, &resumen).unwrap();
            let b = firmar_ecdsa(c, &clave, &resumen).unwrap();
            // Mismo mensaje y misma clave: el azar da otro nonce.
            assert_ne!(a[..c.size()], b[..c.size()], "{c:?}: nonce repetido");
            for firma in [a, b] {
                assert!(verificar_ecdsa_publico(c, &clave.x, &clave.y, &resumen, &firma), "{c:?} {largo}");
            }
        }
        assert!(firmar_ecdsa(c, &clave, &[]).is_err(), "{c:?}: resumen vacio");
    }
}

#[test]
fn s_cero_no_es_una_firma() {
    for (c, _) in CURVAS {
        con_curva!(c, curva => {
            let mut dos = vec![0; c.size()];
            dos[c.size() - 1] = 2;
            let (d, k) = (curva.escalar_secreto(&dos).unwrap(), curva.escalar_secreto(&dos).unwrap());
            // Con `e = -r d` sale `s = 0`.
            let x = curva.a_afin(&curva.multiplicar(&k, &curva.tabla_g)).unwrap().0;
            let n = &curva.n;
            let r = n.reducir_una(x.0);
            let rd = n.mul(&n.entrar(&r), &d.0);
            let e = n.restar(&n.cero(), &rd);
            assert!(curva.firmar_con_k(&d, &e, &k).is_none(), "{c:?}");
            assert!(curva.firmar_con_k(&d, &rd, &k).is_some(), "{c:?}");
        });
    }
}

#[test]
fn el_producto_escalar_es_el_de_verificar() {
    let mut azar = crate::propio_tests::Azar::con_semilla("escalar");
    for (c, _) in CURVAS {
        con_curva!(c, curva => {
            let g = curva.tabla_g[1].clone();
            let q = curva.sumar(&curva.doblar(&g), &g);
            let cero = curva.n.cero();
            for _ in 0..16 {
                let mut b = vec![0; c.size()];
                azar.llenar(&mut b);
                let k = Escalar(curva.entero_de_resumen(&b));
                let propio = curva.a_afin(&curva.multiplicar(&k, &curva.tabla(&q)));
                let otro = curva.a_afin(&curva.doble_mul_publico(&cero, &k.0, &q));
                assert_eq!(propio.map(|(x, y)| (x.0, y.0)), otro.map(|(x, y)| (x.0, y.0)), "{c:?} k={b:02x?}");
            }
            // 0 Q es el infinito.
            assert!(curva.a_afin(&curva.multiplicar(&Escalar(cero), &curva.tabla(&q))).is_none());
        });
    }
}

#[test]
fn muestreo_por_rechazo() {
    for (c, d) in CURVAS {
        let n = constante(c, d.n);
        let n_menos_1 = vecino(&n, false);
        // Candidatos de una lista; la fuente cuenta cuantas veces se la llama.
        let sacar = |candidatos: &[Vec<u8>]| {
            let mut veces = 0;
            let mut fuente = |b: &mut [u8]| {
                b.copy_from_slice(&candidatos[veces.min(candidatos.len() - 1)]);
                veces += 1;
                Ok(())
            };
            let r = con_curva!(c, curva => curva.generar_escalar(&mut fuente).map(|k| curva.escalar_a_bytes(&k.0).0.clone()));
            (r, veces)
        };
        let (unos, cero) = (vec![0xff; c.size()], vec![0; c.size()]);
        let uno = vecino(&cero, true);
        // Todo unos (mayor que `n`) y `n - 1` se rechazan; cero da 1.
        let (d_, veces) = sacar(&[unos.clone(), n_menos_1.clone(), cero.clone()]);
        assert_eq!((d_.unwrap(), veces), (uno.clone(), 3), "{c:?}");
        // El mayor candidato que vale, `n - 2`, da `n - 1`. En P-521 sobran 7 bits del byte alto: se quitan.
        let mut con_sobra = vecino(&n_menos_1, false);
        if c == Curve::P521 {
            con_sobra[0] |= 0xfe;
        }
        assert_eq!(sacar(&[con_sobra]).0.unwrap(), n_menos_1, "{c:?}");
        // Una fuente mala no cuelga ni da una clave.
        let (r, veces) = sacar(&[unos]);
        assert!(r.is_err() && veces == INTENTOS, "{c:?}");
        // El fallo de la fuente llega tal cual.
        let mut fallo = |_: &mut [u8]| Err(Error::Operation("no hay azar"));
        let r = con_curva!(c, curva => curva.generar_escalar(&mut fallo).err());
        assert_eq!(r, Some(Error::Operation("no hay azar")), "{c:?}");
    }
}
