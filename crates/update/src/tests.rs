//! Ataques contra el manifiesto. Las claves se generan al vuelo: aqui no hay ninguna privada.

use sillar_crypto::{eddsa, prim};

use crate::manifest::{MAX_LINE, MAX_LINES};
use crate::signed::to_hex;
use crate::*;

const ISSUED: u64 = 1_800_000_000;
const EXPIRES: u64 = ISSUED + 60 * 24 * 3600;
const NOW: u64 = ISSUED + 3600;
const OS: Version = Version { major: 10, minor: 0, patch: 26100 };

fn seed() -> [u8; 32] {
    let mut seed = [0; 32];
    prim::random(&mut seed).unwrap();
    seed
}

struct Keys {
    roots: [[u8; 32]; 2],
    publisher: [u8; 32],
    trust: Trust,
}

impl Keys {
    fn new() -> Keys {
        let roots = [seed(), seed()];
        let public = roots.map(|r| Some(eddsa::public_key(&r).unwrap()));
        Keys { roots, publisher: seed(), trust: Trust { roots: public, min_epoch: 1 } }
    }

    fn authorize(&self, root: Root, epoch: u32) -> Authorization {
        Authorization::sign(root, &self.roots[root as usize], epoch, eddsa::public_key(&self.publisher).unwrap()).unwrap()
    }

    fn sign(&self, body: &str, epoch: u32) -> Vec<u8> {
        sign_manifest(body, &self.authorize(Root::A, epoch), &self.publisher).unwrap()
    }

    /// Lo mismo sin las comprobaciones de `sign_manifest`: lo que firmaria quien robe la clave.
    fn sign_anything(&self, body: &[u8], epoch: u32) -> Vec<u8> {
        let message = [&b"sillar-manifiesto-v1\0"[..], &epoch.to_be_bytes(), body].concat();
        let signature = eddsa::sign(&self.publisher, &message).unwrap();
        let mut out = format!("sillar-firmado 1\n{}\nfirma ed25519 {}\n---\n", self.authorize(Root::A, epoch).line(), to_hex(&signature)).into_bytes();
        out.extend_from_slice(body);
        out
    }

    fn verify(&self, data: &[u8], seen: &Seen, clock: u64) -> Result<Verified, Error> {
        verify(data, &self.trust, STABLE, WINDOWS_X64, seen, clock)
    }
}

fn manifest() -> Manifest {
    Manifest {
        product: PRODUCT.into(),
        channel: STABLE.into(),
        serial: 42,
        issued: ISSUED,
        expires: EXPIRES,
        version: Version::parse("0.3.0").unwrap(),
        published: ISSUED - 100_000,
        windows_min: Version::parse("10.0.22000").unwrap(),
        rollout_hours: 72,
        urgent: false,
        stopped: false,
        notes: "https://example.test/notas/v0.3.0".into(),
        artifacts: vec![Artifact { platform: WINDOWS_X64.into(), size: 9_000_000, sha256: [7; 32], url: "https://example.test/sillar-setup.exe".into() }],
    }
}

#[test]
fn ida_y_vuelta() {
    let keys = Keys::new();
    let m = manifest();
    assert_eq!(Manifest::parse(&m.to_body()), Ok(m.clone()));
    let signed = keys.sign(&m.to_body(), 1);
    for root in [Root::A, Root::B] {
        let auth = keys.authorize(root, 1);
        assert_eq!(Authorization::parse_line(&auth.line()), Ok(auth));
        let v = keys.verify(&sign_manifest(&m.to_body(), &auth, &keys.publisher).unwrap(), &Seen::default(), NOW).unwrap();
        assert_eq!((v.epoch, v.now, v.artifact().sha256), (1, NOW, [7; 32]));
    }
    let v = keys.verify(&signed, &Seen::default(), NOW).unwrap();
    assert_eq!(v.manifest, m);
    // Volver a ver el mismo manifiesto vale: es lo normal entre una firma y la siguiente.
    assert_eq!(keys.verify(&signed, &v.seen, NOW).unwrap().seen, v.seen);
}

#[test]
fn las_raices_de_este_programa_solo_admiten_lo_suyo() {
    let [Some(a), Some(b)] = TRUST.roots else { panic!("sin raices no hay actualizaciones") };
    assert_ne!(a, b);
    // La autorizacion de la clave de publicacion en uso; va en cada manifiesto.
    let line = "autorizacion A 1 1cb999e37fdb81b044e358cd218f46cd773f439be616db482130a0a5a9302bd1 6\
                a3ff656fb6c13ad522248667fd6e9d1abd553b685b871f925e21b0dc58f282419f22c291e0e7dff60d247db25122e930f96447d9a28b56dd047b76c11329c08";
    let auth = Authorization::parse_line(line).unwrap();
    assert_eq!((auth.root, auth.epoch), (Root::A, TRUST.min_epoch));
    assert!(auth.signed_by(&a) && !auth.signed_by(&b));
    // Lo firmado con otras claves no entra.
    let signed = Keys::new().sign(&manifest().to_body(), 1);
    assert!(verify(&signed, &TRUST, STABLE, WINDOWS_X64, &Seen::default(), NOW).is_err());
    let nobody = Trust { roots: [None, None], ..TRUST };
    assert_eq!(verify(&signed, &nobody, STABLE, WINDOWS_X64, &Seen::default(), NOW), Err(Error::NoRoot));
}

#[test]
fn un_bit_cambiado_en_cualquier_parte_no_pasa() {
    let keys = Keys::new();
    let signed = keys.sign(&manifest().to_body(), 1);
    assert!(keys.verify(&signed, &Seen::default(), NOW).is_ok());
    for i in 0..signed.len() {
        for bit in [0x01, 0x20, 0x80] {
            let mut bad = signed.clone();
            bad[i] ^= bit;
            let r = keys.verify(&bad, &Seen::default(), NOW);
            assert!(r.is_err(), "byte {i} ({:?}) con {bit:#x} pasa", char::from(signed[i]));
        }
    }
    for len in 0..signed.len() {
        assert!(keys.verify(&signed[..len], &Seen::default(), NOW).is_err(), "cortado en {len}");
    }
}

#[test]
fn sin_autorizacion_o_de_otra_raiz_no_pasa() {
    let keys = Keys::new();
    let other = Keys::new();
    let body = manifest().to_body();
    // Una raiz que no es ninguna de las dos.
    let foreign = Authorization::sign(Root::A, &other.roots[0], 1, eddsa::public_key(&keys.publisher).unwrap()).unwrap();
    let signed = sign_manifest(&body, &foreign, &keys.publisher).unwrap();
    assert_eq!(keys.verify(&signed, &Seen::default(), NOW), Err(Error::BadSignature));
    // La de B puesta como de A, y al reves.
    let mut swapped = keys.authorize(Root::B, 1);
    swapped.root = Root::A;
    let signed = sign_manifest(&body, &swapped, &keys.publisher).unwrap();
    assert_eq!(keys.verify(&signed, &Seen::default(), NOW), Err(Error::BadSignature));
    // Una autorizacion buena pegada a la firma de otra clave de publicacion.
    let good = keys.authorize(Root::A, 1);
    let theirs = String::from_utf8(other.sign(&body, 1)).unwrap();
    let pasted = theirs.replacen(theirs.lines().nth(1).unwrap(), &good.line(), 1);
    assert_eq!(keys.verify(pasted.as_bytes(), &Seen::default(), NOW), Err(Error::BadSignature));
    // Sin la linea de autorizacion, o sin firma.
    let ours = String::from_utf8(keys.sign(&body, 1)).unwrap();
    for drop in [1, 2] {
        let line = format!("{}\n", ours.lines().nth(drop).unwrap());
        assert!(matches!(keys.verify(ours.replacen(&line, "", 1).as_bytes(), &Seen::default(), NOW), Err(Error::Malformed(_))));
    }
    // Y la clave de publicacion no puede autorizarse a si misma.
    let own = Authorization::sign(Root::A, &keys.publisher, 2, eddsa::public_key(&keys.publisher).unwrap()).unwrap();
    let signed = sign_manifest(&body, &own, &keys.publisher).unwrap();
    assert_eq!(keys.verify(&signed, &Seen::default(), NOW), Err(Error::BadSignature));
    // Ni se firma con una clave que no es la autorizada.
    assert!(sign_manifest(&body, &good, &other.publisher).is_err());
}

#[test]
fn los_dominios_no_se_cruzan() {
    let keys = Keys::new();
    let body = manifest().to_body();
    let public = eddsa::public_key(&keys.publisher).unwrap();
    let auth = keys.authorize(Root::A, 1);
    // El cuerpo firmado sin prefijo, con el de autorizacion o con otra epoca.
    for message in [
        body.as_bytes().to_vec(),
        [&b"sillar-autorizacion-v1\0"[..], &1u32.to_be_bytes(), body.as_bytes()].concat(),
        [&b"sillar-manifiesto-v1\0"[..], &2u32.to_be_bytes(), body.as_bytes()].concat(),
    ] {
        let signature = eddsa::sign(&keys.publisher, &message).unwrap();
        let signed = format!("sillar-firmado 1\n{}\nfirma ed25519 {}\n---\n{body}", auth.line(), to_hex(&signature));
        assert_eq!(keys.verify(signed.as_bytes(), &Seen::default(), NOW), Err(Error::BadSignature));
    }
    // Una autorizacion firmada con el prefijo del manifiesto.
    let message = [&b"sillar-manifiesto-v1\0"[..], &1u32.to_be_bytes(), &public].concat();
    let crossed = Authorization { signature: eddsa::sign(&keys.roots[0], &message).unwrap(), ..auth };
    let signed = sign_manifest(&body, &crossed, &keys.publisher).unwrap();
    assert_eq!(keys.verify(&signed, &Seen::default(), NOW), Err(Error::BadSignature));
}

#[test]
fn no_se_vuelve_a_una_epoca_ni_a_una_serie_anteriores() {
    let keys = Keys::new();
    let body = |serial| Manifest { serial, ..manifest() }.to_body();
    let seen = keys.verify(&keys.sign(&body(42), 2), &Seen::default(), NOW).unwrap().seen;
    assert_eq!((seen.epoch, seen.serial), (2, 42));
    assert_eq!(keys.verify(&keys.sign(&body(100), 1), &seen, NOW), Err(Error::OldEpoch));
    assert_eq!(keys.verify(&keys.sign(&body(41), 2), &seen, NOW), Err(Error::OldSerial));
    // La misma serie con otro contenido.
    let other = Manifest { stopped: true, ..manifest() }.to_body();
    assert_eq!(keys.verify(&keys.sign(&other, 2), &seen, NOW), Err(Error::OldSerial));
    assert_eq!(keys.verify(&keys.sign(&body(43), 2), &seen, NOW).unwrap().seen.serial, 43);
    // Una epoca nueva empieza de cero: se sale de la serie enorme que firmara una clave robada.
    let v = keys.verify(&keys.sign(&body(1), 3), &seen, NOW).unwrap();
    assert_eq!((v.seen.epoch, v.seen.serial), (3, 1));
    // Y la epoca minima compilada vale sin haber visto nada.
    let strict = Trust { min_epoch: 3, ..keys.trust };
    let old = keys.sign(&body(42), 2);
    assert_eq!(verify(&old, &strict, STABLE, WINDOWS_X64, &Seen::default(), NOW), Err(Error::OldEpoch));
    assert!(Authorization::sign(Root::A, &keys.roots[0], 0, [1; 32]).is_err());
}

/// Con una raiz robada se puede firmar la epoca mas alta. La version que retira esa raiz tiene que
/// sacar de ahi a quien lo llego a ver.
#[test]
fn retirar_una_raiz_olvida_lo_visto_con_ella() {
    let keys = Keys::new();
    let body = manifest().to_body();
    let stolen = keys.sign(&body, u32::MAX);
    let seen = keys.verify(&stolen, &Seen::default(), NOW).unwrap().seen;
    let legit = sign_manifest(&body, &keys.authorize(Root::B, 2), &keys.publisher).unwrap();
    // Mientras se admiten las dos raices, lo visto manda.
    assert_eq!(keys.verify(&legit, &seen, NOW), Err(Error::OldEpoch));
    let without_a = Trust { roots: [None, keys.trust.roots[1]], ..keys.trust };
    let v = verify(&legit, &without_a, STABLE, WINDOWS_X64, &seen, NOW).unwrap();
    assert_eq!(v.seen.epoch, 2);
    // Y desde ahi vuelve a no haber vuelta atras.
    let older = sign_manifest(&body, &keys.authorize(Root::B, 1), &keys.publisher).unwrap();
    assert_eq!(verify(&older, &without_a, STABLE, WINDOWS_X64, &v.seen, NOW), Err(Error::OldEpoch));
}

#[test]
fn lo_caducado_no_vale_ni_atrasando_el_reloj() {
    let keys = Keys::new();
    let signed = keys.sign(&manifest().to_body(), 1);
    assert!(keys.verify(&signed, &Seen::default(), EXPIRES).is_ok());
    assert_eq!(keys.verify(&signed, &Seen::default(), EXPIRES + 1), Err(Error::Expired));
    assert_eq!(keys.verify(&signed, &Seen::default(), u64::MAX), Err(Error::Expired));
    // Reloj atrasado: la hora es al menos la de la emision.
    assert_eq!(keys.verify(&signed, &Seen::default(), 0).unwrap().now, ISSUED);
    // Visto uno emitido despues de que este caduque, atrasar el reloj no lo resucita.
    let later = Manifest { serial: 43, issued: EXPIRES + 10, expires: EXPIRES + 1000, ..manifest() };
    let seen = keys.verify(&keys.sign(&later.to_body(), 1), &Seen::default(), EXPIRES + 20).unwrap().seen;
    let stale = Manifest { serial: 44, ..manifest() };
    assert_eq!(keys.verify(&keys.sign(&stale.to_body(), 1), &seen, 0), Err(Error::Expired));
    // Un manifiesto no puede valer mas de lo que dura el maximo, ni caducar antes de emitirse.
    for expires in [ISSUED, ISSUED - 1, ISSUED + MAX_VALIDITY + 1, u64::MAX] {
        let bad = Manifest { expires, ..manifest() };
        assert_eq!(Manifest::parse(&bad.to_body()), Err(Error::Malformed("validity")));
    }
}

#[test]
fn una_version_igual_o_menor_no_se_pone() {
    let keys = Keys::new();
    let v = keys.verify(&keys.sign(&manifest().to_body(), 1), &Seen::default(), NOW).unwrap();
    let at = |text| v.applies(Version::parse(text).unwrap(), OS);
    for current in ["0.3.0", "0.3.1", "0.10.0", "1.0.0"] {
        assert!(!at(current), "{current}");
    }
    for current in ["0.2.0", "0.2.99", "0.0.1"] {
        assert!(at(current), "{current}");
    }
    let old_windows = Version { major: 10, minor: 0, patch: 19045 };
    assert!(!v.applies(Version::parse("0.2.0").unwrap(), old_windows));
    let halted = Manifest { stopped: true, ..manifest() };
    let v = keys.verify(&keys.sign(&halted.to_body(), 1), &Seen::default(), NOW).unwrap();
    assert!(!v.applies(Version::parse("0.2.0").unwrap(), OS));
}

#[test]
fn otro_canal_producto_o_plataforma() {
    let keys = Keys::new();
    let check = |m: Manifest| keys.verify(&keys.sign(&m.to_body(), 1), &Seen::default(), NOW);
    assert_eq!(check(Manifest { product: "otro".into(), ..manifest() }), Err(Error::Product));
    assert_eq!(check(Manifest { channel: "nocturno".into(), ..manifest() }), Err(Error::Channel));
    let mut m = manifest();
    m.artifacts[0].platform = "linux-x64".into();
    assert_eq!(check(m.clone()), Err(Error::Platform));
    // Con las dos, se coge la suya.
    m.artifacts.push(Artifact { sha256: [9; 32], ..manifest().artifacts.remove(0) });
    assert_eq!(check(m).unwrap().artifact().sha256, [9; 32]);
}

#[test]
fn el_cuerpo_se_analiza_con_rigor() {
    let body = manifest().to_body();
    let bad = |text: String| assert!(matches!(Manifest::parse(&text), Err(Error::Malformed(_))), "{text:?}");
    // Cada campo, repetido o quitado.
    for line in body.lines() {
        bad(format!("{body}{line}\n"));
        bad(body.replacen(&format!("{line}\n"), "", 1));
    }
    // Lo que no se conoce se salta, pero tampoco se repite.
    assert_eq!(Manifest::parse(&format!("{body}futuro algo mas\n")), Ok(manifest()));
    bad(format!("{body}futuro 1\nfuturo 2\n"));
    for (from, to) in [
        ("serie 42", "serie 042"),
        ("serie 42", "serie +42"),
        ("serie 42", "serie 4_2"),
        ("serie 42", "serie 18446744073709551616"),
        ("serie 42", "serie  42"),
        ("serie 42", "serie 42 "),
        ("serie 42", "serie\t42"),
        ("serie 42", "Serie 42"),
        ("version 0.3.0", "version 0.3"),
        ("version 0.3.0", "version 0.3.0.1"),
        ("version 0.3.0", "version v0.3.0"),
        ("version 0.3.0", "version 0.3.0-beta"),
        ("version 0.3.0", "version 0.03.0"),
        ("version 0.3.0", "version 4294967296.0.0"),
        ("rampa-horas 72", "rampa-horas 721"),
        ("urgente no", "urgente No"),
        ("notas https:", "notas http:"),
        ("9000000 ", "0 "),
        ("9000000 ", "209715201 "),
        ("https://example.test/sillar-setup.exe", "file:///c"),
        ("https://example.test/sillar-setup.exe", "https:///sillar-setup.exe"),
        ("https://example.test/sillar-setup.exe", "https://user@example.test/x"),
        ("https://example.test/sillar-setup.exe", "https://example.test:0/x"),
        ("https://example.test/sillar-setup.exe", "https://example.test\\@evil.test/x"),
        (" https://example.test/sillar-setup.exe", " https://example.test/a b"),
        (" 0707", " 0G07"),
        (" 0707", " 07"),
    ] {
        assert!(body.contains(from), "{from}");
        bad(body.replacen(from, to, 1));
    }
    bad(body.trim_end().to_string());
    bad(body.replace('\n', "\r\n"));
    bad(format!("{body}\n"));
    bad(format!("\u{feff}{}", body.replacen("producto sillar\n", "", 1)));
    bad(format!("{body}{}\n", body.lines().last().unwrap()));
    // Enorme: una linea, muchas lineas, o el archivo.
    bad(format!("{body}largo {}\n", "x".repeat(MAX_LINE)));
    bad(format!("{body}{}", (0..MAX_LINES).map(|i| format!("k{i} 1\n")).collect::<String>()));
    let huge = format!("{body}{}", "a 1\n".repeat(MAX_SIGNED));
    assert_eq!(Manifest::parse(&huge), Err(Error::TooLarge));
    assert_eq!(Keys::new().verify(huge.as_bytes(), &Seen::default(), NOW), Err(Error::TooLarge));
}

#[test]
fn el_sobre_se_analiza_con_rigor() {
    let keys = Keys::new();
    let body = manifest().to_body();
    let signed = String::from_utf8(keys.sign(&body, 1)).unwrap();
    let ours = signed.lines().nth(2).unwrap().to_string();
    let with = |extra: &str| keys.verify(signed.replacen("\n---\n", &format!("\n{extra}\n---\n"), 1).as_bytes(), &Seen::default(), NOW);
    // Otra firma (la futura poscuantica) se salta; otra Ed25519 o una linea rara, no.
    assert!(with("firma ml-dsa 00ff").is_ok());
    for extra in [ours.as_str(), "firma ml-dsa", "firma ml-dsa zz", "nota hola", ""] {
        assert!(matches!(with(extra), Err(Error::Malformed(_))), "{extra:?}");
    }
    assert!(matches!(with(&["firma x 00"; 4].join("\n")), Err(Error::Malformed(_))));
    let next = signed.replacen("sillar-firmado 1", "sillar-firmado 2", 1);
    assert!(matches!(keys.verify(next.as_bytes(), &Seen::default(), NOW), Err(Error::Malformed(_))));
    // Lo firmado es el cuerpo byte a byte, aunque lleve otro separador dentro.
    let extra = format!("{body}---\n");
    assert!(matches!(keys.verify(&keys.sign_anything(extra.as_bytes(), 1), &Seen::default(), NOW), Err(Error::Malformed(_))));
}

/// Entrada al azar, con la firma buena y sin ella: errores, nunca un panico.
#[test]
fn lo_que_llegue_no_rompe_nada() {
    const PIECES: &[&str] = &[
        "\n",
        " ",
        "-",
        "---",
        "\n---\n",
        "0",
        "9",
        "18446744073709551616",
        "a",
        "f",
        "si",
        "no",
        "https://",
        ".",
        ":",
        "@",
        "/",
        "é",
        "\0",
        "\r",
        "sillar-firmado 1",
        "autorizacion A 1 ",
        "firma ed25519 ",
        "serie ",
        "caduca ",
        "version ",
        "artefacto ",
    ];
    let keys = Keys::new();
    let good = keys.sign(&manifest().to_body(), 1);
    let body_at = good.windows(5).position(|w| w == b"\n---\n").unwrap() + 5;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % n.max(1) as u64) as usize
    };
    let mut mutate = |base: &[u8]| {
        let mut data = base.to_vec();
        for _ in 0..=next(4) {
            let at = next(data.len() + 1);
            match next(4) {
                0 => data.truncate(at),
                1 => drop(data.splice(at..at, PIECES[next(PIECES.len())].bytes())),
                2 => drop(data.drain(at..(at + next(60)).min(data.len()))),
                _ => data.insert(at, next(256) as u8),
            }
        }
        data
    };
    for _ in 0..20_000 {
        let _ = Manifest::parse(&String::from_utf8_lossy(&mutate(manifest().to_body().as_bytes())));
        let data = mutate(&good);
        assert!(data == good || keys.verify(&data, &Seen::default(), NOW).is_err());
        let _ = std::str::from_utf8(&mutate(&good[..body_at])).map(Authorization::parse_line);
    }
    // Con la firma buena, el analizador ve cualquier cosa que firme quien tenga la clave.
    for _ in 0..1_000 {
        let body = mutate(manifest().to_body().as_bytes());
        let _ = keys.verify(&keys.sign_anything(&body, 1), &Seen::default(), NOW);
    }
}

#[test]
fn la_rampa_abre_las_tandas_poco_a_poco() {
    let m = manifest();
    let after = |seconds| m.published + seconds;
    assert!(due(&m, 0, after(0)));
    assert!(!due(&m, 50, after(36 * 3600 - 1)));
    assert!(due(&m, 50, after(36 * 3600)));
    assert!(!due(&m, 99, after(71 * 3600)));
    assert!(due(&m, 99, after(72 * 3600)));
    // Un sorteo fuera de rango no la alarga, y antes de publicarse no le toca a nadie.
    assert!(due(&m, 255, after(72 * 3600)));
    assert!(!due(&m, 0, m.published - 1));
    assert!(due(&Manifest { rollout_hours: 0, ..m.clone() }, 99, after(0)));
    let end = Manifest { published: u64::MAX, ..m };
    assert!(!due(&end, 99, NOW));
}
