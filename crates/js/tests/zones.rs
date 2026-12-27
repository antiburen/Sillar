//! Las zonas horarias con nombre de `Intl`, con una fuente de reglas de mentira: es de todo el
//! proceso, por eso va aparte de `intl.rs`.
#![forbid(unsafe_code)]

use sillar_js::{Limits, Runtime};
use std::sync::atomic::{AtomicUsize, Ordering};

static ASKED: AtomicUsize = AtomicUsize::new(0);

/// Verano de 2026: del 8 de marzo al 1 de noviembre.
fn source(name: &str) -> Option<Vec<(i64, i32)>> {
    ASKED.fetch_add(1, Ordering::Relaxed);
    let summer = |std: i32| vec![(0, std), (1_772_953_200_000, std + 3_600), (1_793_512_800_000, std)];
    match name {
        "Asia/Calcutta" => Some(vec![(0, 19_800)]),
        "America/Havana" => Some(summer(-18_000)),
        "America/Los_Angeles" => Some(summer(-28_800)),
        _ => None,
    }
}

fn ev(rt: &mut Runtime, src: &str) -> String {
    match rt.eval(src, "prueba") {
        Ok(v) => rt.value_to_string(v).unwrap_or_default(),
        Err(e) => format!("{}: {}", e.name, e.message),
    }
}

const HELPERS: &str = "globalThis.zone = z => new Intl.DateTimeFormat('en', { timeZone: z }).resolvedOptions().timeZone; \
    globalThis.at = (z, m, locale = 'en', style = 'longOffset') => new Intl.DateTimeFormat(locale, { timeZone: z, timeZoneName: style }) \
        .formatToParts(Date.UTC(2026, m, 15)).find(p => p.type === 'timeZoneName').value";

#[test]
fn any_cldr_zone_takes_its_rules_from_the_embedder() {
    sillar_js::set_zone_rules(source);
    let mut rt = Runtime::new(Limits::default());
    ev(&mut rt, HELPERS);
    for (src, want) in [
        (
            "[zone('asia/kolkata'), zone('US/Pacific'), zone('GMT'), zone('etc/gmt+3'), zone('+0530')].join()",
            "Asia/Calcutta,America/Los_Angeles,UTC,Etc/GMT+3,+05:30",
        ),
        ("[at('Asia/Kolkata', 0), at('America/Havana', 0), at('America/Havana', 6), at('Etc/GMT+3', 6)].join()", "GMT+05:30,GMT-05:00,GMT-04:00,GMT-03:00"),
        ("[at('America/Havana', 6, 'es', 'long'), at('America/Havana', 0, 'es', 'long')].join()", "hora de verano de Cuba,hora estándar de Cuba"),
        ("new Date(Date.UTC(2026, 6, 15, 12)).toLocaleTimeString('en-GB', { timeZone: 'America/Los_Angeles' })", "05:00:00"),
        // Windows no la trae: la de siempre.
        ("at('Asia/Urumqi', 0)", "GMT+06:00"),
        (
            "['Europe/Nowhere', 'Etc/GMT+13', 'GMT+1', 'Europe/Ljubljana'].map(z => { try { return zone(z) } catch (e) { return e.name } }).join()",
            "RangeError,RangeError,RangeError,RangeError",
        ),
        (
            "const all = Intl.supportedValuesOf('timeZone'); [all.length, all.includes('Asia/Katmandu'), all.includes('UTC'), all.every((z, i) => i === 0 || all[i - 1] < z)].join()",
            "418,true,false,true",
        ),
    ] {
        assert_eq!(ev(&mut rt, src), want, "{src}");
    }
    // Cada zona se pregunta una vez por runtime: Calcutta, Los Angeles, La Habana, Urumchi y
    // Liubliana (que no la sabe).
    assert_eq!(ASKED.load(Ordering::Relaxed), 5);
    ev(&mut rt, "zone('Asia/Calcutta'); zone('america/havana')");
    assert_eq!(ASKED.load(Ordering::Relaxed), 5);
    // La del usuario se toma de su tabla, sin preguntar.
    rt.set_timezone_name("Europe/Madrid");
    rt.set_timezone_seconds(&[(0, 3_600)]);
    assert_eq!(ev(&mut rt, "[zone('europe/madrid'), at('Europe/Madrid', 6)].join()"), "Europe/Madrid,GMT+01:00");
    assert_eq!(ASKED.load(Ordering::Relaxed), 5);
}
