//! Lo que queda de una clave privada en la memoria del proceso despues de soltarla: se busca en `/proc/self/mem` un
//! trozo de cada secreto. Las claves (una por prueba, para que no se crucen) y el texto cifrado salen de un modelo
//! propio. Solo en Linux: `cargo test -p sillar-crypto --release --test borrado_memoria`.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::{Mutex, MutexGuard};

use sillar_crypto::{Alg, Format, Jwk, Key, KeyData, Normalized, Usage, Usages, Value, decrypt, export_key, import_key, sign, wipe};

/// Lo que se busca se guarda sumado (XOR) a esto, para no encontrar la propia aguja.
const TAPA: u8 = 0xa5;

/// Una prueba cada vez: las otras reutilizarian los huecos soltados.
static TURNO: Mutex<()> = Mutex::new(());

fn turno() -> MutexGuard<'static, ()> {
    TURNO.lock().unwrap_or_else(|e| e.into_inner())
}

fn nibble(c: u8) -> u8 {
    if c <= b'9' { c - b'0' } else { c - b'a' + 10 }
}

/// Los bytes del hexadecimal `t`, en una caja del tamano justo.
fn hx(t: &str) -> Vec<u8> {
    let mut v = Vec::with_capacity(t.len() / 2);
    v.extend(t.as_bytes().chunks(2).map(|p| nibble(p[0]) << 4 | nibble(p[1])));
    v
}

/// 24 bytes de dentro del secreto `t` (hexadecimal), tapados.
fn aguja(t: &str) -> Vec<u8> {
    let desde = t.len() / 8 * 2;
    t.as_bytes()[desde..desde + 48].chunks(2).map(|p| (nibble(p[0]) << 4 | nibble(p[1])) ^ TAPA).collect()
}

/// Cuantas veces esta la aguja en la memoria escribible del proceso (pilas y monticulo, vivos o soltados).
fn apariciones(tapada: &[u8]) -> usize {
    let mapas = std::fs::read_to_string("/proc/self/maps").unwrap();
    let memoria = File::open("/proc/self/mem").unwrap();
    let mut b = vec![0u8; 1 << 20];
    let (mia, fin_mia) = (b.as_ptr() as u64, b.as_ptr() as u64 + b.len() as u64);
    let mut total = 0;
    for linea in mapas.lines() {
        let mut campos = linea.split_whitespace();
        let (Some(rango), Some(permisos)) = (campos.next(), campos.next()) else { continue };
        if !permisos.starts_with("rw") {
            continue;
        }
        let (ini, fin) = rango.split_once('-').unwrap();
        let (mut en, fin) = (u64::from_str_radix(ini, 16).unwrap(), u64::from_str_radix(fin, 16).unwrap());
        while en < fin {
            // El propio bufer no se mira.
            if en >= mia && en < fin_mia {
                en = fin_mia;
                continue;
            }
            let tope = if en < mia { fin.min(mia) } else { fin };
            let n = (tope - en).min(b.len() as u64) as usize;
            let Ok(leido) = memoria.read_at(&mut b[..n], en) else { break };
            b[..leido].iter_mut().for_each(|x| *x ^= TAPA);
            total += b[..leido].windows(tapada.len()).filter(|w| *w == tapada).count();
            if leido < n || en + leido as u64 >= tope {
                en += leido.max(1) as u64;
            } else {
                en += (leido + 1 - tapada.len()) as u64;
            }
        }
    }
    b.fill(0);
    total
}

/// Falla si queda algun trozo de `d`, `p` o `dp`.
fn sin_restos(secretos: (&str, &str, &str), tras: &str) {
    let quedan = [secretos.0, secretos.1, secretos.2].map(|s| apariciones(&aguja(s)));
    assert_eq!(quedan, [0; 3], "copias de [d, p, dp] tras {tras}");
}

/// Huecos de muchos tamanos entre bloques vivos: un `Vec` que crezca no cabe en su sitio y ha de mudarse (si no, segun
/// el hilo, el asignador lo alarga donde esta y la prueba no veria nada). Devuelve los bloques que se quedan.
fn fragmentar() -> Vec<Vec<u8>> {
    let (mut huecos, mut vivos) = (Vec::new(), Vec::new());
    for largo in (1..256).map(|i| 16 * i) {
        for _ in 0..4 {
            huecos.push(Vec::<u8>::with_capacity(largo));
            vivos.push(Vec::<u8>::with_capacity(largo));
        }
    }
    drop(huecos);
    vivos
}

fn algoritmo(alg: Alg) -> Normalized {
    let mut n = Normalized::new(alg);
    n.members = vec![("hash", Value::Hash(sillar_crypto::Hash::Sha256))];
    n
}

fn importar(pkcs8: &str, alg: Alg, uso: Usage, extraible: bool) -> Result<Key, sillar_crypto::Error> {
    let datos = KeyData::Bytes(hx(pkcs8));
    // `KeyData` borra sus bytes al soltarse.
    import_key(Format::Pkcs8, &datos, &algoritmo(alg), extraible, Usages::of(&[uso]))
}

const CONTROL: &str = "010b713b5ed410a9212d9b4535f295c126a09520ec1cbdfef62e24e84193a8f610f05fb52174fffc1f6d0285bc443cbeec674412fa42c936717b508f26161ee9807830916fbec9d42109f76dbc18121874d1d9387f1b30d08a81eb313afddb113f75ac75e3f2b7622a0c5033981e878aa732b8aceeb47e144d378356249a9e13";

#[test]
fn el_buscador_encuentra_una_copia_y_deja_de_verla_al_borrarla() {
    let _t = turno();
    let mut copia = hx(CONTROL);
    assert!(apariciones(&aguja(CONTROL)) >= 1);
    wipe(&mut copia);
    assert_eq!(apariciones(&aguja(CONTROL)), 0);
}

const FIRMA_PKCS8: &str = "30820275020100300d06092a864886f70d01010105000482025f3082025b0201000281810094cddc4d9f7af106ba1c07f962fbaba3825e09dbb2fe5689a5702505c224a547e4446168a21fe12c9b2cfc1aa0990df6d83eb81370fd93cee6b85f954ce7ff2f73f7ee9dcb4d49fa8586fc129149941702864728eaece8e07ea014c53293d97ed171df8ec26c0a44c793135468d4aa60ccba47795fe108e006db985d095fb007020301000102818010d7c449dcf55376c97606c9099526f658f93ff0683035a75adc78b4502749b5fb7669f827f1a7d11eb756c9c4c7ce36d47f34e2ae75655793f1e68fc5a6b4d18405bfef10b05f5828fd719459d0ca5e2782f59041daa2eeceb53efc61a4d3a4661ac1e307d2ab469bcc51c9a8dba36dd85a96aad5244f85b55ad27ad1112371024100c37f7c4f55a6b5c5093ca0833942b17abfdae8a2683332ef7dae6945edc6886e321f0786b14881069e082b5222f9bd75619ca0969ba21ceda02ecb55741356a3024100c2db02abc13f99174fc90fa4c2e6c8b1de46259c2268edbad598c7f25fe2bce7263868b51d0555fc240ed1fde6f9a14a42dc8791f300b5e70d22d541704deb4d0240458427a7ee45018db6e320108963f5c83840974868d50bdfad493f95e61f1a9454ae43f6d94376ddeb83ec23a0dc3d4a681351e73c2041391e24859935554b1102401c941a942e47b1a065a74b9012b5de8197e419e80873f34a0fc1d4b18bb6a9960d5900a26f9b34bd425c9a17ef2475af7a96f59b4654b85926e810f7040da99102402cce0bf2168f8be33897b218e5a4603b81095c0cf598733864c9e0b1f9286e1543401f0ce29f35030349c9f8e389cebdd67d58377bba01b244fafa0b17a2e106";
const FIRMA_SECRETOS: (&str, &str, &str) = (
    "10d7c449dcf55376c97606c9099526f658f93ff0683035a75adc78b4502749b5fb7669f827f1a7d11eb756c9c4c7ce36d47f34e2ae75655793f1e68fc5a6b4d18405bfef10b05f5828fd719459d0ca5e2782f59041daa2eeceb53efc61a4d3a4661ac1e307d2ab469bcc51c9a8dba36dd85a96aad5244f85b55ad27ad1112371",
    "c37f7c4f55a6b5c5093ca0833942b17abfdae8a2683332ef7dae6945edc6886e321f0786b14881069e082b5222f9bd75619ca0969ba21ceda02ecb55741356a3",
    "458427a7ee45018db6e320108963f5c83840974868d50bdfad493f95e61f1a9454ae43f6d94376ddeb83ec23a0dc3d4a681351e73c2041391e24859935554b11",
);

#[test]
fn importar_firmar_y_soltar_no_deja_la_privada() {
    let _t = turno();
    let k = importar(FIRMA_PKCS8, Alg::RsassaPkcs1, Usage::Sign, false).unwrap();
    assert_eq!(sign(&Normalized::new(Alg::RsassaPkcs1), &k, b"x").unwrap().len(), 128);
    drop(k);
    sin_restos(FIRMA_SECRETOS, "firmar");
}

const OAEP_PKCS8: &str = "30820276020100300d06092a864886f70d0101010500048202603082025c02010002818100b8a6a02a0882ca3705ecc24752becc6fb19912e78816691451cda7d8ab2ed2f935b6cecd23b911f72054167c0253c58cb818a6dd2d292e896bd4bbec0b63da299cd136cb9d3d5bd86888ff7211582c7ed276aab5aa5c4837c1208fe592c83a4e0e75535c8dc47443e52f78e1b48e1623bc2c050a2c45b3ed577aa77ed433f387020301000102818008c161dbcc5e833f1ba94fc6f8fdf20ca3c3a9d94fa31c6569c192215c7092715da226e92435fccb967d56399814a7cbd5d8d964a86508ff5c1d10b20f1233806be96ddd73f1ad5e0bf852a091199ff9d015618d46deac4ec2a34098bf271189b5f5afcaf105d3093829d42b9844dfc2d63c9e48d1c73bdb13e4d99a585ebd65024100c61975dc53c7cd9d5420e51555e189d6370f7f8eacb389c9ad0842b123dacba32e2209181c4f25c25f00385b855745fb398aaad0ea38883743ee3db5bef3dab3024100ee9ee493091bd110959761c1380219c983748b5c56d750de494fee4d35a57f68b9689b27bf9dc0455e8e20bb33aa4f2c4240c231ac7bd6caa6b0009184debddd024100aead2c9c06d41b9e2adc86a37582d643a971650cad83f26f7ebfd5eed4aaccfd2a64a0983dfe1c5173eb81c651a14ef7e3193eddd069e0d2ba778cba81920cb902403c37f721302c47ef7280f8978565ea52138da6d9cfc498d0f0196edf2749b3c49efdca2216d65dbe63e5645739eba1fd5e5eef630fcf54de61808b342e1ef43502407e27f4b3a9de0a204e6b428d2ce58aac441308171da97188e3e3e88e41d517609985f37f0bdf52209328f20dc084cdb1fa708ee7271e8ee8bca01f7ac28568b5";
const OAEP_SECRETOS: (&str, &str, &str) = (
    "08c161dbcc5e833f1ba94fc6f8fdf20ca3c3a9d94fa31c6569c192215c7092715da226e92435fccb967d56399814a7cbd5d8d964a86508ff5c1d10b20f1233806be96ddd73f1ad5e0bf852a091199ff9d015618d46deac4ec2a34098bf271189b5f5afcaf105d3093829d42b9844dfc2d63c9e48d1c73bdb13e4d99a585ebd65",
    "c61975dc53c7cd9d5420e51555e189d6370f7f8eacb389c9ad0842b123dacba32e2209181c4f25c25f00385b855745fb398aaad0ea38883743ee3db5bef3dab3",
    "aead2c9c06d41b9e2adc86a37582d643a971650cad83f26f7ebfd5eed4aaccfd2a64a0983dfe1c5173eb81c651a14ef7e3193eddd069e0d2ba778cba81920cb9",
);
const OAEP_CIFRADO: &str = "21ce0d3649ffa67c2eb900190b797e9ab90ec3f9094eba70d36ff58153ae7ce896cda22116bbba145480a9f0217940e6e16bed304c58a1cfcab70c8afa9b33ee3ab381fcc41f0c2b3cf06cb7e80b5697af31950c8ca2121a876bcb05a861cb6f30ae125b767e38964899afc65635fd501214ef8f104412362dac3d5faee84882";
const OAEP_CLARO: &str = "7944a887aa59246102ff5f7b46a4cf75b0dd993a8e00a99f25fa705e2956e7350f93d1331383afd156ae67ccd71604eb";

#[test]
fn descifrar_oaep_no_deja_ni_la_privada_ni_el_texto() {
    let _t = turno();
    let k = importar(OAEP_PKCS8, Alg::RsaOaep, Usage::Decrypt, false).unwrap();
    let mut claro = decrypt(&Normalized::new(Alg::RsaOaep), &k, &hx(OAEP_CIFRADO)).unwrap();
    assert_eq!(claro.len(), 48);
    wipe(&mut claro);
    drop(k);
    sin_restos(OAEP_SECRETOS, "descifrar");
    assert_eq!(apariciones(&aguja(OAEP_CLARO)), 0, "copias del texto descifrado");
}

const EXPORTA_PKCS8: &str = "30820275020100300d06092a864886f70d01010105000482025f3082025b0201000281810081464735bd634811930b498c9ade027377766c6c507d89085b20b7a7a1c9fae9fc670e2a08a8764b05b1f77872d0943fb98541e4e35ac0283e92d0448ebfc62f6ab0eb12c0d3764c82a9f412ee74d2a8e938087f6ec39ab8edcb888d5e762ed56dcf85d9b33074990d3c72cc793399658bc0554d6785be36664840c4ce8bfbc102030100010281800d1dcdd4d889edc286ba62f486b416e8934aeb36543660847e06844bd8610f79d537b99aaf353487692504f86e21d6a0de9874369e90d325622ff03cbc851dbd05c0c1cbd34ce3586e12ce346e80aca9eabf059b5e301f297662651feb7ec399bf5db2a16a9758a7c436bc5955bad16048271b351ed92652a0aea2385d9edaa7024100a2eeb66af2de90252f21ed78b7d34e14c95acc8a17b1eb257626d7124c56917206f0f38a826557c92a18acb39fade463330bf00bdd12bb9fe5515b6436edb10f024100cb1dd4ec9948170df55f66036c6dec320d27ed9dea9e0f3951e1944e36f5c824213a01d1541158401918a03afed27375e68a2fc5a1138b7fd8ca477e0cdbe62f024071b70181eb38028ab13690b2ec39820967ef034a6df73312d63f8d63abfbcf4f32210118eea1247fb5edbabb32fafea76d7d2b705c3f32cc0a149a207b65b16902401b80bc9614e3480be1cfbb16779622c75c34adde1628b4d3041d51618ddb95f01e77a64b5be0c55c58899718a5ec8529cfbfa25c5645393c64746f5dc80bf68d0240238753d9770e6ca9ff6ca8a92dfe2e2950ac562cb01bc33d0a04d89a933987d014cafbc063e04303d94002c934384ba8c007f25a974683c066e0ae2b26cf674c";
const EXPORTA_SECRETOS: (&str, &str, &str) = (
    "0d1dcdd4d889edc286ba62f486b416e8934aeb36543660847e06844bd8610f79d537b99aaf353487692504f86e21d6a0de9874369e90d325622ff03cbc851dbd05c0c1cbd34ce3586e12ce346e80aca9eabf059b5e301f297662651feb7ec399bf5db2a16a9758a7c436bc5955bad16048271b351ed92652a0aea2385d9edaa7",
    "a2eeb66af2de90252f21ed78b7d34e14c95acc8a17b1eb257626d7124c56917206f0f38a826557c92a18acb39fade463330bf00bdd12bb9fe5515b6436edb10f",
    "71b70181eb38028ab13690b2ec39820967ef034a6df73312d63f8d63abfbcf4f32210118eea1247fb5edbabb32fafea76d7d2b705c3f32cc0a149a207b65b169",
);

#[test]
fn exportar_pkcs8_rsa_no_deja_copias() {
    let _t = turno();
    let k = importar(EXPORTA_PKCS8, Alg::RsassaPkcs1, Usage::Sign, true).unwrap();
    // `KeyData` borra sus bytes al soltarse.
    let _vivos = fragmentar();
    drop(export_key(Format::Pkcs8, &k).unwrap());
    drop(k);
    sin_restos(EXPORTA_SECRETOS, "exportar PKCS #8");
}

const EC_PKCS8: &str = "308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b0201010420fea65c59174a554f3926847b8248f803a97bcc25ea3fa51cd1d4d2b30f8f95efa14403420004849c786e7c370cbdd51e33fd140d4937eb7ef148567439eb53099b0f265723793cba648d7436238ec231a57849278ed80d602020d40760a212dc769c81e75115";
const EC_D: &str = "fea65c59174a554f3926847b8248f803a97bcc25ea3fa51cd1d4d2b30f8f95ef";
const EC_CONTROL_PKCS8: &str = "308187020100301306072a8648ce3d020106082a8648ce3d030107046d306b0201010420fc54428c6c5744bca92e6b951cce9c7771992790f25bc8cf6c7ec515fcb4d02ba14403420004bce2bbd6e670777a3eac5e1c6ccdd38941b5abe2143c796eae78d08a87091049d0ce0df71feaa681f02cf70d435688aebd1efc3bcb0b74912bb32e65d63f018b";
const EC_CONTROL_D: &str = "fc54428c6c5744bca92e6b951cce9c7771992790f25bc8cf6c7ec515fcb4d02b";

/// Los ultimos 20 bytes de `d`, tapados: los primeros 16 de un bloque soltado los pisa el asignador.
fn final_de_d(t: &str) -> Vec<u8> {
    t.as_bytes()[24..].chunks(2).map(|p| (nibble(p[0]) << 4 | nibble(p[1])) ^ TAPA).collect()
}

fn importar_ec(pkcs8: &str) -> Key {
    let mut alg = Normalized::new(Alg::Ecdsa);
    alg.members = vec![("namedCurve", Value::Str("P-256".into()))];
    import_key(Format::Pkcs8, &KeyData::Bytes(hx(pkcs8)), &alg, true, Usages::of(&[Usage::Sign])).unwrap()
}

/// Control de la de abajo: sin exportar no queda nada.
#[test]
fn importar_una_privada_ec_y_soltarla_no_deja_copias() {
    let _t = turno();
    let _vivos = fragmentar();
    drop(importar_ec(EC_CONTROL_PKCS8));
    assert_eq!(apariciones(&final_de_d(EC_CONTROL_D)), 0);
}

#[test]
fn exportar_pkcs8_ec_no_deja_copias() {
    let _t = turno();
    let k = importar_ec(EC_PKCS8);
    // Varias veces: basta con que un hueco soltado siga sin reutilizar.
    let _vivos: Vec<_> = (0..8)
        .map(|_| {
            let vivos = fragmentar();
            drop(export_key(Format::Pkcs8, &k).unwrap());
            vivos
        })
        .collect();
    drop(k);
    assert_eq!(apariciones(&final_de_d(EC_D)), 0, "copias de d tras exportar PKCS #8");
}

/// Como los demas pero sin `qi`: la lectura falla en el ultimo numero.
const CORTA_PKCS8: &str = "30820233020100300d06092a864886f70d01010105000482021d3082021902010002818100aee742d27b664e81f83a70c58b059cae80933addff79e3ee126f91617598a3daf6dec655213f3b834ad3618a18804c5f1ec8a5084473a9017220369357ad36199cce813c57e5d2775053cd5343a3973ac31c7458e5b3e22922c5dec706e0ca8a62683d454a2a59ff2e49597aa2dffa5df5812a0e9619e772cb116e300491e8430203010001028180067ad2e2f1676ce92bc51e8073121627f0e3837ece043a098bed4e398a1dc994472921b7edaf66090b30a1a0781fe8b46d738989b0df8817619f07e6958cf94011cdfe99455fedce4c204090149ef029e67cae4f56cc705084081623313afa87dc8514bd4fbda00b3f273ec4ef64cf1f5fad9baa8002e7005fe2c70205809361024100b5816eb827dc6894178788f0fcfa869a524b52d91551ba12df1d1df2db630b2e27164c344e5fecb517b58a19076745a1dd970d80b62fec6b686f1e3652aad0cd024100f6b023e2a95f8948a8b6af78ecee9203b17e62723384695b64e9e52ccda276f13550f723e95893ff8613d178934640bc384912d7b6db52d40cafecc7e0055d4f024022e281993b700d59893c2f81c1dd94c94c4fd5d88b546de2faa6e9fea753ddee3cecf830856fc25afbf79457432902251e25ce1e92e59b16f9b781a307387571024061d81743adbe50eb5acfaae5a1c43671f4929665897d797460a04cdfea6808193ff66f2ff53bc6e7d0bc47973582e5e641c4ea0e595ec0898ec6b079cea7120d";
const CORTA_SECRETOS: (&str, &str, &str) = (
    "067ad2e2f1676ce92bc51e8073121627f0e3837ece043a098bed4e398a1dc994472921b7edaf66090b30a1a0781fe8b46d738989b0df8817619f07e6958cf94011cdfe99455fedce4c204090149ef029e67cae4f56cc705084081623313afa87dc8514bd4fbda00b3f273ec4ef64cf1f5fad9baa8002e7005fe2c70205809361",
    "b5816eb827dc6894178788f0fcfa869a524b52d91551ba12df1d1df2db630b2e27164c344e5fecb517b58a19076745a1dd970d80b62fec6b686f1e3652aad0cd",
    "22e281993b700d59893c2f81c1dd94c94c4fd5d88b546de2faa6e9fea753ddee3cecf830856fc25afbf79457432902251e25ce1e92e59b16f9b781a307387571",
);

#[test]
fn importar_un_pkcs8_a_medias_no_deja_la_privada() {
    let _t = turno();
    assert!(importar(CORTA_PKCS8, Alg::RsassaPkcs1, Usage::Sign, false).is_err());
    sin_restos(CORTA_SECRETOS, "rechazar el PKCS #8");
}

/// Un `String` del tamano justo.
fn texto(t: &str) -> String {
    let mut s = String::with_capacity(t.len());
    s.push_str(t);
    s
}

const JWK_SECRETOS: (&str, &str, &str) = (
    "02bb255be05605c3fa093341c991c44739cce675e763e9b84db1f2d5ebc14f4ff35d39749a7a9ee5730f4ad6594af466a074881abc5f1a3aac34ea2a439baa7b174d6a1721835f35a46f612d32e3218cc5681a6b9703e827cd874cc570524b8db28ee55fe362b615bc15b6d98e86e082d8140cb76d93bb2984757ecf554c4291",
    "cef08dd685a9aa214ef46837123b88889c15c78ab025f2244b379408b73770522bc72293b3c994ba25a40c1f30cd06080913e4f50f07ad9747555295fe57d14b",
    "1c23fa25c1e7608b4701556aa7c010c102f8b339d8da50233f573f7a2ff00a06228de1d5d40d057c8ac1d42429aeb7b34008c489ce916cb9b5a994a17104e021",
);

#[test]
fn importar_un_jwk_a_medias_no_deja_la_privada() {
    let _t = turno();
    let mut j = Jwk::default();
    j.kty = Some(texto("RSA"));
    j.n = Some(texto(
        "jsmXcJHMWdw4MumibZRXNDJED6-A7sPmJdVsuY9QLF7mZ7YIxLetgZLjsYDK3Ey0Tdfhn-feOIZ4nVTksHBX-oKkoRLtiqsHGDm5hL7ha_YFcezsISgjrwmUX7FmhB0Nm1jl1BBvu9NxTAV3_z35U6G5gWAW7GGmdmx0W8bZfJs",
    ));
    j.e = Some(texto("AQAB"));
    j.d = Some(texto(
        "ArslW-BWBcP6CTNByZHERznM5nXnY-m4TbHy1evBT0_zXTl0mnqe5XMPStZZSvRmoHSIGrxfGjqsNOoqQ5uqexdNahchg181pG9hLTLjIYzFaBprlwPoJ82HTMVwUkuNso7lX-NithW8FbbZjobggtgUDLdtk7sphHV-z1VMQpE",
    ));
    j.p = Some(texto("zvCN1oWpqiFO9Gg3EjuIiJwVx4qwJfIkSzeUCLc3cFIrxyKTs8mUuiWkDB8wzQYICRPk9Q8HrZdHVVKV_lfRSw"));
    j.q = Some(texto("sKON98OTqFyeEnElofX1a2DO2wCMYDSqKDvahNLjuhxRu6SpSDS1w2IHkO5TnIuat2erbvQM_VOTXSCVDYQ_8Q"));
    j.dp = Some(texto("HCP6JcHnYItHAVVqp8AQwQL4sznY2lAjP1c_ei_wCgYijeHV1A0FfIrB1CQprrezQAjEic6RbLm1qZShcQTgIQ"));
    j.dq = Some(texto("EEgzOOhtPvKym26UknZSlgBJcQR-7AtOuAC0ZtPtq-UaX5qRBBffvU_W9LQTPvXbYBaNRd_3Jo7Coa30L1fGcQ"));

    let datos = KeyData::Jwk(Box::new(j));
    let r = import_key(Format::Jwk, &datos, &algoritmo(Alg::RsassaPkcs1), false, Usages::of(&[Usage::Sign]));
    assert!(r.is_err());
    drop(datos);
    sin_restos(JWK_SECRETOS, "rechazar el JWK");
}

/// El texto `{"kty":"RSA","d":"..."}` que llegaria a `unwrapKey`.
const TEXTO_JWK: &str = "7b226b7479223a22525341222c2264223a2247437243334c4847574d454f5342793247754c6732595a6d444345474a4b7a313165586361537870765a30515479577347434454626943374f2d4634732d5453656d502d732d3269457743563161793554707743594a52332d6461626e70535534646b49676c4a7734506a415f3952395f50747a6763473343515a714f58304d48396c705a6c57665032626a7661474e634a78317531414f626b786d426d533343614d56775a4b79504d30227d";

#[test]
fn leer_un_jwk_no_deja_trozos_de_la_privada() {
    let _t = turno();
    let mut json = hx(TEXTO_JWK);
    // Caracteres 40 a 64 de `d` en base64url, que empieza en el byte 18.
    let trozo: Vec<u8> = TEXTO_JWK.as_bytes()[2 * 58..2 * 82].chunks(2).map(|p| (nibble(p[0]) << 4 | nibble(p[1])) ^ TAPA).collect();
    let _vivos = fragmentar();
    let j = Jwk::from_json(&json).unwrap();
    wipe(&mut json);
    // `Jwk` borra los miembros secretos al soltarse.
    drop(j);
    assert_eq!(apariciones(&trozo), 0, "copias de parte de d tras leer el JWK");
}

const ENTERO_SECRETOS: (&str, &str, &str) = (
    "2df58bbe04929164cefa9c64117ce20630c5e02fb133453f71873ff97db0337a4089a4c4374e0077782471839ce3b5079b1f925288d8b0fefdd9258359373173d2a59659da61c0bf7006b0362db2c62dbf1df5a291c586ecd9e30b7b79eb88a99e83c40fbe2fb77740f0461f93570f6ca2b2101541acd653f9a502b178a76a51",
    "c9185bb6fb63f09e176b02e041c9a6937c9ee67832ce863c5afc6108ba89b8e2b54de768795ec196fdce908fe8d56b079ecf91bec464bb4111494ef854b5bd0f",
    "21de8663f54749d9769c4169bfead4b17685d4cf5dcf46f0976a76755fe59e4c20b93446765aad445f0f116e0b8b1671bc1fbdae61a98d9851ef04ebf26881a5",
);

/// Control de la de abajo: con todos los miembros no queda nada.
#[test]
fn importar_un_jwk_entero_no_deja_la_privada() {
    let _t = turno();
    let mut j = Jwk::default();
    j.kty = Some(texto("RSA"));
    j.n = Some(texto(
        "wNZn9AICV9r3GVpTs1ggw6yTwMtBgEgo0sBCnsMdes7KO02ciBqtxaVhKT7rMsx74FqxID_oTD1xVE6D3h1l2EvelnX9HNk2edM4m31XR6LIQSGd7rN4uMHEr1M_5lY6lCMJ2IfWA2XE7pQj9kmJj2hHX4Uop28NWwff7ZsoTr8",
    ));
    j.e = Some(texto("AQAB"));
    j.d = Some(texto(
        "LfWLvgSSkWTO-pxkEXziBjDF4C-xM0U_cYc_-X2wM3pAiaTEN04Ad3gkcYOc47UHmx-SUojYsP792SWDWTcxc9KlllnaYcC_cAawNi2yxi2_HfWikcWG7NnjC3t564ipnoPED74vt3dA8EYfk1cPbKKyEBVBrNZT-aUCsXinalE",
    ));
    j.p = Some(texto("yRhbtvtj8J4XawLgQcmmk3ye5ngyzoY8WvxhCLqJuOK1TedoeV7Blv3OkI_o1WsHns-RvsRku0ERSU74VLW9Dw"));
    j.q = Some(texto("9Xzgia3FrJCJk5kQUlPdi7z1F_VFXKek4Q1Eloe0kaei9FTJdWkgZ-ab_k2kiEIJH_hNoFasAa1UB3qR6iqzUQ"));
    j.dp = Some(texto("Id6GY_VHSdl2nEFpv-rUsXaF1M9dz0bwl2p2dV_lnkwguTRGdlqtRF8PEW4LixZxvB-9rmGpjZhR7wTr8miBpQ"));
    j.dq = Some(texto("848IP9EW9JUaykPsu6HVhxTcnv6L6NezcE33pNnTP0fxFzUgA8tfiXZ1gqOKAF50KzHx4ojbc3aCjkD_kDL5YQ"));
    j.qi = Some(texto("cnCloXaS_1zbshIIa4c-iyq6gzM1QCIxmJ83F6a66P0WVqLHFLjFUSpsQbUZ6v8WGZAU-sd3Mv7nahjBLJt-0A"));
    let datos = KeyData::Jwk(Box::new(j));
    let k = import_key(Format::Jwk, &datos, &algoritmo(Alg::RsassaPkcs1), false, Usages::of(&[Usage::Sign])).unwrap();
    drop(k);
    drop(datos);
    sin_restos(ENTERO_SECRETOS, "importar el JWK");
}
