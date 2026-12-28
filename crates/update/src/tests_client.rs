//! El lado del cliente sin red: calendario, estado, origenes y lo que se ofrece.

use sillar_crypto::{eddsa, prim};

use crate::*;

const ISSUED: u64 = 1_800_000_000;
const NOW: u64 = ISSUED + 3600;

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

const OS: Version = Version { major: 10, minor: 0, patch: 26100 };

/// Raices y clave de publicacion de usar y tirar, hechas al vuelo.
struct Keys {
    auth: Authorization,
    publisher: [u8; 32],
    trust: Trust,
}

fn keys() -> Keys {
    let seed = || {
        let mut s = [0; 32];
        prim::random(&mut s).unwrap();
        s
    };
    let (root, publisher) = (seed(), seed());
    let auth = Authorization::sign(Root::A, &root, 1, eddsa::public_key(&publisher).unwrap()).unwrap();
    Keys { auth, publisher, trust: Trust { roots: [Some(eddsa::public_key(&root).unwrap()), None], min_epoch: 1 } }
}

fn manifest(serial: u64, version: &str) -> Manifest {
    Manifest {
        product: PRODUCT.into(),
        channel: STABLE.into(),
        serial,
        issued: ISSUED,
        expires: ISSUED + 60 * DAY,
        version: v(version),
        published: ISSUED,
        windows_min: v("10.0.22000"),
        rollout_hours: 100,
        urgent: false,
        stopped: false,
        notes: "https://example.test/notas".into(),
        artifacts: vec![Artifact { platform: WINDOWS_X64.into(), size: 1, sha256: [7; 32], url: "https://example.test/s.exe".into() }],
    }
}

impl Keys {
    fn sign(&self, m: &Manifest) -> Vec<u8> {
        sign_manifest(&m.to_body(), &self.auth, &self.publisher).unwrap()
    }
}

#[test]
fn la_primera_espera_cae_entre_dos_y_diez_minutos() {
    let all: Vec<u64> = (0..2000).map(start_delay).collect();
    assert_eq!((all.iter().min(), all.iter().max()), (Some(&120), Some(&600)));
}

#[test]
fn cada_dia_y_tras_fallar_antes() {
    let mut s = State::default();
    assert_eq!(next_check(&s, NOW, 200, NOW), NOW + 200);
    // Buscado hace una hora: reiniciar no repite.
    s.tried = NOW - 3600;
    assert_eq!(next_check(&s, NOW, 200, NOW), NOW - 3600 + DAY);
    // Hace dos dias: toca, pero no antes de la espera del arranque.
    s.tried = NOW - 2 * DAY;
    assert_eq!(next_check(&s, NOW, 200, NOW), NOW + 200);
    s.tried = NOW;
    for (failures, wait) in [(1, 3600), (2, 4 * 3600), (3, DAY), (40, DAY)] {
        s.failures = failures;
        assert_eq!(next_check(&s, NOW - 1000, 200, NOW), NOW + wait, "{failures}");
    }
    // El reloj se atraso: un intento «de manana» no deja sin buscar.
    s.tried = NOW + 30 * DAY;
    assert_eq!(next_check(&s, NOW, 200, NOW), NOW + 200);
}

#[test]
fn solo_se_busca_solo_encendido_y_anunciado() {
    let mut s = State::default();
    assert!(s.enabled && !automatic(&s));
    s.announced = true;
    assert!(automatic(&s));
    s.enabled = false;
    assert!(!automatic(&s));
}

#[test]
fn el_estado_va_y_vuelve() {
    let full = State {
        enabled: false,
        announced: true,
        since: 1,
        tried: 2,
        failures: 3,
        succeeded: 4,
        seen: Seen { epoch: 2, serial: 9, issued: ISSUED, body: [1; 32], root: [2; 32] },
        latest: Some(Latest { version: v("0.3.0"), windows_min: OS, published: 5, rollout_hours: 72, urgent: true, stopped: false }),
        draw: Some((v("0.3.0"), 99)),
        requested: Some(v("0.3.0")),
    };
    for state in [State::default(), full] {
        assert_eq!(State::decode(state.encode().as_bytes()), Stored::State(Box::new(state)));
    }
}

#[test]
fn un_estado_posterior_o_danado_no_se_toma_por_bueno() {
    assert_eq!(State::decode(b"sillar-actualizaciones 2\nloquesea\n"), Stored::Newer);
    assert!(is_newer(b"sillar-actualizaciones 12"));
    assert!(!is_newer(b"sillar-actualizaciones 1\n"));
    let good = State::default().encode();
    for bad in [
        String::new(),
        "otra cosa\n".into(),
        good.replace("activado si\n", ""),
        good.replace("activado si", "activado quiza"),
        good.clone() + "activado si\n",
        good.clone() + "clave 1\n",
        good.clone() + "sorteo 0.1.0 100\n",
        good.trim_end().to_string(),
        good.clone() + &"pedida 0.1.0\n".repeat(400),
    ] {
        assert_eq!(State::decode(bad.as_bytes()), Stored::Damaged, "{bad:?}");
    }
}

#[test]
fn al_segundo_origen_solo_si_el_primero_no_vale() {
    let k = keys();
    let good = k.sign(&manifest(5, "0.3.0"));
    let other = keys().sign(&manifest(9, "0.9.0"));
    let old = k.sign(&manifest(3, "0.2.0"));
    let mut foreign = manifest(5, "0.3.0");
    foreign.product = "otro".into();
    let mut expired = manifest(6, "0.3.0");
    (expired.issued, expired.expires) = (ISSUED - 90 * DAY, ISSUED - 30 * DAY);
    let (foreign, expired) = (k.sign(&foreign), k.sign(&expired));
    let seen = verify(&good, &k.trust, STABLE, WINDOWS_X64, &Seen::default(), NOW).unwrap().seen;
    let ask = |first: Option<&Vec<u8>>| {
        let mut asked = Vec::new();
        let found = first_valid(&["uno", "dos"], &k.trust, &seen, NOW, &mut |url| {
            asked.push(url.to_string());
            if url == "uno" { first.cloned() } else { Some(good.clone()) }
        });
        (asked, found.map(|f| f.manifest.serial))
    };
    assert_eq!(ask(Some(&good)), (vec!["uno".into()], Some(5)));
    for bad in [None, Some(&other), Some(&old), Some(&foreign), Some(&expired), Some(&b"nada".to_vec())] {
        assert_eq!(ask(bad), (vec!["uno".into(), "dos".into()], Some(5)));
    }
    assert_eq!(first_valid(&["uno", "dos"], &k.trust, &seen, NOW, &mut |_| Some(old.clone())), None);
}

#[test]
fn sin_raices_nada_vale() {
    let good = keys().sign(&manifest(5, "0.3.0"));
    assert_eq!(first_valid(&["uno"], &TRUST_FOR_NOBODY, &Seen::default(), NOW, &mut |_| Some(good.clone())), None);
}

const TRUST_FOR_NOBODY: Trust = Trust { roots: [None, None], min_epoch: 1 };

/// El estado tras encontrar `m` con el sorteo `draw`.
fn found(k: &Keys, m: &Manifest, draw: u64, manual: bool) -> State {
    let mut s = State::default();
    let verified = verify(&k.sign(m), &k.trust, STABLE, WINDOWS_X64, &s.seen, NOW).unwrap();
    record(&mut s, NOW, Some(&verified), draw, manual);
    s
}

#[test]
fn la_rampa_con_el_azar_fijado() {
    let k = keys();
    // 100 horas de rampa: el numero 50 espera 50 horas desde la publicacion.
    let s = found(&k, &manifest(1, "0.3.0"), 1250, false);
    assert_eq!(s.draw, Some((v("0.3.0"), 50)));
    let at = |now| offer(&s, v("0.2.0"), OS, now).map(|o| o.version);
    assert_eq!(at(ISSUED + 50 * 3600 - 1), None);
    assert_eq!(at(ISSUED + 50 * 3600), Some(v("0.3.0")));
    // A mano no se espera, y el sorteo de una version no cambia al volver a verla.
    let asked = found(&k, &manifest(1, "0.3.0"), 1299, true);
    assert_eq!(offer(&asked, v("0.2.0"), OS, NOW).map(|o| o.version), Some(v("0.3.0")));
    let mut again = s.clone();
    let renewed = verify(&k.sign(&manifest(2, "0.3.0")), &k.trust, STABLE, WINDOWS_X64, &again.seen, NOW).unwrap();
    record(&mut again, NOW + 1, Some(&renewed), 7, false);
    assert_eq!((again.draw, again.succeeded, again.failures), (s.draw, NOW + 1, 0));
}

#[test]
fn no_se_ofrece_lo_igual_lo_viejo_lo_detenido_ni_lo_de_otro_windows() {
    let k = keys();
    let later = ISSUED + 200 * 3600;
    let mut m = manifest(1, "0.3.0");
    m.urgent = true;
    let s = found(&k, &m, 0, true);
    assert_eq!(offer(&s, v("0.2.9"), OS, later), Some(Offer { version: v("0.3.0"), urgent: true }));
    for current in ["0.3.0", "0.3.1", "1.0.0"] {
        assert_eq!(offer(&s, v(current), OS, later), None, "{current}");
    }
    assert_eq!(offer(&s, v("0.2.0"), v("10.0.19045"), later), None);
    m.stopped = true;
    assert_eq!(offer(&found(&k, &m, 0, true), v("0.2.0"), OS, later), None);
}

#[test]
fn un_fallo_cuenta_y_no_borra_lo_sabido() {
    let k = keys();
    let mut s = found(&k, &manifest(1, "0.3.0"), 0, false);
    let before = s.latest;
    record(&mut s, NOW + DAY, None, 0, false);
    record(&mut s, NOW + DAY, None, 0, false);
    assert_eq!((s.failures, s.succeeded, s.latest), (2, NOW, before));
}

#[test]
fn treinta_dias_sin_noticias() {
    let mut s = State { since: NOW, ..State::default() };
    assert!(!stale(&s, NOW + 30 * DAY));
    assert!(stale(&s, NOW + 30 * DAY + 1));
    s.succeeded = NOW + 10 * DAY;
    assert!(!stale(&s, NOW + 31 * DAY));
    s.enabled = false;
    assert!(!stale(&s, NOW + 400 * DAY));
}

#[test]
fn la_version_propia_se_lee() {
    assert!(Version::parse(CURRENT).is_some(), "{CURRENT}");
}
