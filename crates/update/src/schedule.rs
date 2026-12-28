//! Cuando se busca: entre 2 y 10 minutos tras arrancar y cada 24 h; tras un fallo, a la hora, a las
//! 4 h y luego otra vez cada 24 h. El reloj y el azar llegan como parametros.

use crate::state::State;

pub const DAY: u64 = 24 * 3600;
/// La espera tras el primer, el segundo y los demas fallos seguidos.
pub const RETRY: [u64; 3] = [3600, 4 * 3600, DAY];
/// Sin un manifiesto bueno en este tiempo, se dice.
pub const STALE_AFTER: u64 = 30 * DAY;
/// Lo minimo y lo maximo tras arrancar.
pub const START_DELAY: (u64, u64) = (120, 600);

/// La espera tras arrancar, sacada de un numero al azar.
pub fn start_delay(random: u64) -> u64 {
    START_DELAY.0 + random % (START_DELAY.1 - START_DELAY.0 + 1)
}

/// Si se puede buscar sin que lo pida el usuario: encendido y ya anunciado.
pub fn automatic(state: &State) -> bool {
    state.enabled && state.announced
}

/// Cuando toca la siguiente busqueda: nunca antes de `started + delay`, y reiniciar no repite la de
/// hoy. Un intento fechado despues de `now` (el reloj se ha atrasado) no aplaza nada.
pub fn next_check(state: &State, started: u64, delay: u64, now: u64) -> u64 {
    let first = started.saturating_add(delay);
    if state.tried == 0 || state.tried > now {
        return first;
    }
    let wait = match state.failures {
        0 => DAY,
        n => RETRY[(n as usize).min(RETRY.len()) - 1],
    };
    first.max(state.tried.saturating_add(wait))
}
