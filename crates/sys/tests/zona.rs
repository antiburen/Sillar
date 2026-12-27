//! El nombre IANA de las zonas del sistema y su historia.

use sillar_sys::time::ZoneDatabase;

#[test]
#[cfg(windows)]
fn windows_zones_have_their_iana_name() {
    let db = ZoneDatabase::open().unwrap();
    for (windows, region, iana) in [
        ("Romance Standard Time", "ES", "Europe/Madrid"),
        ("Romance Standard Time", "es", "Europe/Madrid"),
        ("Romance Standard Time", "FR", "Europe/Paris"),
        ("Romance Standard Time", "", "Europe/Paris"),
        ("Romance Standard Time", "algo", "Europe/Paris"),
        ("W. Europe Standard Time", "IT", "Europe/Rome"),
        ("GMT Standard Time", "ES", "Atlantic/Canary"),
        ("India Standard Time", "IN", "Asia/Calcutta"),
        ("AUS Eastern Standard Time", "AU", "Australia/Sydney"),
        ("Pacific SA Standard Time", "CL", "America/Santiago"),
    ] {
        assert_eq!(db.zone_for_windows(windows, region).as_deref(), Some(iana), "{windows} {region}");
    }
    for bad in ["", "Nowhere Standard Time", "Romance\0Standard Time"] {
        assert_eq!(db.zone_for_windows(bad, "ES"), None, "{bad:?}");
    }
    assert_eq!(db.zone_for_windows(&"x".repeat(1000), "ES"), None);
}

#[test]
fn this_machine_has_a_zone_name() {
    let name = ZoneDatabase::open().unwrap().local_name().unwrap();
    assert!(name.contains('/') && name.len() < 64, "{name}");
}

/// Instantes en ms: 1800, 2101 y los 15 de enero y julio de algunos anos.
const FROM: i64 = -5_364_662_400_000;
const TO: i64 = 4_133_980_800_000;

fn at(table: &[(i64, i32)], ms: i64) -> i32 {
    table[table.partition_point(|c| c.0 <= ms).saturating_sub(1)].1
}

#[test]
fn zones_come_with_their_history() {
    let db = ZoneDatabase::open().unwrap();
    let zone_changes = |zone: &str, from, to, max| db.changes(zone, from, to, max);
    let madrid = zone_changes("Europe/Madrid", FROM, TO, 1024).unwrap();
    assert!(madrid.len() > 200 && madrid.len() < 400, "{}", madrid.len());
    assert!(madrid.windows(2).all(|c| c[0].0 < c[1].0 && c[0].1 != c[1].1));
    for (instant, seconds) in [
        (-2_208_988_800_000, -884), // 1900: hora solar de Madrid
        (-773_280_000_000, 7_200),  // julio de 1945
        (-299_160_000_000, 3_600),  // julio de 1960: sin verano
        (174_657_600_000, 7_200),   // julio de 1975
        (4_119_292_800_000, 7_200), // julio de 2100
        (4_103_654_400_000, 3_600), // enero de 2100
    ] {
        assert_eq!(at(&madrid, instant), seconds, "{instant}");
    }
    // El horario de verano de 2024: 31 de marzo y 27 de octubre a la 01:00 UTC.
    assert_eq!(at(&madrid, 1_711_846_799_999), 3_600);
    assert_eq!(at(&madrid, 1_711_846_800_000), 7_200);
    assert_eq!(at(&madrid, 1_729_990_800_000), 3_600);
    assert_eq!(zone_changes("Asia/Kolkata", 0, TO, 1024).unwrap(), [(0, 19_800)]);
    assert_eq!(zone_changes("Europe/Madrid", FROM, TO, 3).unwrap().len(), 3);
    for unknown in ["", "Europe/Nowhere", "GMT+05:00", "europe/madrid", "Europe/Madrid\0"] {
        assert_eq!(zone_changes(unknown, FROM, TO, 1024), None, "{unknown:?}");
    }
}

/// La biblioteca se suelta y se vuelve a cargar.
#[test]
#[cfg(windows)]
fn the_database_can_be_opened_again() {
    for _ in 0..3 {
        let db = ZoneDatabase::open().unwrap();
        assert_eq!(db.zone_for_windows("Romance Standard Time", "ES").as_deref(), Some("Europe/Madrid"));
    }
}
