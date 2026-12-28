//! La zona horaria: la del usuario y los cambios de hora de las zonas con nombre.
//!
//! El renderer no puede preguntar a Windows, asi que recibe la tabla de
//! cambios de hora calculada aqui ([`user_zone`]): con el ICU del sistema, toda la historia de
//! la zona entre [`ZONE_FROM_MS`] y [`ZONE_TO_MS`]; sin el, las reglas de Windows en
//! [`ZONE_YEARS`] alrededor del ano en curso. La ultima entrada repite la anterior y marca
//! el final de lo calculado: despues, `Date` repite las ultimas reglas.
//!
//! Los cambios de hora de una zona con nombre (`Intl` y `Temporal`), que un renderer pide mientras
//! su script espera. Los contesta el hilo que lee de ese renderer, sin pasar por el principal.
//!
//! El nombre viene de un proceso que puede ser hostil: solo se calcula si es el de una zona de la
//! base de Windows, lo calculado se comparte entre todos y cada renderer tiene un tope de
//! peticiones.

use sillar_protocol::{ToBrowser, ToRenderer, limits};
use sillar_sys::ipc::IpcError;
use sillar_sys::time::ZoneDatabase;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// Anos antes y despues del actual que cubre la tabla de la zona horaria sin ICU.
pub const ZONE_YEARS: i64 = 40;
/// Principio y fin (1800 y 2101, ms UTC) de la tabla que se calcula con ICU.
pub const ZONE_FROM_MS: i64 = -5_364_662_400_000;
pub const ZONE_TO_MS: i64 = 4_133_980_800_000;
const DAY_MS: i64 = 86_400_000;

/// La zona del usuario.
pub struct UserZone {
    /// Nombre IANA; vacio si Windows no sabe traducir su zona.
    pub name: String,
    /// Sus cambios de hora, en segundos al este de UTC, y la marca del final.
    pub changes: Vec<(i64, i32)>,
    /// [`sillar_sys::time::zone_key`] de cuando se calculo.
    pub key: String,
}

/// La zona del sistema en `now` (ms UTC).
pub fn user_zone(now: i64) -> UserZone {
    // Antes de calcular: si cambia a la vez, el aviso siguiente la rehace.
    let key = sillar_sys::time::zone_key();
    let database = sillar_sys::time::ZoneDatabase::open();
    let name = database.as_ref().and_then(|d| d.local_name()).unwrap_or_default();
    let history = database.and_then(|d| zone_history(&d, &name));
    let changes = match history {
        Some(table) => table,
        None => {
            let span = ZONE_YEARS * 366 * DAY_MS;
            let seconds = |t| sillar_sys::time::offsets_at(t).map_or(0, |o| o.total_minutes * 60);
            let mut table = zone_table(now - span, now + span, &seconds);
            table.truncate(limits::MAX_TIME_CHANGES - 1);
            // Antes de la tabla rige el horario estandar, sea cual sea el mes en que empieza.
            if let (Some(first), Ok(o)) = (table.first_mut(), sillar_sys::time::offsets_at(now - span)) {
                first.1 = o.standard_minutes() * 60;
            }
            end_mark(&mut table, now + span);
            table
        }
    };
    UserZone { name, changes, key }
}

/// La ultima entrada repite el desplazamiento de la anterior: hasta `end` esta calculada.
fn end_mark(table: &mut Vec<(i64, i32)>, end: i64) {
    if let Some(&(_, last)) = table.last() {
        table.push((end, last));
    }
}

/// Los cambios de hora de `zone` con su historia (1800 a 2101), en segundos al este de UTC, y la
/// marca del final. `None` si el sistema no tiene esa zona.
pub fn zone_history(database: &sillar_sys::time::ZoneDatabase, zone: &str) -> Option<Vec<(i64, i32)>> {
    // Un hueco para la marca del final.
    let mut table = database.changes(zone, ZONE_FROM_MS, ZONE_TO_MS, limits::MAX_TIME_CHANGES - 1)?;
    end_mark(&mut table, ZONE_TO_MS);
    Some(table)
}

/// Cambios de desplazamiento entre `from` y `to` (ms UTC), con precision de un minuto.
/// Muestrea cada dia y afina cada cambio por biseccion.
pub fn zone_table(from: i64, to: i64, offset: &dyn Fn(i64) -> i32) -> Vec<(i64, i32)> {
    let mut out = vec![(from, offset(from))];
    let mut t = from;
    while t < to && out.len() < limits::MAX_TIME_CHANGES {
        let next = (t + DAY_MS).min(to);
        let (a, b) = (offset(t), offset(next));
        if a != b {
            let (mut lo, mut hi) = (t, next);
            while hi - lo > 60_000 {
                let mid = lo + (hi - lo) / 2;
                if offset(mid) == a { lo = mid } else { hi = mid }
            }
            // El cambio cae en un minuto exacto.
            out.push((hi - hi.rem_euclid(60_000), b));
        }
        t = next;
    }
    out
}

/// Peticiones que se admiten a un renderer en toda su vida: guarda cada respuesta y solo pregunta
/// por los nombres de CLDR, unos 450.
const MAX_REQUESTS: u32 = 1024;

/// La base de Windows, cargada desde la primera peticion, y las tablas ya calculadas. Solo se
/// guardan las de zonas que existen, que son unos cientos.
struct Known {
    database: Option<ZoneDatabase>,
    tables: BTreeMap<String, Vec<(i64, i32)>>,
}

static KNOWN: Mutex<Known> = Mutex::new(Known { database: None, tables: BTreeMap::new() });

fn rules(name: &str) -> Vec<(i64, i32)> {
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(table) = known.tables.get(name) {
        return table.clone();
    }
    if known.database.is_none() {
        known.database = ZoneDatabase::open();
    }
    let Some(table) = known.database.as_ref().and_then(|d| zone_history(d, name)) else { return Vec::new() };
    known.tables.insert(name.to_string(), table.clone());
    table
}

/// Las peticiones de un renderer.
#[derive(Default)]
pub struct Requests(u32);

impl Requests {
    /// Si lo leido es una peticion de zona, la respuesta o (`Err`) por que ese renderer no debe
    /// seguir. `None`: es otra cosa.
    pub fn serve(&mut self, read: &Result<Vec<u8>, IpcError>) -> Option<Result<Vec<u8>, &'static str>> {
        let data = read.as_ref().ok().filter(|d| ToBrowser::is_zone_rules(d))?;
        // La que no se puede leer sigue su camino, que la trata como tal.
        let Ok(ToBrowser::ZoneRules { request, name }) = ToBrowser::decode(data) else { return None };
        if self.0 >= MAX_REQUESTS {
            return Some(Err("inundacion de peticiones de zona horaria"));
        }
        self.0 += 1;
        Some(Ok(ToRenderer::ZoneRulesReply { request, changes: rules(&name) }.encode()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Europa central: +60, y +120 entre el ultimo domingo de marzo y el de octubre de 2024.
    fn cet(t: i64) -> i32 {
        if (1_711_846_800_000..1_729_990_800_000).contains(&t) { 120 } else { 60 }
    }

    #[test]
    fn zone_table_finds_changes_to_the_minute() {
        let t = zone_table(1_704_067_200_000, 1_735_689_600_000, &cet);
        assert_eq!(t, [(1_704_067_200_000, 60), (1_711_846_800_000, 120), (1_729_990_800_000, 60)]);
        assert_eq!(zone_table(0, 10 * DAY_MS, &|_| -300), [(0, -300)]);
        // Una zona que cambia sin parar no desborda la tabla.
        assert!(zone_table(0, 4000 * DAY_MS, &|t| ((t / DAY_MS) % 2) as i32).len() <= limits::MAX_TIME_CHANGES);
    }

    fn ask(requests: &mut Requests, name: &str) -> Option<Result<Vec<(i64, i32)>, &'static str>> {
        let message = ToBrowser::ZoneRules { request: 5, name: name.into() }.encode();
        requests.serve(&Ok(message)).map(|reply| {
            reply.map(|bytes| match ToRenderer::decode(&bytes) {
                Ok(ToRenderer::ZoneRulesReply { request: 5, changes }) => changes,
                other => panic!("{other:?}"),
            })
        })
    }

    #[test]
    fn only_existing_zones_have_rules_and_each_renderer_has_a_cap() {
        let mut requests = Requests::default();
        let havana = ask(&mut requests, "America/Havana").unwrap().unwrap();
        assert!(havana.len() > 100 && havana.iter().any(|c| c.1 == -4 * 3600), "{}", havana.len());
        // Acaba en la marca del final, como la del usuario.
        assert_eq!(havana[havana.len() - 1].1, havana[havana.len() - 2].1);
        assert_eq!(ask(&mut requests, "America/Havana").unwrap().unwrap(), havana);
        for unknown in ["Nowhere/City", "GMT+5"] {
            assert_eq!(ask(&mut requests, unknown).unwrap().unwrap(), [], "{unknown}");
        }
        assert!(!KNOWN.lock().unwrap().tables.contains_key("Nowhere/City"));
        // Un nombre que no lo parece no se atiende aqui, ni lo que es de otro mensaje.
        for text in ["../x y", "GMT+05:00", ""] {
            assert_eq!(ask(&mut requests, text), None, "{text}");
        }
        assert_eq!(requests.serve(&Ok(ToBrowser::Pong { seq: 1 }.encode())), None);
        for _ in requests.0..MAX_REQUESTS {
            assert!(ask(&mut requests, "Nowhere/City").unwrap().is_ok());
        }
        assert!(ask(&mut requests, "America/Havana").unwrap().is_err());
    }
}
