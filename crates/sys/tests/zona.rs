//! El nombre IANA de las zonas de Windows.

use rsm_sys::time::{zone_for_windows, zone_name};

#[test]
fn windows_zones_have_their_iana_name() {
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
        assert_eq!(zone_for_windows(windows, region).as_deref(), Some(iana), "{windows} {region}");
    }
    for bad in ["", "Nowhere Standard Time", "Romance\0Standard Time"] {
        assert_eq!(zone_for_windows(bad, "ES"), None, "{bad:?}");
    }
    assert_eq!(zone_for_windows(&"x".repeat(1000), "ES"), None);
}

#[test]
fn this_machine_has_a_zone_name() {
    let name = zone_name().unwrap();
    assert!(name.contains('/') && name.len() < 64, "{name}");
}
