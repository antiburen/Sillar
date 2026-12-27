//! La zona horaria del equipo cambia con el navegador abierto: el broker la rehace y solo dice
//! algo si es otra.
#![forbid(unsafe_code)]

use sillar_host::host::scripts::ScriptPolicy;
use sillar_protocol::ToRenderer;

#[test]
fn a_zone_change_is_announced_once() {
    let mut p = ScriptPolicy::default();
    // La hora cambia (o cada ventana avisa) y la zona sigue: no hay nada que decir.
    assert!(!p.refresh_zone());
    p.pretend_zone = Some("Asia/Tokyo".into());
    assert!(p.refresh_zone());
    assert!(!p.refresh_zone());
    let ToRenderer::Environment { zone, time_zone, .. } = p.environment() else { panic!("sin entorno") };
    assert_eq!(zone, "Asia/Tokyo");
    assert!(time_zone.iter().any(|c| c.1 == 9 * 3600), "{time_zone:?}");
    p.pretend_zone = None;
    assert!(p.refresh_zone());
}
