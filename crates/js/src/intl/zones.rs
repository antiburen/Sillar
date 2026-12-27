//! Las zonas horarias con nombre. Los nombres, sus alias y el que anuncia cada uno salen de CLDR
//! (`bcp47/timezone.json`, en los datos de `sillar-intl`); sus cambios de hora los da quien incrusta el motor
//! ([`set_zone_rules`]), que es quien tiene la base del sistema.

use super::*;
use std::sync::OnceLock;

/// Los cambios de hora de una zona por su nombre canonico: como los de
/// [`Runtime::set_timezone_seconds`]; vacio o `None` si no la tiene.
type Source = fn(&str) -> Option<Vec<(i64, i32)>>;

static SOURCE: OnceLock<Source> = OnceLock::new();

/// Da a todos los runtimes del proceso de donde salen las reglas de las zonas con nombre. Solo
/// vale la primera. La llamada puede esperar: la hace el hilo del script que la necesita.
pub fn set_zone_rules(source: Source) {
    let _ = SOURCE.set(source);
}

/// Zonas distintas que un runtime guarda: caben todas las que hay.
const MAX_ZONES: usize = 700;

/// Las que la base de Windows no trae (la de CLDR 48 si) y su desplazamiento de hoy en minutos:
/// sin esto, recorrer `Intl.supportedValuesOf('timeZone')` acabaria en un `RangeError`.
const NOT_IN_WINDOWS: [(&str, i32); 3] = [("America/Coyhaique", -180), ("Antarctica/Vostok", 300), ("Asia/Urumqi", 360)];

#[derive(Clone)]
pub(crate) struct ZoneRules {
    /// El identificador pedido, con sus mayusculas y sin unir alias (`Asia/Kolkata`).
    #[allow(dead_code)]
    pub(crate) iana: &'static str,
    /// El que anuncia `Intl` (`Asia/Calcutta`).
    pub(crate) canonical: &'static str,
    pub(crate) changes: Rc<[(i64, i32)]>,
}

/// (canonico, identificador) del nombre `id`, sin distinguir mayusculas; `None` si no es ninguno.
pub(crate) fn zone_id(id: &str) -> Option<(&'static str, &'static str)> {
    let names = data::table("tzids").get_str(&id.to_ascii_lowercase())?;
    Some(names.split_once(';').unwrap_or((names, names)))
}

/// Si hay de donde sacar las reglas de las zonas.
pub(crate) fn has_source() -> bool {
    SOURCE.get().is_some()
}

/// Los minutos al este de UTC de una zona fija `Etc/GMT+3` (el signo va al reves).
pub(crate) fn fixed_minutes(canonical: &str) -> Option<i32> {
    let hours: i32 = canonical.strip_prefix("Etc/GMT")?.parse().ok()?;
    Some(-hours * 60)
}

/// La zona `id` con sus cambios de hora; `None` si el nombre no es de ninguna o nadie sabe sus
/// reglas.
pub(crate) fn zone_rules(rt: &mut Runtime, id: &str) -> Option<ZoneRules> {
    let (canonical, iana) = zone_id(id)?;
    let fixed = |minutes: i32| -> Rc<[(i64, i32)]> { Rc::from([(0, minutes * 60)]) };
    let local = !rt.tz_name.is_empty() && zone_id(&rt.tz_name).is_some_and(|z| z.0 == canonical);
    let changes = if canonical == "UTC" {
        fixed(0)
    } else if let Some(minutes) = fixed_minutes(canonical) {
        fixed(minutes)
    } else if local && !rt.tz_table.is_empty() {
        Rc::from(rt.tz_table.as_slice())
    } else if let Some(known) = rt.zones.iter().find(|z| z.canonical == canonical) {
        known.changes.clone()
    } else {
        let source = SOURCE.get()?;
        if rt.zones.len() >= MAX_ZONES {
            return None;
        }
        let changes: Rc<[(i64, i32)]> = match source(canonical) {
            Some(changes) if !changes.is_empty() => changes.into(),
            _ => fixed(NOT_IN_WINDOWS.iter().find(|z| z.0 == canonical)?.1),
        };
        rt.zones.push(ZoneRules { iana, canonical, changes: changes.clone() });
        changes
    };
    Some(ZoneRules { iana, canonical, changes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_have_a_canonical_one_and_their_own_spelling() {
        for (asked, canonical, iana) in [
            ("asia/kolkata", "Asia/Calcutta", "Asia/Kolkata"),
            ("ASIA/CALCUTTA", "Asia/Calcutta", "Asia/Calcutta"),
            ("us/pacific", "America/Los_Angeles", "US/Pacific"),
            ("gmt", "UTC", "GMT"),
            ("etc/utc", "UTC", "Etc/UTC"),
            ("Utc", "UTC", "UTC"),
            ("est5edt", "EST5EDT", "EST5EDT"),
        ] {
            assert_eq!(zone_id(asked), Some((canonical, iana)), "{asked}");
        }
        for unknown in ["", "Europe/Nowhere", "Etc/Unknown", "GMT+1", "Etc/GMT+13", "Europe/Madrid;x"] {
            assert_eq!(zone_id(unknown), None, "{unknown}");
        }
        assert_eq!((fixed_minutes("Etc/GMT+3"), fixed_minutes("Etc/GMT-14"), fixed_minutes("Europe/Paris")), (Some(-180), Some(840), None));
    }
}
