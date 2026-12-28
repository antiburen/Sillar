//! La consulta sin red: a que origen se pregunta, que se apunta y que se ensena. Quien tenga la red
//! da `fetch`.

use crate::schedule::STALE_AFTER;
use crate::signed::{Seen, Trust, Verified, verify};
use crate::state::{Latest, State};
use crate::version::Version;
use crate::{STABLE, WINDOWS_X64, due_at};

/// Pide el manifiesto a los origenes en su orden y se queda con el primero que vale: al siguiente
/// solo se le pregunta si el anterior falla, no verifica, es mas viejo que lo visto o ha caducado.
pub fn first_valid(sources: &[&str], trust: &Trust, seen: &Seen, now: u64, fetch: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Option<Verified> {
    sources.iter().find_map(|url| verify(&fetch(url)?, trust, STABLE, WINDOWS_X64, seen, now).ok())
}

/// Apunta como fue la consulta. `random` solo se usa para el sorteo de una version no vista;
/// `manual`, que la pidio el usuario.
pub fn record(state: &mut State, now: u64, result: Option<&Verified>, random: u64, manual: bool) {
    let Some(found) = result else {
        state.failures = state.failures.saturating_add(1);
        return;
    };
    let m = &found.manifest;
    state.failures = 0;
    state.succeeded = now;
    state.seen = found.seen;
    state.latest = Some(Latest {
        version: m.version,
        windows_min: m.windows_min,
        published: m.published,
        rollout_hours: m.rollout_hours,
        urgent: m.urgent,
        stopped: m.stopped,
    });
    if state.draw.is_none_or(|(version, _)| version != m.version) {
        state.draw = Some((m.version, (random % 100) as u8));
    }
    if manual {
        state.requested = Some(m.version);
    }
}

/// Una version que ofrecer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    pub version: Version,
    pub urgent: bool,
}

/// Lo que hay que ofrecer sobre la version `current` en un Windows `os`: nunca una igual o menor,
/// ni detenida, ni para un sistema mas nuevo, ni antes de su tanda (salvo pedida con el boton).
pub fn offer(state: &State, current: Version, os: Version, now: u64) -> Option<Offer> {
    let l = state.latest?;
    if l.stopped || l.version <= current || os < l.windows_min {
        return None;
    }
    let draw = state.draw.filter(|d| d.0 == l.version).map_or(99, |d| d.1);
    let turn = state.requested == Some(l.version) || due_at(l.published, l.rollout_hours, draw, now);
    turn.then_some(Offer { version: l.version, urgent: l.urgent })
}

/// Si lleva demasiado sin un manifiesto bueno.
pub fn stale(state: &State, now: u64) -> bool {
    state.enabled && now.saturating_sub(state.succeeded.max(state.since)) > STALE_AFTER
}
