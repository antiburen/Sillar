//! Los cambios de hora de una zona con nombre (`Intl` y `Temporal`), que un renderer pide mientras
//! su script espera. Los contesta el hilo que lee de ese renderer, sin pasar por el principal.
//!
//! El nombre viene de un proceso que puede ser hostil: solo se calcula si es el de una zona de la
//! base de Windows, lo calculado se comparte entre todos y cada renderer tiene un tope de
//! peticiones.

use crate::network::scripts::zone_history;
use sillar_protocol::{ToBrowser, ToRenderer};
use sillar_sys::ipc::IpcError;
use sillar_sys::time::ZoneDatabase;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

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
pub(crate) struct Requests(u32);

impl Requests {
    /// Si lo leido es una peticion de zona, la respuesta o (`Err`) por que ese renderer no debe
    /// seguir. `None`: es otra cosa.
    pub(crate) fn serve(&mut self, read: &Result<Vec<u8>, IpcError>) -> Option<Result<Vec<u8>, &'static str>> {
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
